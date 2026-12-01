//! /send, /files handlers — file transfer endpoints.

use axum::extract::{Multipart, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Serialize;

use summit_services::SendTarget;

use super::ApiState;

/// Bound on the small JSON `target` field, independent of the file policy.
const MAX_TARGET_BYTES: usize = 4096;

// ── /send ─────────────────────────────────────────────────────────────────────

#[derive(Serialize)]
pub struct SendResponse {
    pub filename: String,
    pub bytes: u64,
    pub chunks_sent: usize,
}

pub async fn handle_send(
    State(state): State<ApiState>,
    mut multipart: Multipart,
) -> Result<Json<SendResponse>, (StatusCode, String)> {
    let mut file_data = Vec::new();
    let mut filename = String::from("uploaded_file");
    let mut target = SendTarget::Broadcast;
    // Desktop's default policy is unlimited (`None`); mobile enforces a cap.
    // Checked per chunk so we stop reading before buffering an oversized file.
    let max_upload_bytes = state.cache.policy().max_file().map(|n| n as usize);

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?
    {
        let field_name = field.name().unwrap_or("").to_string();

        if field_name == "target" {
            let mut target_data = Vec::new();
            while let Some(data) = field
                .chunk()
                .await
                .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?
            {
                if data.len() > MAX_TARGET_BYTES - target_data.len() {
                    return Err((StatusCode::PAYLOAD_TOO_LARGE, "target is too large".into()));
                }
                target_data.extend_from_slice(&data);
            }
            let target_str = std::str::from_utf8(&target_data)
                .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
            target = serde_json::from_str(target_str)
                .map_err(|e| (StatusCode::BAD_REQUEST, format!("invalid target: {e}")))?;
        } else {
            if let Some(name) = field.file_name() {
                filename = sanitize_filename(name);
            }
            while let Some(data) = field
                .chunk()
                .await
                .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?
            {
                if let Some(max) = max_upload_bytes {
                    if data.len() > max - file_data.len() {
                        return Err((
                            StatusCode::PAYLOAD_TOO_LARGE,
                            format!("file exceeds {} byte limit", max),
                        ));
                    }
                }
                file_data.extend_from_slice(&data);
            }
        }
    }

    if file_data.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "no file data".to_string()));
    }

    if filename.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "empty filename".to_string()));
    }

    // Chunk in memory (no temp file: avoids /tmp name collisions/symlinks)
    let chunks = summit_services::chunk_bytes(&filename, &file_data)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let bytes = file_data.len() as u64;
    let chunks_sent = chunks.len();

    // Who must confirm delivery: the peers this send will actually reach.
    let recipients = recipients_for(&state, &target);
    let metadata_chunk = chunks[0].clone();

    // Push all chunks to send queue with target, pacing to avoid overwhelming slow receivers
    for chunk in chunks {
        state
            .chunk_tx
            .send((target.clone(), chunk))
            .await
            .map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "send queue closed".to_string(),
                )
            })?;
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }

    // Re-send metadata until each recipient confirms (FILE_DONE).
    state
        .reassembler
        .track_outgoing(metadata_chunk, recipients)
        .await;

    tracing::info!(
        filename,
        bytes,
        chunks_sent,
        ?target,
        "file queued for sending"
    );

    Ok(Json(SendResponse {
        filename,
        bytes,
        chunks_sent,
    }))
}

/// Peers a send to `target` reaches: same rule as the send worker (broadcast
/// goes to trusted sessions only).
fn recipients_for(state: &ApiState, target: &SendTarget) -> Vec<[u8; 32]> {
    use summit_services::TrustLevel;
    let mut peers: Vec<[u8; 32]> = match target {
        SendTarget::Broadcast => state
            .sessions
            .iter()
            .map(|s| s.value().meta.peer_pubkey)
            .filter(|k| state.trust.check(k) == TrustLevel::Trusted)
            .collect(),
        SendTarget::Peer { public_key } => vec![*public_key],
        SendTarget::Session { session_id } => state
            .sessions
            .get(session_id)
            .map(|s| vec![s.meta.peer_pubkey])
            .unwrap_or_default(),
    };
    peers.sort();
    peers.dedup();
    peers
}

/// Sanitize a filename: strip path components, reject traversal attempts.
fn sanitize_filename(raw: &str) -> String {
    // Take only the final path component (handles both / and \ separators)
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);

    // Remove leading dots (no hidden files / no ".." tricks)
    let trimmed = base.trim_start_matches('.');

    // Replace any remaining problematic characters
    let clean: String = trimmed
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();

    if clean.is_empty() {
        "uploaded_file".to_string()
    } else {
        clean
    }
}

// ── /files ────────────────────────────────────────────────────────────────────

#[derive(Serialize)]
pub struct FilesResponse {
    pub received: Vec<String>,
    pub in_progress: Vec<String>,
}

pub async fn handle_files(State(state): State<ApiState>) -> Json<FilesResponse> {
    let received_dir = &state.file_transfer_path;
    let mut received = Vec::new();

    if let Ok(entries) = std::fs::read_dir(received_dir) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                received.push(name.to_string());
            }
        }
    }

    let in_progress = state.reassembler.in_progress().await;

    Json(FilesResponse {
        received,
        in_progress,
    })
}

