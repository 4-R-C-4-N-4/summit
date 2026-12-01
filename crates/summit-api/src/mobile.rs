//! In-process control channel for trusted native (JNI) callers.
//!
//! The mobile HTTP listener exists so Android can reuse the same production
//! router, but a loopback TCP port plus a bearer token is a liability: if the
//! node process exits, the port can be reused by another process on the
//! device and the bearer would leak to it. [`MobileControl`] gives the
//! native/Kotlin side the same authenticated operations without ever putting
//! the token or a socket on the wire — requests are dispatched in-process
//! with [`tower::ServiceExt::oneshot`] against a clone of the exact same
//! [`axum::Router`] that `serve_listener` would have served.

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use tower::ServiceExt;

use crate::{production_router, ApiState, MobileToken};

/// Errors returned by [`MobileControl`] operations.
#[derive(Debug, thiserror::Error)]
pub enum MobileControlError {
    #[error("mobile control channel is closed")]
    Closed,
    #[error("request build failed: {0}")]
    Request(String),
    #[error("dispatch failed: {0}")]
    Dispatch(String),
    #[error("route returned {status}: {body}")]
    Http { status: StatusCode, body: String },
    #[error("response decode failed: {0}")]
    Decode(String),
    #[error("invalid peer public key")]
    InvalidPeerKey,
}

/// Validate a hex-encoded peer public key: exactly 64 lowercase hex chars,
/// matching the key format produced by the node.
fn validate_peer_hex(peer_hex: &str) -> Result<(), MobileControlError> {
    let valid = peer_hex.len() == 64
        && peer_hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if valid {
        Ok(())
    } else {
        Err(MobileControlError::InvalidPeerKey)
    }
}

/// A closeable, in-process handle onto the authenticated production API.
///
/// Cloning is cheap (the router and token are both cheaply cloneable); every
/// clone shares the same open/closed state, so closing one handle closes all
/// of them. Exposes only closed, typed operations — never a generic
/// "send this path" escape hatch.
#[derive(Clone)]
pub struct MobileControl {
    router: Router,
    token: MobileToken,
    /// Guards every in-flight dispatch. `close()` takes the write lock,
    /// which can only succeed once every outstanding reader (dispatch) has
    /// finished, then marks the channel closed so later reads short-circuit.
    state: std::sync::Arc<tokio::sync::RwLock<bool>>,
}

impl MobileControl {
    /// Build a handle around the same `ApiState` the networked mobile
    /// listener would use, authenticated with `token`.
    pub fn new(state: ApiState, token: MobileToken) -> Self {
        let router = production_router(state, Some(token.clone()));
        Self {
            router,
            token,
            state: std::sync::Arc::new(tokio::sync::RwLock::new(false)),
        }
    }

    /// Mark the channel closed. Waits for any in-flight dispatches to
    /// finish, then rejects every call made afterwards. Idempotent.
    pub async fn close(&self) {
        let mut closed = self.state.write().await;
        *closed = true;
    }

