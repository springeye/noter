//! noter server: accounts (argon2 + JWT), file sync API, SSE change signals.
//!
//! Architecture (per docs/design.md):
//! - PostgreSQL stores accounts + per-file metadata (path/hash/size/deleted).
//! - File contents live on server disk under `data/<user_id>/<path>`.
//! - Snapshot comparison reuses the pure `noter-sync-engine::diff` core.
//! - SSE pushes a bare "changed" signal per user; clients then re-diff.

#![forbid(unsafe_code)]

pub mod ai;
pub mod auth;
pub mod cors;
pub mod locks;
pub mod oauth;
pub mod storage;
pub mod sync;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use axum::{Json, Router, http::StatusCode, routing::{get, post}};
use tokio::sync::{Mutex, broadcast};

/// Uniform error response body: `{"error": "..."}`.
pub type ApiError = (StatusCode, Json<serde_json::Value>);

/// Build an ApiError from a displayable failure (internal server errors).
pub fn server_error(e: impl std::fmt::Display) -> ApiError {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(serde_json::json!({ "error": e.to_string() })),
    )
}

/// Shared application state. `events` maps user_id -> broadcast sender so
/// every SSE connection of a user receives each change signal.
pub struct AppState {
    pub pool: sqlx::PgPool,
    pub data_dir: PathBuf,
    pub jwt_secret: String,
    pub events: Mutex<HashMap<i64, broadcast::Sender<()>>>,
    /// Push: reject entries whose file exceeds this many bytes
    /// (NOTER_MAX_FILE_SIZE, default 5 MB).
    pub max_file_size: u64,
    /// Push: max requests per user per 60s fixed window
    /// (NOTER_RATE_LIMIT, default 60); excess returns 429.
    pub rate_limit: u32,
    /// Per-user push rate counters: user_id -> (count, window_start_secs).
    pub push_counters: Mutex<HashMap<i64, (u32, u64)>>,
    /// Hosted AI provider account (NOTER_AI_* env); None = `/api/ai/chat`
    /// answers 501 "hosted ai not configured".
    pub hosted_ai: Option<crate::ai::HostedAi>,
    /// AI proxy: max requests per user per 60s fixed window
    /// (NOTER_AI_RATE_LIMIT, default 10); excess returns 429.
    pub ai_rate_limit: u32,
    /// AI proxy: hard cap for request `max_tokens` and the default when the
    /// request omits it (NOTER_AI_MAX_TOKENS, default 1024).
    pub ai_max_tokens: u32,
    /// Per-user AI rate counters: user_id -> (count, window_start_secs).
    pub ai_counters: Mutex<HashMap<i64, (u32, u64)>>,
    /// Edit-session lock table (route D). In-memory, single instance only;
    /// see the `locks` module docs for the expiry and persistence trade-offs.
    pub locks: crate::locks::LockTable,
    /// Per-user SSE senders for `lock_changed` events: user_id -> sender.
    pub lock_events: Mutex<HashMap<i64, broadcast::Sender<String>>>,
    /// Lock heartbeat TTL in seconds (NOTER_LOCK_TTL, default 30): a lock
    /// with no heartbeat for this long is treated as expired (lazy checks).
    pub lock_ttl_secs: u64,
    /// GitHub OAuth client id (NOTER_GITHUB_CLIENT_ID); None = OAuth disabled.
    pub github_client_id: Option<String>,
    /// GitHub OAuth client secret (NOTER_GITHUB_SECRET).
    pub github_client_secret: Option<String>,
    /// Frontend URL GitHub redirects back to (NOTER_GITHUB_REDIRECT_URL);
    /// also the fragment-redirect target after a successful callback.
    pub github_redirect_url: Option<String>,
    /// GitHub web base (token/authorize endpoints). Overridable in tests.
    pub github_web_base: String,
    /// GitHub REST API base (/user, /user/emails). Overridable in tests.
    pub github_api_base: String,
    /// Shared HTTP client for outbound OAuth calls.
    pub http_client: reqwest::Client,
}

pub type SharedState = Arc<AppState>;

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

impl AppState {
    pub fn new(pool: sqlx::PgPool, data_dir: PathBuf, jwt_secret: String) -> Self {
        Self {
            pool,
            data_dir,
            jwt_secret,
            events: Mutex::new(HashMap::new()),
            max_file_size: env_u64("NOTER_MAX_FILE_SIZE", 5 * 1024 * 1024),
            rate_limit: env_u64("NOTER_RATE_LIMIT", 60) as u32,
            push_counters: Mutex::new(HashMap::new()),
            hosted_ai: crate::ai::hosted_ai_from_env(),
            ai_rate_limit: env_u64("NOTER_AI_RATE_LIMIT", 10) as u32,
            ai_max_tokens: env_u64("NOTER_AI_MAX_TOKENS", 1024) as u32,
            ai_counters: Mutex::new(HashMap::new()),
            locks: crate::locks::LockTable::default(),
            lock_events: Mutex::new(HashMap::new()),
            lock_ttl_secs: env_u64("NOTER_LOCK_TTL", 30),
            github_client_id: std::env::var("NOTER_GITHUB_CLIENT_ID").ok(),
            github_client_secret: std::env::var("NOTER_GITHUB_SECRET").ok(),
            github_redirect_url: std::env::var("NOTER_GITHUB_REDIRECT_URL").ok(),
            github_web_base: "https://github.com".to_string(),
            github_api_base: "https://api.github.com".to_string(),
            http_client: reqwest::Client::new(),
        }
    }
}

