//! Integration tests for edit-session locks: acquire/renew/release/conflict,
//! lazy heartbeat expiry + takeover, push gating, and SSE `lock_changed`.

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

/// Shared app so tests can backdate heartbeats via `state.locks`.
fn app_with_state(pool: sqlx::PgPool, dir: &std::path::Path) -> (Router, SharedState) {
    let state = SharedState::new(AppState::new(
        pool,
        dir.to_path_buf(),
        String::from("test-secret"),
    ));
    (router(state.clone()), state)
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
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, parsed)
}

async fn register_and_login(app: Router, email: &str) -> String {
    let (status, _) = call(
        app.clone(),
        "POST",
        "/api/auth/register",
        None,
        Some(json!({ "email": email, "password": "password123" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "register failed for {email}");
    let (status, body) = call(
        app,
        "POST",
        "/api/auth/login",
        None,
        Some(json!({ "email": email, "password": "password123" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login failed for {email}");
    body["token"].as_str().expect("token in login response").to_string()
}

async fn push_one(
    app: Router,
    token: &str,
    path: &str,
    content: &str,
    session: Option<&str>,
) -> (StatusCode, Value) {
    let mut entry = json!({
        "path": path,
        "hash": hash_hex(content),
        "size": content.len(),
        "content_base64": B64.encode(content),
        "deleted": false,
    });
    if let Some(s) = session {
        entry["session_id"] = json!(s);
    }
    call(app, "POST", "/api/sync/push", Some(token), Some(json!([entry]))).await
}

async fn acquire(app: Router, token: &str, path: &str, session: &str) -> (StatusCode, Value) {
    call(
        app,
        "POST",
        "/api/locks/acquire",
        Some(token),
        Some(json!({ "path": path, "session_id": session })),
    )
    .await
}

async fn lock_call(app: Router, uri: &str, token: &str, path: &str, session: &str) -> (StatusCode, Value) {
    call(
        app,
        "POST",
        uri,
        Some(token),
        Some(json!({ "path": path, "session_id": session })),
    )
    .await
}

fn aged_secs(state: &SharedState) -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    now - state.lock_ttl_secs as i64 - 1
}

#[sqlx::test]
async fn acquire_renew_and_release(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (app, _state) = app_with_state(pool, dir.path());
    let t = register_and_login(app.clone(), "locker@example.com").await;

    let (status, body) = acquire(app.clone(), &t, "notes/a.md", "s1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["path"], "notes/a.md");
    assert_eq!(body["holder_email"], "locker@example.com");

    // Same holder + session renews (200, not 409).
    let (status, _) = acquire(app.clone(), &t, "notes/a.md", "s1").await;
    assert_eq!(status, StatusCode::OK);

    // Heartbeat by the holder refreshes.
    let (status, _) = lock_call(app.clone(), "/api/locks/heartbeat", &t, "notes/a.md", "s1").await;
    assert_eq!(status, StatusCode::OK);

    // Release, and release again (idempotent).
    let (status, _) = lock_call(app.clone(), "/api/locks/release", &t, "notes/a.md", "s1").await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = lock_call(app, "/api/locks/release", &t, "notes/a.md", "s1").await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test]
async fn other_session_gets_409_with_holder_email(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (app, _state) = app_with_state(pool, dir.path());
    let t1 = register_and_login(app.clone(), "alice@example.com").await;

    let (status, _) = acquire(app.clone(), &t1, "shared.md", "sa").await;
    assert_eq!(status, StatusCode::OK);

    // A different editing session of the same account is "someone else".
    let (status, body) = acquire(app.clone(), &t1, "shared.md", "sb").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["holder_email"], "alice@example.com");
    assert!(body["error"].as_str().unwrap().contains("alice@example.com"));

    // Heartbeat and release by the non-holder session also 409.
    for uri in ["/api/locks/heartbeat", "/api/locks/release"] {
        let (status, body) = lock_call(app.clone(), uri, &t1, "shared.md", "sb").await;
        assert_eq!(status, StatusCode::CONFLICT, "{uri}");
        assert_eq!(body["holder_email"], "alice@example.com", "{uri}");
    }

    // After session sa releases, session sb can take the lock.
    let (status, _) = lock_call(app.clone(), "/api/locks/release", &t1, "shared.md", "sa").await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = acquire(app, &t1, "shared.md", "sb").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["holder_email"], "alice@example.com");
}

#[sqlx::test]
async fn locks_are_scoped_per_user_vault(pool: sqlx::PgPool) {
    // Each account syncs its own vault: alice holding a lock on doc.md must
    // NOT block bob from editing his own doc.md (no global path namespace).
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (app, _state) = app_with_state(pool, dir.path());
    let t1 = register_and_login(app.clone(), "alice@example.com").await;
    let t2 = register_and_login(app.clone(), "bob@example.com").await;

    let (status, _) = acquire(app.clone(), &t1, "doc.md", "sa").await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = acquire(app.clone(), &t2, "doc.md", "sb").await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = push_one(app, &t2, "doc.md", "bob writes", Some("sb")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body[0]["ok"], true);
}

#[sqlx::test]
async fn expired_lock_can_be_taken_over(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (app, state) = app_with_state(pool, dir.path());
    let t = register_and_login(app.clone(), "gone@example.com").await;

    let (status, _) = acquire(app.clone(), &t, "stale.md", "s1").await;
    assert_eq!(status, StatusCode::OK);

    // Backdate the heartbeat past the TTL (lazy expiry, no real sleep).
    // The first registered user in a fresh per-test database has id 1.
    assert!(state.locks.force_heartbeat(1, "stale.md", aged_secs(&state)).await);

    // A fresh session preempts the expired lock.
    let (status, body) = acquire(app.clone(), &t, "stale.md", "s2").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["holder_email"], "gone@example.com");

    // The aged-out session (s1) no longer renews: 409.
    let (status, _) = acquire(app, &t, "stale.md", "s1").await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn active_lists_only_own_live_locks(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (app, state) = app_with_state(pool, dir.path());
    let t = register_and_login(app.clone(), "multi@example.com").await;

    for p in ["a.md", "b.md"] {
        let (status, _) = acquire(app.clone(), &t, p, "s").await;
        assert_eq!(status, StatusCode::OK);
    }
    // Age out a.md; b.md stays fresh.
    assert!(state.locks.force_heartbeat(1, "a.md", aged_secs(&state)).await);

    let (status, body) = call(app, "GET", "/api/locks/active", Some(&t), None).await;
    assert_eq!(status, StatusCode::OK);
    let locks = body["locks"].as_array().unwrap();
    assert_eq!(locks.len(), 1, "expired lock must be pruned: {body}");
    assert_eq!(locks[0]["path"], "b.md");
    assert_eq!(locks[0]["session_id"], "s");
}

#[sqlx::test]
async fn push_locked_path_rejects_and_holder_write_releases(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (app, _state) = app_with_state(pool, dir.path());
    let t1 = register_and_login(app.clone(), "writer@example.com").await;

    let (status, _) = acquire(app.clone(), &t1, "doc.md", "s1").await;
    assert_eq!(status, StatusCode::OK);

    // A push from another session is rejected with the lock reason.
    let (status, body) =
        push_one(app.clone(), &t1, "doc.md", "other session", Some("s2")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body[0]["ok"], false);
    assert_eq!(body[0]["reason"], "locked by writer@example.com");

    // A sessionless push (plain sync client) is also rejected while the
    // editing session holds the lock.
    let (status, body) = push_one(app.clone(), &t1, "doc.md", "no session", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body[0]["ok"], false);
    assert_eq!(body[0]["reason"], "locked by writer@example.com");

    // Holder push succeeds AND releases the lock (write = give up edit right).
    let (status, body) =
        push_one(app.clone(), &t1, "doc.md", "holder writes", Some("s1")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body[0]["ok"], true);

    // The lock is gone: another session can now acquire and push.
    let (status, _) = acquire(app.clone(), &t1, "doc.md", "s2").await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = push_one(app, &t1, "doc.md", "now free", Some("s2")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body[0]["ok"], true);
}

#[sqlx::test]
async fn sse_broadcasts_lock_changed(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (app, _state) = app_with_state(pool, dir.path());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_app = app.clone();
    tokio::spawn(async move {
        axum::serve(listener, server_app).await.unwrap();
    });

    let token = register_and_login(app.clone(), "sseen@example.com").await;

    // Open the SSE connection (raw HTTP/1.1 GET over TCP). CRLF is spelled
    // with unicode escapes to survive tool-call JSON transport.
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let crlf = "\u{d}\u{a}";
    let req = format!(
        "GET /api/sync/sse HTTP/1.1{c}Host: {addr}{c}Authorization: Bearer {token}{c}Accept: text/event-stream{c}{c}",
        c = crlf
    );
    use tokio::io::AsyncWriteExt;
    stream.write_all(req.as_bytes()).await.unwrap();

    // Acquire and release: each must emit a lock_changed event.
    let (status, _) = acquire(app.clone(), &token, "sse-lock.md", "s1").await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = lock_call(app, "/api/locks/release", &token, "sse-lock.md", "s1").await;
    assert_eq!(status, StatusCode::OK);

    use tokio::io::AsyncReadExt;
    let mut buf = Vec::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut chunk = [0u8; 1024];
    loop {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for SSE 'lock_changed' events"
        );
        let n = tokio::time::timeout(std::time::Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .expect("read timeout")
            .expect("read error");
        if n == 0 {
            panic!("SSE connection closed before 'lock_changed' event");
        }
        buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&buf);
        if text.matches("event: lock_changed").count() >= 2 {
            break;
        }
    }
    let text = String::from_utf8_lossy(&buf);
    assert!(text.contains("\"change\":\"acquired\""), "missing acquired: {text}");
    assert!(text.contains("sse-lock.md"), "missing path: {text}");
    assert!(text.contains("sseen@example.com"), "missing holder email: {text}");
    assert!(text.contains("\"change\":\"released\""), "missing released: {text}");
}