    async fn dispatch(
        &self,
        method: Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<serde_json::Value, MobileControlError> {
        let closed = self.state.read().await;
        if *closed {
            return Err(MobileControlError::Closed);
        }

        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header(header::AUTHORIZATION, self.token.bearer_value());
        let body = match body {
            Some(value) => {
                builder = builder.header(header::CONTENT_TYPE, "application/json");
                let bytes = serde_json::to_vec(&value)
                    .map_err(|e| MobileControlError::Request(e.to_string()))?;
                Body::from(bytes)
            }
            None => Body::empty(),
        };
        let request = builder
            .body(body)
            .map_err(|e| MobileControlError::Request(e.to_string()))?;

        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .map_err(|e: std::convert::Infallible| MobileControlError::Dispatch(e.to_string()))?;
        // Hold the read guard across the dispatch so `close()` cannot observe
        // this call as finished before the response is actually produced.
        drop(closed);

        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .map_err(|e| MobileControlError::Decode(e.to_string()))?;
        if !status.is_success() {
            return Err(MobileControlError::Http {
                status,
                body: String::from_utf8_lossy(&bytes).into_owned(),
            });
        }
        serde_json::from_slice(&bytes).map_err(|e| MobileControlError::Decode(e.to_string()))
    }

    /// `GET /api/peers` — the discovered peer table.
    pub async fn list_peers(&self) -> Result<serde_json::Value, MobileControlError> {
        self.dispatch(Method::GET, "/api/peers", None).await
    }

    /// `GET /api/status` — node status summary.
    pub async fn status(&self) -> Result<serde_json::Value, MobileControlError> {
        self.dispatch(Method::GET, "/api/status", None).await
    }

    /// `GET /api/trust` — the trusted/blocked peer list.
    pub async fn trust_list(&self) -> Result<serde_json::Value, MobileControlError> {
        self.dispatch(Method::GET, "/api/trust", None).await
    }

    /// `GET /api/trust/pending` — peers awaiting a trust decision.
    pub async fn trust_pending(&self) -> Result<serde_json::Value, MobileControlError> {
        self.dispatch(Method::GET, "/api/trust/pending", None).await
    }

    /// `GET /api/files` — received/in-progress file transfers.
    pub async fn files(&self) -> Result<serde_json::Value, MobileControlError> {
        self.dispatch(Method::GET, "/api/files", None).await
    }

    /// `GET /api/messages/{peer}` — message history with a hex-encoded peer.
    pub async fn messages(&self, peer_hex: &str) -> Result<serde_json::Value, MobileControlError> {
        validate_peer_hex(peer_hex)?;
        self.dispatch(Method::GET, &format!("/api/messages/{peer_hex}"), None)
            .await
    }

    /// `POST /api/trust/add` — trust a peer by hex-encoded public key.
    pub async fn trust_peer(&self, pubkey: &str) -> Result<serde_json::Value, MobileControlError> {
        self.dispatch(
            Method::POST,
            "/api/trust/add",
            Some(serde_json::json!({ "public_key": pubkey })),
        )
        .await
    }

    /// `POST /api/trust/block` — block a peer by hex-encoded public key.
    pub async fn block_peer(&self, pubkey: &str) -> Result<serde_json::Value, MobileControlError> {
        self.dispatch(
            Method::POST,
            "/api/trust/block",
            Some(serde_json::json!({ "public_key": pubkey })),
        )
        .await
    }

    /// `POST /api/messages/send` — send a text message to a peer.
    pub async fn send_message(
        &self,
        to: &str,
        text: &str,
    ) -> Result<serde_json::Value, MobileControlError> {
        self.dispatch(
            Method::POST,
            "/api/messages/send",
            Some(serde_json::json!({ "to": to, "text": text })),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handlers::ApiState;

    fn test_state() -> ApiState {
        let (chunk_tx, chunk_rx) = tokio::sync::mpsc::channel(64);
        let (replay_tx, replay_rx) = tokio::sync::mpsc::unbounded_channel();
        let (shutdown_tx, _shutdown_rx) = tokio::sync::broadcast::channel(1);
        std::mem::forget(chunk_rx);
        std::mem::forget(replay_rx);

        let tmp = std::env::temp_dir().join(format!(
            "summit-mobile-control-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));

        let cache = summit_services::ChunkCache::new(tmp.join("cache")).unwrap();
        let reassembler =
            std::sync::Arc::new(summit_services::FileReassembler::new(tmp.join("files")));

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
            keypair: std::sync::Arc::new(summit_core::crypto::Keypair::generate()),
            file_transfer_path: tmp.join("received"),
            enabled_services: vec!["messaging".into()],
            replay_tx,
            shutdown_tx,
        }
    }

    #[tokio::test]
    async fn list_peers_matches_http_route() {
        let state = test_state();
        let token = MobileToken::from_bytes([3; 32]);
        let control = MobileControl::new(state.clone(), token.clone());

        let via_control = control.list_peers().await.unwrap();

        // Same data, fetched the "normal" way through the production router
        // over a real HTTP request, to prove the paths are identical.
        let app = production_router(state, Some(token.clone()));
        let request = Request::builder()
            .method(Method::GET)
            .uri("/api/peers")
            .header(header::AUTHORIZATION, token.bearer_value())
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let via_http: serde_json::Value = serde_json::from_slice(&bytes).unwrap();

        assert_eq!(via_control, via_http);
    }

    #[tokio::test]
    async fn wrong_or_missing_token_rejected_on_http_path() {
        let state = test_state();
        let token = MobileToken::from_bytes([9; 32]);
        let app = production_router(state, Some(token));

        let missing = Request::builder()
            .uri("/api/peers")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(missing).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );

        let wrong = Request::builder()
            .uri("/api/peers")
            .header(header::AUTHORIZATION, "Bearer nope")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.oneshot(wrong).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn trust_block_and_send_message_hit_real_routes() {
        let state = test_state();
        let token = MobileToken::from_bytes([5; 32]);
        let control = MobileControl::new(state.clone(), token);

        let peer_hex = "ab".repeat(32);
        let trusted = control.trust_peer(&peer_hex).await.unwrap();
        assert_eq!(trusted["public_key"], peer_hex);

        let blocked = control.block_peer(&peer_hex).await.unwrap();
        assert_eq!(blocked["public_key"], peer_hex);

        let sent = control.send_message(&peer_hex, "hi").await.unwrap();
        assert!(!sent["msg_id"].as_str().unwrap().is_empty());
    }

    #[tokio::test]
    async fn status_trust_pending_files_and_messages_hit_real_routes() {
        let state = test_state();
        let token = MobileToken::from_bytes([6; 32]);
        let control = MobileControl::new(state.clone(), token.clone());

        let status = control.status().await.unwrap();
        assert!(status.get("peers_discovered").is_some() || status.is_object());

        let trust = control.trust_list().await.unwrap();
        assert!(trust.is_object());

        let pending = control.trust_pending().await.unwrap();
        assert!(pending.is_object());

        let files = control.files().await.unwrap();
        assert!(files.is_object());

        let peer_hex = "cd".repeat(32);
        let messages = control.messages(&peer_hex).await.unwrap();
        assert_eq!(messages["peer_pubkey"], peer_hex);

        // Match the same HTTP route for one of them, as the existing test does.
        let app = production_router(state, Some(token.clone()));
        let request = Request::builder()
            .method(Method::GET)
            .uri("/api/status")
            .header(header::AUTHORIZATION, token.bearer_value())
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let via_http: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(status, via_http);
    }

    #[tokio::test]
    async fn messages_rejects_invalid_peer_hex_without_dispatching() {
        let state = test_state();
        let token = MobileToken::from_bytes([8; 32]);
        let control = MobileControl::new(state, token);

        for bad in [
            "",
            "not-hex",
            &"a".repeat(63),
            &"A".repeat(64),
            &"z".repeat(64),
        ] {
            match control.messages(bad).await {
                Err(MobileControlError::InvalidPeerKey) => {}
                other => panic!("expected InvalidPeerKey for {bad:?}, got {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn close_rejects_subsequent_calls() {
        let state = test_state();
        let token = MobileToken::from_bytes([1; 32]);
        let control = MobileControl::new(state, token);

        assert!(control.list_peers().await.is_ok());
        control.close().await;
        match control.list_peers().await {
            Err(MobileControlError::Closed) => {}
            other => panic!("expected Closed, got {other:?}"),
        }
        // Idempotent.
        control.close().await;
    }

    #[tokio::test]
    async fn call_racing_close_completes_or_errors_cleanly() {
        let state = test_state();
        let token = MobileToken::from_bytes([2; 32]);
        let control = MobileControl::new(state, token);

        let mut handles = Vec::new();
        for _ in 0..50 {
            let c = control.clone();
            handles.push(tokio::spawn(async move { c.list_peers().await }));
        }
        control.close().await;

        for h in handles {
            match h.await.unwrap() {
                Ok(_) | Err(MobileControlError::Closed) => {}
                Err(other) => panic!("unexpected error racing close: {other:?}"),
            }
        }
        // Channel stays closed afterwards.
        assert!(matches!(
            control.list_peers().await,
            Err(MobileControlError::Closed)
        ));
    }
}
