//! Integration tests: real PostgreSQL (via #[sqlx::test] per-test databases,
//! driven by DATABASE_URL pointing at the noter-pg container) + the real
//! router through tower's oneshot client. SSE is verified over a live TCP
//! listener because its body never terminates.

#![forbid(unsafe_code)]

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use noter_server::{AppState, SharedState, ensure_schema, router};
use serde_json::{Value, json};
use tower::ServiceExt;

fn hash_hex(content: &str) -> String {
    blake3::hash(content.as_bytes()).to_hex().to_string()
}

fn app(pool: sqlx::PgPool, dir: &std::path::Path) -> Router {
    app_with(pool, dir, |_| {})
}

/// Like `app`, but lets a test tweak limits (file size cap, rate limit)
/// before the router is built.
fn app_with(
    pool: sqlx::PgPool,
    dir: &std::path::Path,
    tweak: impl FnOnce(&mut AppState),
) -> Router {
    let mut state = AppState::new(pool, dir.to_path_buf(), "test-secret".to_string());
    tweak(&mut state);
    router(SharedState::new(state))
}

/// GET/POST helper returning (status, parsed JSON body).
async fn call(
    app: Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {t}"));
    }
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Body::from(
            body.map(|v| v.to_string()).unwrap_or_default(),
        ))
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 8 * 1024 * 1024).await.unwrap();
    let parsed = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::String(
            String::from_utf8_lossy(&bytes).into_owned(),
        ))
    };
    (status, parsed)
}

