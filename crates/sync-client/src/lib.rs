//! HTTP client for the noter sync server API.
//!
//! Mirrors the wire contract implemented in `noter-server`:
//! - POST /api/auth/register {email,password} -> 201 {id,email}
//! - POST /api/auth/login    {email,password} -> 200 {token}
//! - GET  /api/auth/me (Bearer)               -> 200 {id,email}
//! - POST /api/sync/push (Bearer) [{path,hash,size,content_base64,deleted}]
//!     -> [{path,ok,reason?}] (bare array — keep in sync with the server!)
//! - POST /api/sync/pull (Bearer) {snapshots:[{path,hash}], since_seq?}
//!     -> {to_pull:[...], to_delete:[path], conflicts:[path], max_seq?, changes?}
//! - GET  /api/sync/sse (Bearer) -> text/event-stream, event "changed"
//!
//! Uses reqwest with default features off (json + stream only) so the same
//! code compiles for native and wasm32-unknown-unknown.

#![forbid(unsafe_code)]

use std::sync::RwLock;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde::{Deserialize, Serialize};

pub mod sse;

pub use sse::{SyncEvent, SseStream};

/// Client-side error: transport failure, non-2xx API response (with the
/// server's `{"error": ...}` body message when present), or local misuse.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("api error {status}: {message}")]
    Api { status: u16, message: String },
    #[error("transport: {0}")]
    Transport(#[from] reqwest::Error),
    #[error("not logged in")]
    NoToken,
    #[error("invalid base64 content")]
    Base64(#[from] base64::DecodeError),
    #[error("malformed response body: {0}")]
    Json(#[from] serde_json::Error),
}

impl Error {
    /// HTTP status of an API error response, if any.
    pub fn status(&self) -> Option<u16> {
        match self {
            Error::Api { status, .. } => Some(*status),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Wire types (mirror noter-server structs; extra server fields are ignored
// because serde skips unknown fields by default).
// ---------------------------------------------------------------------------

/// {id, email} as returned by register and me.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserOut {
    pub id: i64,
    pub email: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Credentials {
    pub email: String,
    pub password: String,
}

/// One entry of a push change list. `content_base64` is required unless
/// `deleted` is true.
#[derive(Debug, Clone, Serialize)]
pub struct PushEntry {
    pub path: String,
    pub hash: String,
    pub size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_base64: Option<String>,
    #[serde(default)]
    pub deleted: bool,
}

impl PushEntry {
    /// Entry for a file upsert: base64-encodes the content and sizes it.
    pub fn file(path: impl Into<String>, hash: impl Into<String>, content: &[u8]) -> Self {
        Self {
            path: path.into(),
            hash: hash.into(),
            size: content.len() as u64,
            content_base64: Some(encode_content(content)),
            deleted: false,
        }
    }

    /// Entry for a local deletion (no content).
    pub fn tombstone(path: impl Into<String>, hash: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            hash: hash.into(),
            size: 0,
            content_base64: None,
            deleted: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PushResult {
    pub path: String,
    pub ok: bool,
    /// Reject reason; present only when `ok` is false (server extension).
    pub reason: Option<String>,
}

/// One entry of the client's local snapshot sent for pull diffing.
#[derive(Debug, Clone, Serialize)]
pub struct PullSnapshot {
    pub path: String,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ToPull {
    pub path: String,
    pub hash: String,
    pub size: u64,
    pub content_base64: String,
}

impl ToPull {
    /// Decoded file content.
    pub fn content(&self) -> Result<Vec<u8>, Error> {
        decode_content(&self.content_base64)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct PullResponse {
    pub to_pull: Vec<ToPull>,
    pub to_delete: Vec<String>,
    /// Paths where local and server versions diverge; each is ALSO present
    /// in `to_pull` (server copy for `xxx.conflict.md` materialization).
    pub conflicts: Vec<String>,
    /// The server's current highest change seq (change-cursor protocol).
    /// `None` from old servers that do not implement the cursor; clients
    /// must treat a missing field as "cursor not available".
    #[serde(default)]
    pub max_seq: Option<i64>,
    /// Raw change-log entries served in incremental mode; `None` in
    /// snapshot mode (field absent on the wire).
    #[serde(default)]
    pub changes: Option<Vec<ChangeEntry>>,
}

/// One change-log entry from an incremental pull response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChangeEntry {
    pub seq: i64,
    pub path: String,
    /// `"upsert"` or `"delete"`.
    pub op: String,
}

// ---------------------------------------------------------------------------
// base64 helpers
// ---------------------------------------------------------------------------

/// Standard (padded) base64 encode, matching the server's encoder.
pub fn encode_content(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

/// Standard (padded) base64 decode for `content_base64` fields.
pub fn decode_content(encoded: &str) -> Result<Vec<u8>, Error> {
    Ok(B64.decode(encoded)?)
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

/// Sync API client. Clonable; clones share the bearer token.
#[derive(Debug, Clone)]
pub struct SyncClient {
    base_url: String,
    http: reqwest::Client,
    token: std::sync::Arc<RwLock<Option<String>>>,
}

impl SyncClient {
    /// Build a client for a server root, e.g. `http://127.0.0.1:18080`.
    /// A trailing slash on `base_url` is tolerated.
    pub fn new(base_url: impl Into<String>) -> Result<Self, Error> {
        let base_url = base_url.into().trim_end_matches('/').to_string();
        Ok(Self {
            base_url,
            http: reqwest::Client::builder().build()?,
            token: std::sync::Arc::new(RwLock::new(None)),
        })
    }

    /// Bearer token set by a successful [`SyncClient::login`].
    pub fn token(&self) -> Option<String> {
        self.token.read().expect("token lock poisoned").clone()
    }

    /// Install a bearer token obtained elsewhere (e.g. restored from the
    /// OS keyring at app startup) without a login round-trip. Token
    /// validity is settled by the next API call.
    pub fn set_token(&self, token: &str) {
        *self.token.write().expect("token lock poisoned") = Some(token.to_owned());
    }

    /// POST /api/auth/register -> 201 {id,email}. Does not set the token;
    /// call [`SyncClient::login`] afterwards.
    pub async fn register(&self, email: &str, password: &str) -> Result<UserOut, Error> {
        self.send_json(
            reqwest::Method::POST,
            "/api/auth/register",
            Some(&Credentials { email: email.into(), password: password.into() }),
        )
        .await
    }

    /// POST /api/auth/login -> 200 {token}. Stores the token on the client.
    pub async fn login(&self, email: &str, password: &str) -> Result<(), Error> {
        let resp: serde_json::Value = self
            .send_json(
                reqwest::Method::POST,
                "/api/auth/login",
                Some(&Credentials { email: email.into(), password: password.into() }),
            )
            .await?;
        use serde::de::Error as _;
        let token = resp
            .get("token")
            .and_then(|t| t.as_str())
            .ok_or_else(|| Error::Json(serde_json::Error::missing_field("token")))?;
        *self.token.write().expect("token lock poisoned") = Some(token.to_string());
        Ok(())
    }

    /// GET /api/auth/me with the stored bearer token.
    pub async fn me(&self) -> Result<UserOut, Error> {
        let _ = self.require_token()?;
        self.send_json(reqwest::Method::GET, "/api/auth/me", None::<&()>).await
    }

    /// POST /api/sync/push. Returns one result per entry, in order.
    pub async fn push(&self, entries: Vec<PushEntry>) -> Result<Vec<PushResult>, Error> {
        let _ = self.require_token()?;
        // Wire contract: the server responds with a BARE ARRAY of results
        // ([{path, ok, reason?}]), NOT a {"results": [...]} wrapper — see
        // crates/server/src/sync.rs push handler and the README API table.
        let results: Vec<PushResult> =
            self.send_json(reqwest::Method::POST, "/api/sync/push", Some(&entries)).await?;
        Ok(results)
    }

    /// POST /api/sync/pull. `snapshots` is the client's local (path, hash)
    /// list; the server diffs it and returns what to download/delete/conflict.
    pub async fn pull(&self, snapshots: Vec<PullSnapshot>) -> Result<PullResponse, Error> {
        self.pull_inner(snapshots, None).await
    }

    /// POST /api/sync/pull with a change cursor (`since_seq`): the server
    /// returns only the changes after that seq (incremental mode). The
    /// response's `max_seq` is the new cursor to persist after a successful
    /// sync; `None` means the server predates the cursor protocol.
    pub async fn pull_since(
        &self,
        snapshots: Vec<PullSnapshot>,
        since_seq: i64,
    ) -> Result<PullResponse, Error> {
        self.pull_inner(snapshots, Some(since_seq)).await
    }

    async fn pull_inner(
        &self,
        snapshots: Vec<PullSnapshot>,
        since_seq: Option<i64>,
    ) -> Result<PullResponse, Error> {
        let _ = self.require_token()?;
        self.send_json(
            reqwest::Method::POST,
            "/api/sync/pull",
            Some(&PullRequest { snapshots, since_seq }),
        )
        .await
    }

    /// GET /api/sync/sse with the stored bearer token (the server authenticates
    /// SSE via the same `Authorization: Bearer` header as other endpoints).
    /// Returns a stream yielding [`SyncEvent::Changed`] per server push.
    pub async fn sse(&self) -> Result<SseStream, Error> {
        let token = self.require_token()?;
        let url = format!("{}/api/sync/sse", self.base_url);
        let response = self
            .http
            .get(&url)
            .header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"))
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .send()
            .await?
            .error_for_status()
            .map_err(Self::to_api_error)?;
        Ok(SseStream::new(response))
    }

    // -- internals ----------------------------------------------------------

    fn require_token(&self) -> Result<String, Error> {
        self.token().ok_or(Error::NoToken)
    }

    fn to_api_error(err: reqwest::Error) -> Error {
        let status = err.status().map(|s| s.as_u16()).unwrap_or(0);
        Error::Api { status, message: err.to_string() }
    }

    /// Shared request helper for JSON endpoints: attach bearer when we have a
    /// token, send/expect JSON, map non-2xx to [`Error::Api`] using the
    /// server's `{"error": msg}` body.
    async fn send_json<B, T>(&self, method: reqwest::Method, path: &str, body: Option<&B>) -> Result<T, Error>
    where
        B: Serialize,
        T: for<'de> Deserialize<'de>,
    {
        let url = format!("{}{}", self.base_url, path);
        let mut req = self.http.request(method, &url);
        if let Some(token) = self.token() {
            req = req.header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"));
        }
        match body {
            Some(body) => req = req.json(body),
            None => req = req.header(reqwest::header::ACCEPT, "application/json"),
        }
        let response = req.send().await?;

        let status = response.status();
        if !status.is_success() {
            // Server error bodies are {"error": "..."}; fall back to raw text.
            let message = response
                .text()
                .await
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                .and_then(|value| value.get("error").and_then(|e| e.as_str()).map(str::to_string))
                .unwrap_or_else(|| status.canonical_reason().unwrap_or("error").to_string());
            return Err(Error::Api { status: status.as_u16(), message });
        }

        response.json().await.map_err(Error::from)
    }
}

/// Body of POST /api/sync/pull. Private; exists only to shape the request.
#[derive(Debug, Serialize)]
struct PullRequest {
    snapshots: Vec<PullSnapshot>,
    /// Change cursor: omitted on the wire when absent (legacy shape).
    #[serde(skip_serializing_if = "Option::is_none")]
    since_seq: Option<i64>,
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    async fn client_for(server: &MockServer) -> SyncClient {
        SyncClient::new(server.uri()).expect("client")
    }

    /// Mount the standard POST /api/auth/login stub returning tok-1.
    async fn login_stub(server: &MockServer) {
        Mock::given(method("POST"))
            .and(path("/api/auth/login"))
            .respond_with(ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"token": "tok-1"})))
            .mount(server)
            .await;
    }

    #[tokio::test]
    async fn register_returns_user_and_201() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/auth/register"))
            .and(body_partial_json(serde_json::json!({"email": "a@b.c", "password": "pw"})))
            .respond_with(
                ResponseTemplate::new(201).set_body_json(serde_json::json!({"id": 1, "email": "a@b.c"})),
            )
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        let user = client.register("a@b.c", "pw").await.expect("register");
        assert_eq!(user, UserOut { id: 1, email: "a@b.c".into() });
        // Register does not authenticate.
        assert!(client.token().is_none());
    }

    #[tokio::test]
    async fn login_stores_token_and_me_sends_bearer() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/auth/login"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"token": "tok-1"})))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/auth/me"))
            .and(header("authorization", "Bearer tok-1"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"id": 7, "email": "u@v.w"})),
            )
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        login_stub(&server).await;
        client.login("u@v.w", "pw").await.expect("login");
        assert_eq!(client.token().as_deref(), Some("tok-1"));
        let me = client.me().await.expect("me");
        assert_eq!(me.id, 7);
        assert_eq!(me.email, "u@v.w");
    }

    #[tokio::test]
    async fn me_without_login_is_client_side_error() {
        let server = MockServer::start().await;
        let client = client_for(&server).await;
        let err = client.me().await.expect_err("no token");
        assert!(matches!(err, Error::NoToken));
    }

    #[tokio::test]
    async fn unauthorized_401_propagates_with_server_message() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/auth/me"))
            .respond_with(
                ResponseTemplate::new(401)
                    .set_body_json(serde_json::json!({"error": "invalid token"})),
            )
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        login_stub(&server).await;
        client.login("u@v.w", "pw").await.expect("login");
        let err = client.me().await.expect_err("401");
        match err {
            Error::Api { status, message } => {
                assert_eq!(status, 401);
                assert_eq!(message, "invalid token");
            }
            other => panic!("expected Api error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn push_sends_wire_shape_and_parses_results() {
        let server = MockServer::start().await;
        // Verify the exact push entry shape the server deserializes.
        Mock::given(method("POST"))
            .and(path("/api/sync/push"))
            .and(header("authorization", "Bearer tok-1"))
            .and(body_partial_json(serde_json::json!([
                {"path": "a.md", "hash": "h1", "size": 3, "content_base64": "YWJj", "deleted": false},
                {"path": "b.md", "hash": "h2", "deleted": true}])))
            // Server responds with a bare array (wire contract).
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
                {"path": "a.md", "ok": true},
                {"path": "b.md", "ok": false, "reason": "bad path"}
            ])))
            .expect(1)
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        login_stub(&server).await;
        client.login("u@v.w", "pw").await.expect("login");
        let results = client
            .push(vec![
                PushEntry::file("a.md", "h1", b"abc"),
                PushEntry::tombstone("b.md", "h2"),
            ])
            .await
            .expect("push");
        assert_eq!(results.len(), 2);
        assert!(results[0].ok);
        assert_eq!(results[0].reason, None);
        assert!(!results[1].ok);
        assert_eq!(results[1].reason.as_deref(), Some("bad path"));
        server.verify().await;
    }

    #[tokio::test]
    async fn push_reject_maps_400_to_api_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/sync/push"))
            .respond_with(
                ResponseTemplate::new(400)
                    .set_body_json(serde_json::json!({"error": "content_base64 is not valid base64"})),
            )
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        login_stub(&server).await;
        client.login("u@v.w", "pw").await.expect("login");
        let err = client.push(vec![PushEntry::file("a.md", "h1", b"abc")]).await.expect_err("400");
        assert_eq!(err.status(), Some(400));
    }

    #[tokio::test]
    async fn pull_parses_full_response_shape() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/sync/pull"))
            .and(header("authorization", "Bearer tok-1"))
            .and(body_partial_json(serde_json::json!({"snapshots": [{"path": "a.md", "hash": "old"}]})))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "to_pull": [{"path": "a.md", "hash": "new", "size": 3, "content_base64": "YWJj"}],
                "to_delete": ["gone.md"],
                "conflicts": ["a.md"]
            })))
            .expect(1)
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        login_stub(&server).await;
        client.login("u@v.w", "pw").await.expect("login");
        let resp = client
            .pull(vec![PullSnapshot { path: "a.md".into(), hash: "old".into() }])
            .await
            .expect("pull");
        assert_eq!(resp.to_pull.len(), 1);
        assert_eq!(resp.to_pull[0].content().expect("decode"), b"abc");
        assert_eq!(resp.to_delete, vec!["gone.md".to_string()]);
        assert_eq!(resp.conflicts, vec!["a.md".to_string()]);
        // Old-server shape: no cursor fields on the wire -> None.
        assert_eq!(resp.max_seq, None);
        assert_eq!(resp.changes, None);
        server.verify().await;
    }

    #[tokio::test]
    async fn pull_since_sends_cursor_and_parses_max_seq() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/sync/pull"))
            .and(header("authorization", "Bearer tok-1"))
            .and(body_partial_json(
                serde_json::json!({"since_seq": 41, "snapshots": [{"path": "a.md", "hash": "h1"}]}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "to_pull": [{"path": "b.md", "hash": "h2", "size": 3, "content_base64": "YWJj"}],
                "to_delete": ["gone.md"],
                "conflicts": [],
                "max_seq": 42,
                "changes": [
                    {"seq": 42, "path": "b.md", "op": "upsert"},
                    {"seq": 43, "path": "gone.md", "op": "delete"}
                ]
            })))
            .expect(1)
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        login_stub(&server).await;
        client.login("u@v.w", "pw").await.expect("login");
        let resp = client
            .pull_since(vec![PullSnapshot { path: "a.md".into(), hash: "h1".into() }], 41)
            .await
            .expect("pull");
        assert_eq!(resp.max_seq, Some(42));
        let changes = resp.changes.expect("changes present");
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].op, "upsert");
        assert_eq!(changes[1].op, "delete");
        assert_eq!(resp.to_pull.len(), 1);
        server.verify().await;
    }

    #[tokio::test]
    async fn unknown_fields_in_responses_are_tolerated() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/sync/push"))
            .respond_with(ResponseTemplate::new(200)
                .set_body_json(serde_json::json!([{"path": "a.md", "ok": true, "future_field": 42}])))
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        login_stub(&server).await;
        client.login("u@v.w", "pw").await.expect("login");
        let results = client.push(vec![PushEntry::file("a.md", "h1", b"abc")]).await.expect("push");
        assert!(results[0].ok);
    }

    #[test]
    fn content_base64_roundtrip() {
        let content = vec![0u8, 1, 250, 255, b'x'];
        let encoded = encode_content(&content);
        assert_eq!(decode_content(&encoded).expect("decode"), content);
    }

    #[tokio::test]
    async fn sse_requires_login_before_connect() {
        let server = MockServer::start().await;
        let client = client_for(&server).await;
        let err = client.sse().await.expect_err("no token");
        assert!(matches!(err, Error::NoToken));
    }

    #[tokio::test]
    async fn sse_connects_with_bearer_header_and_yields_changed() {
        let server = MockServer::start().await;
        // Two events plus a keep-alive comment, then the connection ends.
        let body = ": keepalive\n\n\r\nevent: changed\r\ndata: 1\r\n\r\n: ping\n\nevent: other\ndata: x\n\nevent: changed\ndata: 2\n\n";
        Mock::given(method("GET"))
            .and(path("/api/sync/sse"))
            .and(header("authorization", "Bearer tok-1"))
            .and(header("accept", "text/event-stream"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "text/event-stream")
                    .set_body_string(body),
            )
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        login_stub(&server).await;
        client.login("u@v.w", "pw").await.expect("login");
        use futures_util::StreamExt as _;
        let events: Vec<SyncEvent> = client
            .sse()
            .await
            .expect("sse connect")
            .events()
            .map(|e| e.expect("event"))
            .collect()
            .await;
        // "other" events are filtered out; keep-alive comments are ignored.
        assert_eq!(events, vec![SyncEvent::Changed, SyncEvent::Changed]);
    }
}