#[cfg(test)]
mod upload_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::post;
    use axum::Router;
    use std::sync::Arc;
    use tower::ServiceExt;

    /// Build an `ApiState` whose cache/reassembler share the given policy,
    /// as `Node::start` wires them in production.
    fn state_with_policy(policy: summit_services::StoragePolicy) -> ApiState {
        let (chunk_tx, mut chunk_rx) = tokio::sync::mpsc::channel(64);
        let (replay_tx, replay_rx) = tokio::sync::mpsc::unbounded_channel();
        let (shutdown_tx, _shutdown_rx) = tokio::sync::broadcast::channel(1);
        std::mem::forget(replay_rx);
        // Drain outgoing chunks so large test uploads don't block on a full
        // channel with nobody reading (no real send worker in this test).
        tokio::spawn(async move { while chunk_rx.recv().await.is_some() {} });

        let tmp = std::env::temp_dir().join(format!(
            "summit-api-upload-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache =
            summit_services::ChunkCache::with_policy(tmp.join("cache"), policy.clone()).unwrap();
        let reassembler = Arc::new(summit_services::FileReassembler::with_policy(
            tmp.join("files"),
            policy,
        ));

        ApiState {
            sessions: summit_services::new_session_table(),
            cache,
            registry: summit_services::new_registry(),
            chunk_tx,
            reassembler,
            trust: summit_services::TrustRegistry::new(),
            untrusted_buffer: summit_services::UntrustedBuffer::new(),
            message_store: summit_services::MessageStore::new(),
            compute_store: summit_services::ComputeStore::new(),
            keypair: Arc::new(summit_core::crypto::Keypair::generate()),
            file_transfer_path: tmp.join("received"),
            enabled_services: vec![],
            replay_tx,
            shutdown_tx,
        }
    }

    fn multipart_body(boundary: &str, filename: &str, data: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        body
    }

    async fn post_upload(state: ApiState, data: &[u8]) -> StatusCode {
        let boundary = "SummitTestBoundary";
        let app = Router::new()
            .route(
                "/send",
                post(handle_send).layer(axum::extract::DefaultBodyLimit::disable()),
            )
            .with_state(state);
        let body = multipart_body(boundary, "test.bin", data);
        let request = Request::builder()
            .method("POST")
            .uri("/send")
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(body))
            .unwrap();
        app.oneshot(request).await.unwrap().status()
    }

    // Limited (mobile) policies check free disk space, which is only
    // implemented on unix; elsewhere they fail closed (see
    // limited_policy_fails_closed_without_space_check).
    #[cfg(unix)]
    #[tokio::test]
    async fn mobile_policy_rejects_file_over_limit() {
        let state = state_with_policy(summit_services::StoragePolicy::mobile());
        let received_dir = state.file_transfer_path.clone();
        let oversized = vec![0u8; summit_services::MOBILE_MAX_FILE_SIZE as usize + 1];
        let status = post_upload(state, &oversized).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        // Nothing should have been written to disk.
        let written = std::fs::read_dir(&received_dir)
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(written, 0);
    }

    // Limited (mobile) policies check free disk space, which is only
    // implemented on unix; elsewhere they fail closed (see
    // limited_policy_fails_closed_without_space_check).
    #[cfg(unix)]
    #[tokio::test]
    async fn mobile_policy_accepts_small_upload() {
        let state = state_with_policy(summit_services::StoragePolicy::mobile());
        let status = post_upload(state, b"small file contents").await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn desktop_policy_accepts_file_over_mobile_limit() {
        let state = state_with_policy(summit_services::StoragePolicy::unlimited());
        let oversized = vec![0u8; summit_services::MOBILE_MAX_FILE_SIZE as usize + 1];
        let status = post_upload(state, &oversized).await;
        assert_eq!(status, StatusCode::OK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_path_traversal() {
        assert_eq!(sanitize_filename("../../../etc/passwd"), "passwd");
        assert_eq!(sanitize_filename("..\\..\\windows\\system32"), "system32");
        assert_eq!(sanitize_filename("/etc/passwd"), "passwd");
    }

    #[test]
    fn sanitize_strips_leading_dots() {
        assert_eq!(sanitize_filename(".hidden"), "hidden");
        assert_eq!(sanitize_filename("..sneaky"), "sneaky");
    }

    #[test]
    fn sanitize_preserves_normal_names() {
        assert_eq!(sanitize_filename("photo.jpg"), "photo.jpg");
        assert_eq!(sanitize_filename("my-doc_v2.pdf"), "my-doc_v2.pdf");
    }

    #[test]
    fn sanitize_replaces_special_chars() {
        assert_eq!(sanitize_filename("file name (1).txt"), "file_name__1_.txt");
    }

    #[test]
    fn sanitize_handles_empty() {
        assert_eq!(sanitize_filename(""), "uploaded_file");
        assert_eq!(sanitize_filename("..."), "uploaded_file");
    }
}
