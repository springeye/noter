//! CORS integration tests: verify OPTIONS preflight handling and
//! `access-control-allow-origin` echo behavior for each
//! `NOTER_CORS_ORIGINS` configuration mode (unset / empty / list).

#![forbid(unsafe_code)]

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderValue, Request, StatusCode, header};
use noter_server::cors::cors_layer_from_env;
use tower::ServiceExt;

/// All tests in this file mutate the same process env var; cargo runs them
/// as threads within one process, so serialize on this mutex.
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Apply the layer built from `NOTER_CORS_ORIGINS` to the router, mirroring
/// what `run()` does. Panics if the env var yields no layer.
fn cors_router(app: Router) -> Router {
    app.layer(cors_layer_from_env().expect("CORS layer expected"))
}

/// OPTIONS preflight against a real route.
async fn preflight(app: Router, origin: &str) -> (StatusCode, HeaderMap) {
    let req = Request::builder()
        .method("OPTIONS")
        .uri("/api/auth/login")
        .header("origin", origin)
        .header("access-control-request-method", "POST")
        .header("access-control-request-headers", "authorization, content-type")
        .body(Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers();
    let get = |name: &'static str| {
        headers
            .get(name)
            .map(|v| v.to_str().unwrap().to_string())
    };
    let map = HeaderMap {
        allow_origin: get(header::ACCESS_CONTROL_ALLOW_ORIGIN.as_str()),
        allow_methods: get(header::ACCESS_CONTROL_ALLOW_METHODS.as_str()),
        allow_headers: get(header::ACCESS_CONTROL_ALLOW_HEADERS.as_str()),
    };
    (status, map)
}

struct HeaderMap {
    allow_origin: Option<String>,
    allow_methods: Option<String>,
    allow_headers: Option<String>,
}

fn stub_router() -> Router {
    // CORS layer needs no state; an empty router suffices for header checks.
    Router::new()
}

#[tokio::test]
async fn cors_unset_allows_all_origins_and_preflight() {
    let _guard = ENV_LOCK.lock().unwrap();
    // Unset: dev default, permissive (layer built after var is removed).
    std::env::remove_var("NOTER_CORS_ORIGINS");
    let app = cors_router(stub_router());

    let (status, h) = preflight(app.clone(), "http://localhost:8080").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(h.allow_origin.as_deref(), Some("*"));
    let methods = h.allow_methods.as_deref().unwrap_or("");
    assert!(
        methods == "*" || methods.split(',').any(|m| m.trim() == "POST"),
        "preflight must allow POST, got {methods:?}"
    );
    let headers = h.allow_headers.as_deref().unwrap_or("").to_lowercase();
    assert!(
        headers == "*" || headers.split(',').any(|h| h.trim() == "authorization"),
        "preflight must allow Authorization, got {headers:?}"
    );

    // Simple GET with an arbitrary origin echoes it back.
    let req = Request::builder()
        .method("GET")
        .uri("/healthz")
        .header("origin", "https://anywhere.example")
        .body(Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.headers().get("access-control-allow-origin").unwrap(), "*");
}

#[tokio::test]
async fn cors_empty_disables_cors_headers() {
    let _guard = ENV_LOCK.lock().unwrap();
    std::env::set_var("NOTER_CORS_ORIGINS", "");
    assert!(cors_layer_from_env().is_none(), "empty value must disable CORS");

    // Even without the layer attached, no CORS headers appear.
    let req = Request::builder()
        .method("GET")
        .uri("/healthz")
        .header("origin", "http://localhost:8080")
        .body(Body::empty())
        .unwrap();
    let res = stub_router().oneshot(req).await.unwrap();
    assert!(res.headers().get("access-control-allow-origin").is_none());
    std::env::remove_var("NOTER_CORS_ORIGINS");
}

#[tokio::test]
async fn cors_list_restricts_origins() {
    let _guard = ENV_LOCK.lock().unwrap();
    std::env::set_var(
        "NOTER_CORS_ORIGINS",
        "http://localhost:8080, https://noter.example.com",
    );
    let app = cors_router(stub_router());

    // Allowed origin: preflight OK and echoed.
    let (status, h) = preflight(app.clone(), "https://noter.example.com").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(h.allow_origin.as_deref(), Some("https://noter.example.com"));

    // Disallowed origin: no allow-origin header (browser will block).
    let (status, h) = preflight(app, "https://evil.example").await;
    assert_eq!(status, StatusCode::OK); // OPTIONS itself still answers
    assert!(
        h.allow_origin.is_none(),
        "disallowed origin must not get allow-origin header"
    );
    std::env::remove_var("NOTER_CORS_ORIGINS");
}

#[tokio::test]
async fn cors_list_allows_post_with_auth_header() {
    let _guard = ENV_LOCK.lock().unwrap();
    std::env::set_var("NOTER_CORS_ORIGINS", "http://localhost:8080");
    let app = cors_router(stub_router());

    // Real POST carrying Origin + Authorization: response must carry
    // access-control-allow-origin (mirrors a logged-in browser request).
    let req = Request::builder()
        .method("POST")
        .uri("/api/sync/pull")
        .header(header::ORIGIN, "http://localhost:8080")
        .header(header::AUTHORIZATION, "Bearer x")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(
        res.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN),
        Some(&HeaderValue::from_static("http://localhost:8080"))
    );
    std::env::remove_var("NOTER_CORS_ORIGINS");
}
