pub mod handlers;
pub mod mobile;

use axum::extract::DefaultBodyLimit;
use axum::routing::{delete, get, post};
use axum::Router;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::Response,
};
use tokio::net::TcpListener;

pub use mobile::{MobileControl, MobileControlError};

/// A fresh 256-bit secret, represented as lowercase hex in the bearer header.
#[derive(Clone)]
pub struct MobileToken([u8; 32]);
impl MobileToken {
    pub fn generate() -> anyhow::Result<Self> {
        let mut bytes = [0; 32];
        getrandom::getrandom(&mut bytes)
            .map_err(|e| anyhow::anyhow!("random token generation failed: {e}"))?;
        Ok(Self(bytes))
    }
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
    pub fn bearer_value(&self) -> String {
        format!("Bearer {}", hex::encode(self.0))
    }
    fn authorizes(&self, headers: &HeaderMap) -> bool {
        let mut values = headers.get_all(axum::http::header::AUTHORIZATION).iter();
        let Some(value) = values.next() else {
            return false;
        };
        if values.next().is_some() {
            return false;
        }
        let expected = self.bearer_value();
        let actual = value.as_bytes();
        if actual.len() != expected.len() {
            return false;
        }
        actual
            .iter()
            .zip(expected.as_bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
    }
}
async fn authorize(
    State(token): State<MobileToken>,
    request: axum::extract::Request,
    next: Next,
) -> Result<Response, StatusCode> {
    if !token.authorizes(request.headers()) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(next.run(request).await)
}
pub fn validate_mobile_listener(listener: &TcpListener) -> anyhow::Result<()> {
    validate_mobile_address(listener.local_addr()?)
}
fn validate_mobile_address(address: std::net::SocketAddr) -> anyhow::Result<()> {
    anyhow::ensure!(
        address.ip().is_loopback(),
        "mobile API listener must bind loopback"
    );
    Ok(())
}

pub use handlers::ApiState;

pub async fn serve(state: ApiState, port: u16) -> anyhow::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    serve_listener(state, listener, None).await
}

/// Build the production router: every `/api/...` route, with the mobile auth
/// middleware layered on when `mobile` is `Some`. `serve_listener` and
/// [`MobileControl`] both dispatch through this exact router so the
/// in-process path can never diverge from the networked one.
pub fn production_router(state: ApiState, mobile: Option<MobileToken>) -> Router {
    let mut api_routes = Router::new()
        .route("/status", get(handlers::handle_status))
        .route("/peers", get(handlers::handle_peers))
        .route("/cache", get(handlers::handle_cache))
        .route("/cache/clear", post(handlers::handle_cache_clear))
        .route(
            "/send",
            post(handlers::handle_send).layer(DefaultBodyLimit::max(256 * 1024 * 1024)),
        )
        .route("/files", get(handlers::handle_files))
        .route("/trust", get(handlers::handle_trust_list))
        .route("/trust/add", post(handlers::handle_trust_add))
        .route("/trust/block", post(handlers::handle_trust_block))
        .route("/trust/pending", get(handlers::handle_trust_pending))
        .route("/daemon/shutdown", post(handlers::handle_shutdown))
        .route("/sessions/{id}", delete(handlers::handle_session_drop))
        .route("/sessions/{id}", get(handlers::handle_session_inspect))
        .route("/schema", get(handlers::handle_schema_list))
        .route(
            "/messages/{peer_pubkey}",
            get(handlers::handle_get_messages),
        )
        .route("/messages/send", post(handlers::handle_send_message))
        .route("/services", get(handlers::handle_services));
    if mobile.is_none() {
        api_routes = api_routes
            .route("/compute/tasks", get(handlers::handle_compute_all_tasks))
            .route(
                "/compute/tasks/{peer_pubkey}",
                get(handlers::handle_compute_tasks),
            )
            .route("/compute/submit", post(handlers::handle_compute_submit));
    }
    let api_routes = api_routes.with_state(state);

    let mut app = Router::new().nest("/api", api_routes);
    if let Some(token) = mobile {
        app = app.layer(middleware::from_fn_with_state(token, authorize));
    }
    app
}

/// Serve an already-bound listener. Mobile callers must supply a token.
pub async fn serve_listener(
    state: ApiState,
    listener: TcpListener,
    mobile: Option<MobileToken>,
) -> anyhow::Result<()> {
    if mobile.is_some() {
        validate_mobile_listener(&listener)?;
    }
    let app = production_router(state, mobile);
    tracing::info!(port = listener.local_addr()?.port(), "API listening");
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod mobile_tests {
    use super::*;
    use axum::http::{HeaderMap, HeaderValue};

    #[test]
    fn mobile_token_requires_exact_bearer_header() {
        let token = MobileToken::from_bytes([7; 32]);
        let mut headers = HeaderMap::new();
        assert!(!token.authorizes(&headers));
        headers.insert("authorization", HeaderValue::from_static("Bearer wrong"));
        assert!(!token.authorizes(&headers));
        headers.insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {}", hex::encode([7; 32]))).unwrap(),
        );
        assert!(token.authorizes(&headers));
        headers.append("authorization", HeaderValue::from_static("Bearer wrong"));
        assert!(!token.authorizes(&headers));
    }

    #[tokio::test]
    async fn authentication_runs_before_handlers_and_fallbacks() {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt;
        let token = MobileToken::from_bytes([7; 32]);
        let app = Router::new()
            .route("/api/status", get(|| async { "ok" }))
            .route("/api/send", post(|| async { "ok" }))
            .layer(middleware::from_fn_with_state(token.clone(), authorize));
        for (method, path) in [
            ("GET", "/api/status"),
            ("POST", "/api/send"),
            ("POST", "/api/compute/submit"),
            ("GET", "/missing"),
        ] {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .body(Body::empty())
                .unwrap();
            assert_eq!(
                app.clone().oneshot(request).await.unwrap().status(),
                StatusCode::UNAUTHORIZED
            );
        }
        let request = Request::builder()
            .uri("/api/status")
            .header("authorization", token.bearer_value())
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(request).await.unwrap().status(),
            StatusCode::OK
        );
        let request = Request::builder()
            .method("POST")
            .uri("/api/compute/submit")
            .header("authorization", token.bearer_value())
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.oneshot(request).await.unwrap().status(),
            StatusCode::NOT_FOUND
        );
    }

    #[test]
    fn mobile_listener_rejects_non_loopback() {
        assert!(validate_mobile_address("0.0.0.0:1234".parse().unwrap()).is_err());
        assert!(validate_mobile_address("127.0.0.1:1234".parse().unwrap()).is_ok());
        assert!(validate_mobile_address("[::1]:1234".parse().unwrap()).is_ok());
    }
    #[test]
    fn generated_tokens_are_fresh() {
        assert_ne!(
            MobileToken::generate().unwrap().bearer_value(),
            MobileToken::generate().unwrap().bearer_value()
        );
    }
}