async fn register_and_login(app: Router, email: &str, password: &str) -> String {
    let (status, _) = call(
        app.clone(),
        "POST",
        "/api/auth/register",
        None,
        Some(json!({ "email": email, "password": password })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "register failed for {email}");
    let (status, body) = call(
        app,
        "POST",
        "/api/auth/login",
        None,
        Some(json!({ "email": email, "password": password })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login failed for {email}");
    body["token"].as_str().expect("token in login response").to_string()
}

/// Push one entry; `content: None` means a deletion.
async fn push_one(app: Router, token: &str, path: &str, content: Option<&str>) -> (StatusCode, Value) {
    let entry = match content {
        None => json!({ "path": path, "hash": hash_hex(""), "size": 0, "deleted": true }),
        Some(c) => json!({
            "path": path,
            "hash": hash_hex(c),
            "size": c.len(),
            "content_base64": B64.encode(c),
            "deleted": false,
        }),
    };
    call(app, "POST", "/api/sync/push", Some(token), Some(json!([entry]))).await
}

async fn pull(app: Router, token: &str, snapshots: Value) -> (StatusCode, Value) {
    pull_since(app, token, snapshots, None).await
}

/// Pull with an optional change cursor (`since_seq`).
async fn pull_since(
    app: Router,
    token: &str,
    snapshots: Value,
    since_seq: Option<i64>,
) -> (StatusCode, Value) {
    let mut body = json!({ "snapshots": snapshots });
    if let Some(seq) = since_seq {
        body["since_seq"] = json!(seq);
    }
    call(app, "POST", "/api/sync/pull", Some(token), Some(body)).await
}

#[sqlx::test]
async fn auth_register_login_me(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = app(pool, dir.path());

    // register: 201 {id, email}
    let (status, body) = call(
        app.clone(),
        "POST",
        "/api/auth/register",
        None,
        Some(json!({ "email": "alice@example.com", "password": "password123" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(body["id"].is_i64());
    assert_eq!(body["email"], "alice@example.com");

    // duplicate email -> 409 {error}
    let (status, body) = call(
        app.clone(),
        "POST",
        "/api/auth/register",
        None,
        Some(json!({ "email": "alice@example.com", "password": "password123" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"].is_string());

    // invalid email / short password -> 400 {error}
    for bad in [
        json!({ "email": "no-at-sign", "password": "password123" }),
        json!({ "email": "ok@example.com", "password": "short" }),
    ] {
        let (status, body) = call(app.clone(), "POST", "/api/auth/register", None, Some(bad)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].is_string());
    }

    // login: correct -> 200 {token}
    let (status, body) = call(
        app.clone(),
        "POST",
        "/api/auth/login",
        None,
        Some(json!({ "email": "alice@example.com", "password": "password123" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let token = body["token"].as_str().unwrap().to_string();
    assert!(!token.is_empty());

    // wrong password / unknown user -> 401
    for creds in [
        json!({ "email": "alice@example.com", "password": "wrong-password" }),
        json!({ "email": "ghost@example.com", "password": "password123" }),
    ] {
        let (status, _) = call(app.clone(), "POST", "/api/auth/login", None, Some(creds)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    // /me with token -> 200 {id, email}
    let (status, body) = call(app.clone(), "GET", "/api/auth/me", Some(&token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["email"], "alice@example.com");
    assert!(body["id"].is_i64());

    // /me without / garbage token -> 401 {error}
    for token in [None, Some("not-a-jwt")] {
        let (status, body) = call(app.clone(), "GET", "/api/auth/me", token, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(body["error"].is_string());
    }

    // protected sync API without token -> 401
    let (status, _) = pull(app, "", json!([])).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn push_pull_roundtrip(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = app(pool, dir.path());
    let token = register_and_login(app.clone(), "rt@example.com", "password123").await;

    // push a file -> results [{path, ok: true}]
    let content = "# hello\n- [ ] todo";
    let (status, body) = push_one(app.clone(), &token, "notes/a.md", Some(content)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body[0]["path"], "notes/a.md");
    assert_eq!(body[0]["ok"], true);

    // push with a wrong hash -> ok: false + reason
    let bad = json!([{
        "path": "notes/bad.md",
        "hash": "deadbeef",
        "size": content.len(),
        "content_base64": B64.encode(content),
        "deleted": false,
    }]);
    let (status, body) = call(app.clone(), "POST", "/api/sync/push", Some(&token), Some(bad)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body[0]["ok"], false);
    assert!(body[0]["reason"].as_str().unwrap().contains("hash mismatch"));

    // invalid path -> ok: false
    let evil = json!([{ "path": "../evil.md", "hash": hash_hex(content), "size": content.len(), "content_base64": B64.encode(content), "deleted": false }]);
    let (_, body) = call(app.clone(), "POST", "/api/sync/push", Some(&token), Some(evil)).await;
    assert_eq!(body[0]["ok"], false);

    // empty snapshot -> everything comes back in to_pull with content_base64
    let (status, body) = pull(app.clone(), &token, json!([])).await;
    assert_eq!(status, StatusCode::OK);
    let pulls = body["to_pull"].as_array().unwrap();
    assert_eq!(pulls.len(), 1);
    assert_eq!(pulls[0]["path"], "notes/a.md");
    assert_eq!(pulls[0]["hash"], hash_hex(content));
    assert_eq!(pulls[0]["content_base64"], B64.encode(content));

    // identical snapshot -> nothing to do
    let (status, body) = pull(app.clone(), &token, json!([{ "path": "notes/a.md", "hash": hash_hex(content) }])).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["to_pull"].as_array().unwrap().len(), 0);
    assert_eq!(body["conflicts"].as_array().unwrap().len(), 0);
    assert_eq!(body["to_delete"].as_array().unwrap().len(), 0);

    // locally "modified" snapshot -> conflict (path listed; server copy also
    // delivered via to_pull so the client can materialize .conflict.md)
    let (status, body) = pull(app.clone(), &token, json!([{ "path": "notes/a.md", "hash": hash_hex("# other") }])).await;
    assert_eq!(status, StatusCode::OK);
    let conflicts = body["conflicts"].as_array().unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0], json!("notes/a.md"));
    let pulls = body["to_pull"].as_array().unwrap();
    assert_eq!(pulls.len(), 1);
    assert_eq!(pulls[0]["path"], "notes/a.md");
    assert_eq!(pulls[0]["content_base64"], B64.encode(content));

    // Full snapshot: known-identical file + client-only file -> no pull noise
    // (client-only paths are push territory; identical paths match server).
    let (status, body) = pull(app, &token, json!([
        { "path": "notes/a.md", "hash": hash_hex(content) },
        { "path": "notes/only-local.md", "hash": hash_hex("x") }
    ])).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["to_pull"].as_array().unwrap().len(), 0);
    assert_eq!(body["conflicts"].as_array().unwrap().len(), 0);
}

/// Snapshot pulls carry `max_seq` so a first sync can establish the cursor;
/// incremental pulls (since_seq) return only the changes after it, with
/// deletions in the stream, and stay conflict-free.
#[sqlx::test]
async fn change_cursor_incremental_pull(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = app(pool, dir.path());
    let token = register_and_login(app.clone(), "cur@example.com", "password123").await;

    let v1 = "# v1";
    let (_, body) = push_one(app.clone(), &token, "notes/a.md", Some(v1)).await;
    assert_eq!(body[0]["ok"], true);
    let (_, body) = push_one(app.clone(), &token, "notes/b.md", Some("# b")).await;
    assert_eq!(body[0]["ok"], true);

    // First (snapshot) sync: full result + max_seq to persist as cursor.
    let (status, body) = pull(app.clone(), &token, json!([])).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["to_pull"].as_array().unwrap().len(), 2);
    assert_eq!(body["conflicts"].as_array().unwrap().len(), 0);
    assert!(body["changes"].is_null(), "snapshot mode has no changes field");
    let cursor = body["max_seq"].as_i64().expect("max_seq in snapshot pull");
    assert!(cursor > 0);

    // Second client round of writes after the first sync.
    let v2 = "# v2 edited";
    let (_, body) = push_one(app.clone(), &token, "notes/a.md", Some(v2)).await;
    assert_eq!(body[0]["ok"], true);
    let (_, body) = push_one(app.clone(), &token, "notes/b.md", None).await;
    assert_eq!(body[0]["ok"], true);
    let (_, body) = push_one(app.clone(), &token, "notes/c.md", Some("# c")).await;
    assert_eq!(body[0]["ok"], true);

    // Incremental pull from the cursor: only a.md (edited) and c.md (new)
    // in to_pull; b.md in to_delete; no conflicts; changes list present and
    // ordered; max_seq advanced past the cursor.
    let (status, body) = pull_since(app.clone(), &token, json!([]), Some(cursor)).await;
    assert_eq!(status, StatusCode::OK);
    let pulls = body["to_pull"].as_array().unwrap();
    let mut paths: Vec<&str> = pulls.iter().map(|p| p["path"].as_str().unwrap()).collect();
    paths.sort();
    assert_eq!(paths, vec!["notes/a.md", "notes/c.md"]);
    let a = pulls.iter().find(|p| p["path"] == "notes/a.md").unwrap();
    assert_eq!(a["content_base64"], B64.encode(v2));
    assert_eq!(a["hash"], hash_hex(v2));
    assert_eq!(body["to_delete"], json!(["notes/b.md"]));
    assert_eq!(body["conflicts"].as_array().unwrap().len(), 0);
    let changes = body["changes"].as_array().expect("changes in incremental pull");
    assert!(changes.len() >= 3, "all three writes in the change stream");
    let seqs: Vec<i64> = changes.iter().map(|c| c["seq"].as_i64().unwrap()).collect();
    let mut sorted = seqs.clone();
    sorted.sort();
    assert_eq!(seqs, sorted, "changes ordered by seq");
    assert!(seqs.iter().all(|s| *s > cursor), "only changes after the cursor");
    assert!(
        changes.iter().any(|c| c["op"] == "delete" && c["path"] == "notes/b.md"),
        "deletions appear in the change stream"
    );
    assert!(body["max_seq"].as_i64().unwrap() > cursor);

    // Fully caught-up cursor: incremental pull returns nothing.
    let caught_up = body["max_seq"].as_i64().unwrap();
    let (status, body) = pull_since(app, &token, json!([]), Some(caught_up)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["to_pull"].as_array().unwrap().len(), 0);
    assert_eq!(body["to_delete"].as_array().unwrap().len(), 0);
}

/// A pull without `since_seq` keeps the legacy full-snapshot behavior (all
/// files come back, conflicts still detected) — old clients are unaffected.
#[sqlx::test]
async fn pull_without_since_stays_full_snapshot(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = app(pool, dir.path());
    let token = register_and_login(app.clone(), "snap@example.com", "password123").await;

    let content = "# full snapshot";
    let (_, body) = push_one(app.clone(), &token, "notes/f.md", Some(content)).await;
    assert_eq!(body[0]["ok"], true);
    let (_, body) = push_one(app.clone(), &token, "notes/old.md", Some("# old")).await;
    assert_eq!(body[0]["ok"], true);

    // Identical snapshot for f.md, stale hash -> conflict, and old.md absent
    // from the snapshot -> pulled in full. Exactly the legacy semantics.
    let (status, body) = pull(app.clone(), &token, json!([
        { "path": "notes/f.md", "hash": hash_hex("# locally changed") }
    ])).await;
    assert_eq!(status, StatusCode::OK);
    let pulls = body["to_pull"].as_array().unwrap();
    assert_eq!(pulls.len(), 2, "old.md pulled + f.md conflict copy");
    assert_eq!(body["conflicts"], json!(["notes/f.md"]));
    assert!(body["max_seq"].is_i64(), "max_seq present for cursor establishment");

    // max_seq reflects every accepted write (2 pushes so far).
    assert!(body["max_seq"].as_i64().unwrap() >= 2);
}

#[sqlx::test]
async fn delete_propagation(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = app(pool, dir.path());
    let token = register_and_login(app.clone(), "del@example.com", "password123").await;

    let content = "# to be deleted";
    let (status, _) = push_one(app.clone(), &token, "notes/d.md", Some(content)).await;
    assert_eq!(status, StatusCode::OK);

    // push deletion -> accepted
    let (status, body) = push_one(app.clone(), &token, "notes/d.md", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body[0]["ok"], true);

    // client still holding the file -> pull says delete it
    let (status, body) = pull(app, &token, json!([{ "path": "notes/d.md", "hash": hash_hex(content) }])).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["to_delete"], json!(["notes/d.md"]));
    assert_eq!(body["to_pull"].as_array().unwrap().len(), 0);
}

#[sqlx::test]
async fn users_are_isolated(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = app(pool, dir.path());
    let t1 = register_and_login(app.clone(), "u1@example.com", "password123").await;
    let t2 = register_and_login(app.clone(), "u2@example.com", "password123").await;

    let (status, _) = push_one(app.clone(), &t1, "notes/mine.md", Some("u1 content")).await;
    assert_eq!(status, StatusCode::OK);

    // u2 sees nothing of u1's files
    let (status, body) = pull(app, &t2, json!([])).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["to_pull"].as_array().unwrap().len(), 0);
}

#[sqlx::test]
async fn sse_receives_changed_signal(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = app(pool.clone(), dir.path());

    // Serve the router for real so the SSE connection can stay open while we
    // push through a oneshot client; both share the same AppState broadcast.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_app = app.clone();
    tokio::spawn(async move {
        axum::serve(listener, server_app).await.unwrap();
    });

    let token = register_and_login(app.clone(), "sse@example.com", "password123").await;

    // Open the SSE connection (raw HTTP/1.1 GET over TCP).
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "GET /api/sync/sse HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nAccept: text/event-stream\r\n\r\n"
    );
    use tokio::io::AsyncWriteExt;
    stream.write_all(req.as_bytes()).await.unwrap();

    // Push a file through the oneshot client.
    let (status, _) = push_one(app.clone(), &token, "notes/sse.md", Some("signal me")).await;
    assert_eq!(status, StatusCode::OK);

    // The connection must eventually see the bare "changed" event.
    use tokio::io::AsyncReadExt;
    let mut buf = Vec::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut chunk = [0u8; 1024];
    loop {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for SSE 'changed' event"
        );
        let n = tokio::time::timeout(std::time::Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .expect("read timeout")
            .expect("read error");
        if n == 0 {
            panic!("SSE connection closed before 'changed' event");
        }
        buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&buf);
        if text.contains("event: changed") {
            break;
        }
    }
    let text = String::from_utf8_lossy(&buf);
    assert!(text.starts_with("HTTP/1.1 200 OK"));
    assert!(text.contains("text/event-stream"));
}

#[sqlx::test]
async fn push_rejects_oversized_file(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = app_with(pool, dir.path(), |s| s.max_file_size = 64);
    let token = register_and_login(app.clone(), "big@example.com", "password123").await;

    // File above the cap -> per-entry reject with an explanatory reason.
    let big = "x".repeat(100);
    let (status, body) = push_one(app.clone(), &token, "notes/big.md", Some(&big)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body[0]["path"], "notes/big.md");
    assert_eq!(body[0]["ok"], false);
    let reason = body[0]["reason"].as_str().unwrap();
    assert!(reason.contains("file too large"), "reason: {reason}");
    assert!(reason.contains("64"), "reason must state the limit: {reason}");

    // Small files still go through; oversized one must not exist server-side.
    let (status, body) = push_one(app.clone(), &token, "notes/small.md", Some("tiny")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body[0]["ok"], true);
    let (_, body) = pull(app, &token, json!([])).await;
    let pulls = body["to_pull"].as_array().unwrap();
    assert_eq!(pulls.len(), 1);
    assert_eq!(pulls[0]["path"], "notes/small.md");
}

#[sqlx::test]
async fn push_rate_limit_returns_429(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = app_with(pool, dir.path(), |s| s.rate_limit = 3);
    let token = register_and_login(app.clone(), "rl@example.com", "password123").await;

    // First 3 requests within the window pass.
    for i in 0..3 {
        let (status, _) = push_one(app.clone(), &token, &format!("notes/f{i}.md"), Some("c")).await;
        assert_eq!(status, StatusCode::OK, "request {i} should pass");
    }
    // 4th request -> 429 {"error": ...}
    let (status, body) = push_one(app.clone(), &token, "notes/f3.md", Some("c")).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(body["error"].as_str().unwrap().contains("rate limit"));

    // Other users are not throttled by this user's budget.
    let other = register_and_login(app.clone(), "rl2@example.com", "password123").await;
    let (status, body) = push_one(app, &other, "notes/other.md", Some("c")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body[0]["ok"], true);
}
