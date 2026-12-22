//! CORS support for browser (wasm) clients calling the API cross-origin.
//!
//! Configuration via `NOTER_CORS_ORIGINS`:
//! - unset            → development default: allow ALL origins (with a
//!                      startup warning logged by [`crate::run`])
//! - empty string     → CORS fully disabled (no CORS headers at all)
//! - comma-separated  → only the listed origins are allowed, e.g.
//!                      "http://localhost:8080,https://noter.example.com"
//!
//! Allowed request headers: `Authorization`, `Content-Type`.
//! Allowed methods: `GET`, `POST` (plus `OPTIONS` for preflights).

use axum::http::{HeaderName, HeaderValue, Method};
use tower_http::cors::{AllowOrigin, CorsLayer};

/// Headers browsers may send cross-origin.
const CORS_ALLOWED_HEADERS: &[&str] = &["authorization", "content-type"];

/// Build the CORS layer from `NOTER_CORS_ORIGINS`.
///
/// - `None` → do not attach any CORS middleware (empty string case).
/// - `Some(layer)` → apply via `Router::layer`.
pub fn cors_layer_from_env() -> Option<CorsLayer> {
    match std::env::var("NOTER_CORS_ORIGINS") {
        // Explicitly disabled: no CORS headers whatsoever.
        Ok(v) if v.trim().is_empty() => None,
        // Unset: development default, permissive.
        Err(_) => Some(CorsLayer::permissive()),
        // Configured: restrict to the listed origins.
        Ok(v) => {
            let origins: Vec<HeaderValue> = v
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(|s| HeaderValue::from_str(s).expect("invalid origin in NOTER_CORS_ORIGINS"))
                .collect();
            let headers: Vec<HeaderName> = CORS_ALLOWED_HEADERS
                .iter()
                .map(|h| HeaderName::from_lowercase(h.as_bytes()).expect("static header name"))
                .collect();
            Some(
                CorsLayer::new()
                    .allow_origin(AllowOrigin::list(origins))
                    .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
                    .allow_headers(headers),
            )
        }
    }
}