/// Broadcast a bare change signal to all live SSE connections of `user_id`.
/// Errors are ignored (no listeners / lagged receivers): clients re-diff on
/// connect, so missed signals are harmless by design.
pub fn notify_changed(state: &SharedState, user_id: i64) {
    let state = Arc::clone(state);
    tokio::spawn(async move {
        let mut map = state.events.lock().await;
        let sender = map
            .entry(user_id)
            .or_insert_with(|| broadcast::channel(64).0);
        // Dropping the returned receiver is fine: sender must stay alive.
        let _ = sender.send(());
    });
}

/// Idempotent schema bootstrap. Chosen over sqlx::migrate to keep the deploy
/// surface minimal for iteration 2; called once at startup and in tests.
pub async fn ensure_schema(pool: &sqlx::PgPool) -> Result<(), sqlx::Error> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS users (
            id            BIGSERIAL PRIMARY KEY,
            email         TEXT NOT NULL UNIQUE,
            password_hash TEXT NOT NULL,
            created_at    BIGINT NOT NULL
        )",
    )
    .execute(pool)
    .await?;
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS file_meta (
            id         BIGSERIAL PRIMARY KEY,
            user_id    BIGINT NOT NULL REFERENCES users(id),
            path       TEXT NOT NULL,
            hash       TEXT NOT NULL,
            size       BIGINT NOT NULL,
            deleted    BOOLEAN NOT NULL DEFAULT FALSE,
            updated_at BIGINT NOT NULL,
            UNIQUE (user_id, path)
        )",
    )
    .execute(pool)
    .await?;
    // Global change log for the change-cursor (incremental sync) protocol:
    // one row per accepted write (upsert or delete tombstone), with a
    // monotonically increasing sequence. Clients remember the highest seq
    // they have seen and pull only `seq > since_seq` afterwards.
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS changes (
            seq     BIGSERIAL PRIMARY KEY,
            user_id BIGINT NOT NULL REFERENCES users(id),
            path    TEXT NOT NULL,
            op      TEXT NOT NULL,
            created_at BIGINT NOT NULL
        )",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Full API router with state applied.
pub fn router(state: SharedState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/api/auth/register", post(auth::register))
        .route("/api/auth/login", post(auth::login))
        .route("/api/auth/me", get(auth::me))
        .route("/api/auth/github", get(oauth::github_start))
        .route("/api/auth/github/callback", get(oauth::github_callback))
        .route("/api/sync/push", post(sync::push))
        .route("/api/sync/pull", post(sync::pull))
        .route("/api/sync/sse", get(sync::sse))
        .route("/api/locks/acquire", post(locks::acquire))
        .route("/api/locks/heartbeat", post(locks::heartbeat))
        .route("/api/locks/release", post(locks::release))
        .route("/api/locks/active", get(locks::active))
        .route(
            "/api/ai/chat",
            post(ai::chat).layer(axum::extract::DefaultBodyLimit::max(ai::AI_BODY_LIMIT)),
        )
        .with_state(state)
}

async fn healthz() -> &'static str {
    "ok"
}

pub async fn run() {
    let addr = std::env::var("NOTER_ADDR").unwrap_or_else(|_| "127.0.0.1:18080".to_string());
    let db_url = std::env::var("NOTER_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://noter:noter@127.0.0.1:15432/noter".to_string());
    let jwt_secret =
        std::env::var("NOTER_JWT_SECRET").unwrap_or_else(|_| "noter-dev-secret-change-me".to_string());
    let data_dir = std::env::var("NOTER_DATA_DIR").unwrap_or_else(|_| "data".to_string());
    if std::env::var("NOTER_CORS_ORIGINS").is_err() {
        eprintln!(
            "WARNING: NOTER_CORS_ORIGINS is not set; CORS allows ALL origins (dev default). \
             Set it to a comma-separated origin list in production, or to an empty string to disable CORS."
        );
    }

    let pool = match sqlx::postgres::PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(std::time::Duration::from_secs(5))
        .connect(&db_url)
        .await
    {
        Ok(p) => p,
        Err(e) => {
            eprintln!(
                "FATAL: cannot connect to PostgreSQL at {db_url}: {e}\n\
                 Start the dev database first (see README.md):\n  \
                 docker run -d --name noter-pg -p 127.0.0.1:15432:5432 \
                 -e POSTGRES_USER=noter -e POSTGRES_PASSWORD=noter -e POSTGRES_DB=noter postgres:16-alpine"
            );
            std::process::exit(1);
        }
    };
    println!("connected to PostgreSQL");

    ensure_schema(&pool).await.expect("schema bootstrap failed");

    let state = SharedState::new(AppState::new(pool, PathBuf::from(data_dir), jwt_secret));

    let app_router = match cors::cors_layer_from_env() {
        Some(layer) => router(state).layer(layer),
        None => {
            println!("CORS disabled (NOTER_CORS_ORIGINS is empty)");
            router(state)
        }
    };

    let listener = tokio::net::TcpListener::bind(&addr).await.expect("bind failed");
    println!("noter-server listening on http://{addr}");
    axum::serve(listener, app_router).await.expect("serve failed");
}
