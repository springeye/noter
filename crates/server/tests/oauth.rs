//! Integration tests for the GitHub OAuth flow: real PostgreSQL (via
//! #[sqlx::test]) + the real router, with the GitHub HTTP interaction
//! (token exchange + profile fetch) mocked by wiremock.

#![forbid(unsafe_code)]

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use noter_server::{AppState, SharedState, ensure_schema, router};
use serde_json::{Value, json};
use tower::ServiceExt;

/// Build the router with GitHub OAuth pointed at the given wiremock mock
/// server (web base = mock URL, api base = mock URL too; wiremock matches
/// by path).
async fn oauth_app(pool: sqlx::PgPool, dir: &std::path::Path, mock_uri: &str) -> Router {
    ensure_schema(&pool).await.unwrap();
    let mut state = AppState::new(pool, dir.to_path_buf(), "test-secret".to_string());
    state.github_client_id = Some("cid".to_string());
    state.github_client_secret = Some("csec".to_string());
    state.github_redirect_url = Some("http://front.test/callback".to_string());
    state.github_web_base = mock_uri.to_string();
    state.github_api_base = mock_uri.to_string();
    router(SharedState::new(state))
}

async fn plain_app(pool: sqlx::PgPool, dir: &std::path::Path) -> Router {
    ensure_schema(&pool).await.unwrap();
    let state = AppState::new(pool, dir.to_path_buf(), "test-secret".to_string());
    router(SharedState::new(state))
}

/// GET helper returning (status, Location header, parsed JSON body).
async fn get(app: &Router, uri: &str) -> (StatusCode, Option<String>, Value) {
    let req = Request::builder().method("GET").uri(uri).body(Body::empty()).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let location = res
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    let parsed = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, location, parsed)
}

async fn post_json(app: &Router, uri: &str, body: Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

/// GET with bearer token, returning (status, JSON).
async fn get_auth(app: &Router, uri: &str, token: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("GET")
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

/// Mock the GitHub token endpoint (any code accepted) and user endpoint
/// returning the given profile JSON.
async fn mock_github(profile: Value) -> wiremock::MockServer {
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path("/login/oauth/access_token"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "gho_test_token",
            "token_type": "bearer"
        })))
        .mount(&server)
        .await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/user"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(profile))
        .mount(&server)
        .await;
    server
}

#[sqlx::test]
async fn start_unconfigured_returns_501(pool: sqlx::PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let app = plain_app(pool, dir.path()).await;
    let (status, _loc, body) = get(&app, "/api/auth/github").await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(body["error"], "github oauth not configured");
}

#[sqlx::test]
async fn start_configured_redirects_to_github(pool: sqlx::PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let app = oauth_app(pool, dir.path(), "http://127.0.0.1:1").await;
    let (status, loc, _body) = get(&app, "/api/auth/github").await;
    assert_eq!(status, StatusCode::FOUND);
    let loc = loc.expect("Location header");
    assert!(loc.starts_with("http://127.0.0.1:1/login/oauth/authorize?client_id=cid"));
    assert!(loc.contains("redirect_uri="));
    assert!(loc.contains("scope=read:user"));
}

#[sqlx::test]
async fn callback_creates_oauth_user_and_valid_jwt(pool: sqlx::PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let server = mock_github(json!({
        "id": 4242, "login": "octocat", "email": "octo@example.com"
    }))
    .await;
    let app = oauth_app(pool.clone(), dir.path(), &server.uri()).await;

    let (status, loc, _body) = get(&app, "/api/auth/github/callback?code=abc").await;
    assert_eq!(status, StatusCode::FOUND);
    let loc = loc.expect("Location header");
    assert!(loc.starts_with("http://front.test/callback#token="), "got {loc}");
    let token = loc.rsplit('=').next().unwrap();

    // The issued JWT must authenticate against /api/auth/me.
    let (status, body) = get_auth(&app, "/api/auth/me", token).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["email"], "octo@example.com");

    // password_hash is empty (OAuth-only marker).
    let row: (String,) = sqlx::query_as("SELECT password_hash FROM users WHERE email = $1")
        .bind("octo@example.com")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(row.0, "");
}

#[sqlx::test]
async fn noreply_fallback_when_profile_email_null(pool: sqlx::PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let server = mock_github(json!({ "id": 7, "login": "noemail", "email": null })).await;
    let app = oauth_app(pool, dir.path(), &server.uri()).await;

    let (_status, loc, _body) = get(&app, "/api/auth/github/callback?code=abc").await;
    let loc = loc.expect("Location header");
    let token = loc.rsplit('=').next().unwrap();

    let (status, body) = get_auth(&app, "/api/auth/me", token).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["email"], "7+noemail@users.noreply.github.com");
}

#[sqlx::test]
async fn oauth_merges_with_existing_password_account(pool: sqlx::PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let server = mock_github(json!({
        "id": 99, "login": "merger", "email": "merge@example.com"
    }))
    .await;
    let app = oauth_app(pool, dir.path(), &server.uri()).await;

    // Create a password account first.
    let (status, body) = post_json(
        &app,
        "/api/auth/register",
        json!({"email": "merge@example.com", "password": "hunter2secret"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let existing_id = body["id"].as_i64().unwrap();

    // OAuth login with the same email must sign into the SAME account and
    // must not overwrite the password.
    let (_status, loc, _body) = get(&app, "/api/auth/github/callback?code=abc").await;
    let token = loc.expect("Location header").rsplit('=').next().unwrap().to_string();
    let (status, me) = get_auth(&app, "/api/auth/me", &token).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["id"].as_i64(), Some(existing_id));

    // The old password still works.
    let (status, body) = post_json(
        &app,
        "/api/auth/login",
        json!({"email": "merge@example.com", "password": "hunter2secret"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert!(body["token"].is_string());
}

#[sqlx::test]
async fn password_login_rejected_for_oauth_only_account(pool: sqlx::PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let server = mock_github(json!({
        "id": 5, "login": "only", "email": "only@example.com"
    }))
    .await;
    let app = oauth_app(pool, dir.path(), &server.uri()).await;

    let (_status, loc, _body) = get(&app, "/api/auth/github/callback?code=abc").await;
    assert!(loc.is_some());

    // Password login against the OAuth-only account: explicit error, not a
    // generic 401.
    let (status, body) = post_json(
        &app,
        "/api/auth/login",
        json!({"email": "only@example.com", "password": "whatever-pass"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body["error"],
        "this account signs in with GitHub OAuth; password login is not available"
    );
}
