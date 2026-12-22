//! noter server skeleton (Axum). Only `/healthz` is live; auth/sync/storage
//! modules are placeholders for the sync API designed in docs/design.md.

#![forbid(unsafe_code)]

pub mod auth;
pub mod storage;
pub mod sync;

use axum::{Router, routing::get};

async fn healthz() -> &'static str {
    "ok"
}

pub fn router() -> Router {
    Router::new().route("/healthz", get(healthz))
}

#[tokio::main]
async fn main() {
    let addr = std::env::var("NOTER_ADDR").unwrap_or_else(|_| "127.0.0.1:18080".to_string());
    let listener = tokio::net::TcpListener::bind(&addr).await.expect("bind failed");
    println!("noter-server listening on http://{addr}");
    axum::serve(listener, router()).await.expect("serve failed");
}
