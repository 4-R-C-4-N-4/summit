//! Storage policy shared by the chunk cache and file reassembler.
//!
//! Construct one `StoragePolicy::mobile()` (or `limited` for a custom cap),
//! pass clones to `ChunkCache::with_policy` and `FileReassembler::with_policy`.
//! Construct each cache root once per policy. Existing cache files are charged
//! at construction; keep the cache alive while it is in use. `with_cache` also
//! adopts that cache's policy. Default constructors select the platform policy.
use anyhow::{ensure, Context, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct StoragePolicy {
    inner: Arc<Inner>,
}
struct Inner {
    limit: Option<u64>,
    max_file: Option<u64>,
    used: Mutex<u64>,
}
impl Default for StoragePolicy {
    fn default() -> Self {
        if cfg!(target_os = "android") {
            Self::mobile()
        } else {
            Self::unlimited()
        }
    }
}
impl StoragePolicy {
    pub fn mobile() -> Self {
        Self::limited(128 * 1024 * 1024, 16 * 1024 * 1024)
    }
    pub fn limited(budget: u64, max_file: u64) -> Self {
        Self {
            inner: Arc::new(Inner {
                limit: Some(budget),
                max_file: Some(max_file),
                used: Mutex::new(0),
            }),
        }
    }
    pub fn unlimited() -> Self {
        Self {
            inner: Arc::new(Inner {
                limit: None,
                max_file: None,
                used: Mutex::new(0),
            }),
        }
    }
    /// Per-file size cap, if this policy enforces one (`None` on desktop's
    /// unlimited default). Lets callers outside this crate (e.g. the API
    /// layer) decide whether to reject an upload before buffering it.
    pub fn max_file(&self) -> Option<u64> {
        self.inner.max_file
    }
    pub(crate) fn check_file(&self, size: u64) -> Result<()> {
        if let Some(max) = self.inner.max_file {
            ensure!(size <= max, "file exceeds size limit");
        }
        Ok(())
    }
    pub(crate) fn check_available(&self, size: u64, path: &Path) -> Result<()> {
        if self.inner.limit.is_some() {
            ensure!(available_space(path)? >= size, "insufficient disk space");
        }
        Ok(())
    }
    pub(crate) fn reserve(&self, size: u64, path: &Path) -> Result<Reservation> {
        let mut used = self
            .inner
            .used
            .lock()
            .map_err(|_| anyhow::anyhow!("storage budget poisoned"))?;
        let total = used.checked_add(size).context("storage budget overflow")?;
        if let Some(limit) = self.inner.limit {
            ensure!(total <= limit, "storage budget exceeded");
        }
        self.check_available(size, path)?;
        *used = total;
        Ok(Reservation {
            policy: self.clone(),
            size,
        })
    }
}
pub(crate) struct Reservation {
    policy: StoragePolicy,
    size: u64,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        if let Ok(mut used) = self.policy.inner.used.lock() {
            *used = used.saturating_sub(self.size);
        }
    }
}
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // f_bavail/f_frsize widths vary by libc target
fn available_space(path: &Path) -> Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let stat = unsafe { stat.assume_init() };
    Ok((stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
}
#[cfg(not(unix))]
fn available_space(_path: &Path) -> Result<u64> {
    anyhow::bail!("disk space checks unsupported on this platform")
}

static TEMP_ID: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
/// Write to a private temporary inode and atomically link it into place.
pub(crate) fn publish(
    dir: &Path,
    data: &[u8],
    destination: impl FnMut(u64) -> PathBuf,
    retry: bool,
) -> Result<PathBuf> {
    publish_with(dir, data, destination, retry, |file, data| {
        file.write_all(data)?;
        file.sync_all()
    })
}

fn publish_with(
    dir: &Path,
    data: &[u8],
    mut destination: impl FnMut(u64) -> PathBuf,
    retry: bool,
    write: impl FnOnce(&mut std::fs::File, &[u8]) -> std::io::Result<()>,
) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let (tmp, mut file) = loop {
        let path = dir.join(format!(
            ".summit-{}-{}",
            std::process::id(),
            TEMP_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path) {
            Ok(f) => break (Temp(path), f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    };
    write(&mut file, data)?;
    drop(file);
    for n in 0..u64::MAX {
        let path = destination(n);
        match place_no_overwrite(&tmp.0, &path) {
            Ok(()) => return Ok(path),
            Err(e) if retry && e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    anyhow::bail!("no available destination name")
}

/// Move `from` to `to` atomically, failing with `AlreadyExists` instead of
/// replacing an existing file.
///
/// Linux/Android use `renameat2(RENAME_NOREPLACE)`. Hard links are only a
/// fallback for kernels or filesystems without it: Android's SELinux policy
/// denies `link` to apps in their own data directory (observed on a Galaxy
/// S21, Android 11: `avc: denied { link } ... untrusted_app`), which broke
/// every cache write and therefore every outgoing message. The raw syscall
/// avoids bionic's `renameat2` wrapper, which only exists from API 30.
fn place_no_overwrite(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        const RENAME_NOREPLACE: libc::c_uint = 1;
        let cstr = |p: &Path| {
            CString::new(p.as_os_str().as_bytes())
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))
        };
        let (src, dst) = (cstr(from)?, cstr(to)?);
        // SAFETY: both pointers are valid NUL-terminated paths for the call.
        let rc = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD,
                src.as_ptr(),
                libc::AT_FDCWD,
                dst.as_ptr(),
                RENAME_NOREPLACE,
            )
        };
        if rc == 0 {
            return Ok(());
        }
        let err = std::io::Error::last_os_error();
        match err.raw_os_error() {
            Some(libc::ENOSYS) | Some(libc::EINVAL) => {}
            _ => return Err(err),
        }
    }
    std::fs::hard_link(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Android denies hard links in app data, so publication must not depend
    // on them: the private temp is moved (not linked), and an existing
    // destination is never replaced.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn place_moves_without_link_and_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("summit-place-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, dst) = (dir.join("a"), dir.join("b"), dir.join("dst"));
        std::fs::write(&a, b"first").unwrap();
        place_no_overwrite(&a, &dst).unwrap();
        assert!(!a.exists(), "source must be moved, not hard-linked");
        use std::os::unix::fs::MetadataExt;
        assert_eq!(std::fs::metadata(&dst).unwrap().nlink(), 1);
        std::fs::write(&b, b"second").unwrap();
        let err = place_no_overwrite(&b, &dst).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&dst).unwrap(), b"first");
        assert!(b.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn failures_remove_private_temp_and_preserve_destination() {
        let dir =
            std::env::temp_dir().join(format!("summit-storage-failure-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("out");
        std::fs::write(&target, b"old").unwrap();
        for enospc in [false, true] {
            let result = publish_with(
                &dir,
                b"data",
                |_| target.clone(),
                false,
                |f, _| {
                    f.write_all(b"d")?;
                    Err(if enospc {
                        #[cfg(unix)]
                        let full = std::io::Error::from_raw_os_error(libc::ENOSPC);
                        #[cfg(not(unix))]
                        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
                        full
                    } else {
                        std::io::Error::new(std::io::ErrorKind::WriteZero, "short write")
                    })
                },
            );
            assert!(result.is_err());
            assert_eq!(std::fs::read(&target).unwrap(), b"old");
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        }
        let _ = std::fs::remove_dir_all(dir);
    }
    #[cfg(not(unix))]
    #[test]
    fn limited_policy_fails_closed_without_space_check() {
        let policy = StoragePolicy::limited(10, 10);
        assert!(policy.reserve(1, &std::env::temp_dir()).is_err());
    }
    // Limited (mobile) policies check free disk space, which is only
    // implemented on unix; elsewhere they fail closed (see
    // limited_policy_fails_closed_without_space_check).
    #[cfg(unix)]
    #[test]
    fn rejects_unavailable_disk_space() {
        let policy = StoragePolicy::limited(u64::MAX, u64::MAX);
        assert!(policy
            .reserve(u64::MAX, std::path::Path::new("/tmp"))
            .is_err());
        assert!(policy.reserve(1, std::path::Path::new("/tmp")).is_ok());
    }
    // Limited (mobile) policies check free disk space, which is only
    // implemented on unix; elsewhere they fail closed (see
    // limited_policy_fails_closed_without_space_check).
    #[cfg(unix)]
    #[test]
    fn concurrent_reservations_cannot_exceed_budget() {
        let policy = StoragePolicy::limited(10, 10);
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(16));
        let held = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        std::thread::scope(|scope| {
            for _ in 0..16 {
                let (policy, barrier, held) = (policy.clone(), barrier.clone(), held.clone());
                scope.spawn(move || {
                    barrier.wait();
                    if let Ok(r) = policy.reserve(3, std::path::Path::new("/tmp")) {
                        held.lock().unwrap().push(r);
                    }
                });
            }
        });
        assert_eq!(held.lock().unwrap().len(), 3);
        held.lock().unwrap().clear();
        assert!(policy.reserve(10, std::path::Path::new("/tmp")).is_ok());
        assert!(policy
            .reserve(u64::MAX, std::path::Path::new("/tmp"))
            .is_err());
    }
}
