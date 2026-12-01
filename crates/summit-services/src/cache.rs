//! Content-addressed chunk cache.
//!
//! Chunks are stored by content hash in a two-level directory structure:
//!   /var/cache/summit/chunks/{hash[0..2]}/{full_hash}
//!
//! This is the same layout Git uses for objects. Files are immutable —
//! if the hash exists, the content is correct. No TTLs, no invalidation.

use crate::storage::{self, Reservation, StoragePolicy};
use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use bytes::Bytes;
use std::sync::{Arc, Mutex};

/// Content-addressed chunk cache.
#[derive(Clone)]
pub struct ChunkCache {
    root: PathBuf,
    lock: Arc<Mutex<Vec<Reservation>>>,
    policy: StoragePolicy,
}

impl ChunkCache {
    /// Create a cache rooted at the given directory.
    ///
    /// For production: /var/cache/summit/chunks
    /// For testing: /tmp/summit-cache-{pid}
    pub fn new(root: impl Into<PathBuf>) -> Result<Self> {
        Self::with_policy(root, StoragePolicy::default())
    }

    /// Open a cache using a budget shared with its file reassembler.
    pub fn with_policy(root: impl Into<PathBuf>, policy: StoragePolicy) -> Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root)
            .with_context(|| format!("failed to create cache root: {}", root.display()))?;
        let cache = Self {
            root,
            lock: Arc::new(Mutex::new(Vec::new())),
            policy,
        };
        let reservation = cache.policy.reserve(cache.size(), &cache.root)?;
        cache
            .lock
            .lock()
            .map_err(|_| anyhow::anyhow!("cache lock poisoned"))?
            .push(reservation);
        Ok(cache)
    }

    /// Check if a chunk exists in the cache.
    pub fn has(&self, hash: &[u8; 32]) -> bool {
        self.chunk_path(hash).exists()
    }

    /// Retrieve a chunk from the cache.
    ///
    /// Returns None if not present; verifies the content hash before returning.
    pub fn get(&self, hash: &[u8; 32]) -> Result<Option<Bytes>> {
        let path = self.chunk_path(hash);
        if !path.exists() {
            return Ok(None);
        }

        let data =
            fs::read(&path).with_context(|| format!("failed to read chunk: {}", path.display()))?;
        anyhow::ensure!(
            summit_core::crypto::hash(&data) == *hash,
            "corrupt cached chunk"
        );
        Ok(Some(Bytes::from(data)))
    }

    /// Store a chunk in the cache.
    ///
    /// Writes are published atomically without replacing an existing chunk.
    pub fn put(&self, hash: &[u8; 32], data: &[u8]) -> Result<()> {
        anyhow::ensure!(
            summit_core::crypto::hash(data) == *hash,
            "chunk hash mismatch"
        );
        let mut guard = self
            .lock
            .lock()
            .map_err(|_| anyhow::anyhow!("cache lock poisoned"))?;
        let path = self.chunk_path(hash);
        if path.exists() {
            anyhow::ensure!(self.get(hash)?.is_some(), "cached chunk disappeared");
            return Ok(());
        }
        let reservation = self.policy.reserve(data.len() as u64, &self.root)?;
        let parent = path.parent().context("cache path has no parent")?;
        match storage::publish(parent, data, |_| path.clone(), false) {
            Ok(_) => {
                guard.push(reservation);
                Ok(())
            }
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists) =>
            {
                anyhow::ensure!(self.get(hash)?.is_some(), "cached chunk disappeared");
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    /// The storage policy this cache enforces (shared with its reassembler).
    pub fn policy(&self) -> StoragePolicy {
        self.policy.clone()
    }

    /// Get the filesystem path for a chunk.
    fn chunk_path(&self, hash: &[u8; 32]) -> PathBuf {
        let hex = hex::encode(hash);
        // Two-level: chunks/ab/abc123...
        self.root.join(&hex[0..2]).join(&hex)
    }

    /// Count total chunks in cache (for stats/debugging).
    pub fn count(&self) -> usize {
        let mut total = 0;
        if let Ok(entries) = fs::read_dir(&self.root) {
            for entry in entries.flatten() {
                if let Ok(subdir) = fs::read_dir(entry.path()) {
                    total += subdir.count();
                }
            }
        }
        total
    }

    /// Total cache size in bytes (for stats/debugging).
    pub fn size(&self) -> u64 {
        let mut total = 0u64;
        if let Ok(entries) = fs::read_dir(&self.root) {
            for entry in entries.flatten() {
                if let Ok(subdir) = fs::read_dir(entry.path()) {
                    for chunk in subdir.flatten() {
                        if let Ok(meta) = chunk.metadata() {
                            total += meta.len();
                        }
                    }
                }
            }
        }
        total
    }

    pub fn clear(&self) {
        let Ok(mut guard) = self.lock.lock() else {
            return;
        };
        let mut removed = true;
        match std::fs::read_dir(&self.root) {
            Ok(entries) => {
                for entry in entries {
                    match entry {
                        Ok(entry) => {
                            if std::fs::remove_dir_all(entry.path()).is_err() {
                                removed = false;
                            }
                        }
                        Err(_) => removed = false,
                    }
                }
            }
            Err(_) => removed = false,
        }
        // Keep the conservative charge if removal was incomplete.
        if removed {
            guard.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_cache() -> ChunkCache {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("summit-cache-test-{}-{}", std::process::id(), id));
        let _ = std::fs::remove_dir_all(&dir);
        ChunkCache::new(&dir).unwrap()
    }

    #[test]
    fn concurrent_writes_and_corruption() {
        let cache = temp_cache();
        let data = b"concurrent";
        let hash = summit_core::crypto::hash(data);
        std::thread::scope(|scope| {
            for _ in 0..16 {
                let cache = cache.clone();
                scope.spawn(move || cache.put(&hash, data).unwrap());
            }
        });
        assert_eq!(cache.count(), 1);
        assert!(cache.put(&hash, b"wrong").is_err());
        std::fs::write(cache.chunk_path(&hash), b"corrupt").unwrap();
        assert!(cache.get(&hash).is_err());
        cache.clear();
    }

    #[test]
    fn new_creates_directory() {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("summit-cache-new-{}-{}", std::process::id(), id));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!dir.exists());

        let _cache = ChunkCache::new(&dir).unwrap();
        assert!(dir.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn put_and_get_roundtrip() {
        let cache = temp_cache();
        let data = b"hello world";
        let hash = summit_core::crypto::hash(data);

        cache.put(&hash, data).unwrap();
        let retrieved = cache.get(&hash).unwrap().unwrap();
        assert_eq!(&retrieved[..], data);

        cache.clear();
    }

    #[test]
    fn has_returns_correct_bool() {
        let cache = temp_cache();
        let data = b"test data";
        let hash = summit_core::crypto::hash(data);

        assert!(!cache.has(&hash));
        cache.put(&hash, data).unwrap();
        assert!(cache.has(&hash));

        cache.clear();
    }

    #[test]
    fn put_is_idempotent() {
        let cache = temp_cache();
        let data = b"idempotent";
        let hash = summit_core::crypto::hash(data);

        cache.put(&hash, data).unwrap();
        cache.put(&hash, data).unwrap();
        assert_eq!(cache.count(), 1);

        cache.clear();
    }

    #[test]
    fn count_and_size() {
        let cache = temp_cache();
        assert_eq!(cache.count(), 0);
        assert_eq!(cache.size(), 0);

        let data1 = b"chunk one";
        let data2 = b"chunk two!!";
        cache.put(&summit_core::crypto::hash(data1), data1).unwrap();
        cache.put(&summit_core::crypto::hash(data2), data2).unwrap();

        assert_eq!(cache.count(), 2);
        assert_eq!(cache.size(), (data1.len() + data2.len()) as u64);

        cache.clear();
    }

    #[test]
    fn clear_wipes_cache() {
        let cache = temp_cache();
        let data = b"will be cleared";
        let hash = summit_core::crypto::hash(data);

        cache.put(&hash, data).unwrap();
        assert_eq!(cache.count(), 1);

        cache.clear();
        assert_eq!(cache.count(), 0);
        assert!(!cache.has(&hash));
    }
}
