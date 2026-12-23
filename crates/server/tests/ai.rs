//! Hosted AI proxy tests (`POST /api/ai/chat`): real PostgreSQL via
//! `#[sqlx::test]`, upstream provider mocked by wiremock (OpenAI-compatible
//! `/chat/completions`). The hosted provider is injected directly into
//! `AppState::hosted_ai` because env vars cannot be set per-test in a
//! parallel test binary.

#![forbid(unsafe_code)]

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use noter_ai::{AiSettings, ProviderKind, SecretString};
use noter_server::{AppState, SharedState, ensure_schema, router};
use serde_json::{Value, json};
use tower::ServiceExt;

fn app(pool: sqlx::PgPool, hosted: Option<noter_server::ai::HostedAi>, ai_rate_limit: u32) -> Router {
    let mut state = AppState::new(pool, std::env::temp_dir(), "test-secret".to_string());
    state.hosted_ai = hosted;
    state.ai_rate_limit = ai_rate_limit;
    router(SharedState::new(state))
}

/// Hosted provider pointed at the given mock upstream URL.
fn hosted(base_url: &str) -> Option<noter_server::ai::HostedAi> {
    let settings = AiSettings {
        provider_kind: ProviderKind::OpenAiCompat,
        base_url: Some(base_url.to_string()),
        model: "test-model".to_string(),
        api_key: Some(SecretString::new("mock-hosted-key")),
    };
    noter_server::ai::hosted_ai_for_test(&settings)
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

async fn register_and_login(app: Router, email: &str) -> String {
    let (status, _) = call(
        app.clone(),
        "POST",
        "/api/auth/register",
        None,
        Some(json!({ "email": email, "password": "password-123" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "register failed for {email}");
    let (status, body) = call(
        app,
        "POST",
        "/api/auth/login",
        None,
        Some(json!({ "email": email, "password": "password-123" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login failed for {email}");
    body["token"].as_str().expect("token in login response").to_string()
}

fn chat_body() -> Value {
    json!({
        "messages": [{ "role": "user", "content": "hello" }],
        "stream": false
    })
}

/// Standard OpenAI-compatible completion response body.
fn upstream_ok() -> Value {
    json!({
        "choices": [{
            "message": { "role": "assistant", "content": "hi there" }
        }]
    })
}

#[sqlx::test]
async fn not_configured_returns_501(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let app = app(pool, None, 10);
    let token = register_and_login(app.clone(), "nc@example.com").await;
    let (status, body) = call(app, "POST", "/api/ai/chat", Some(&token), Some(chat_body())).await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(body["error"], "hosted ai not configured");
}

#[sqlx::test]
async fn unauthenticated_returns_401(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let app = app(pool, None, 10);
    let (status, body) = call(app, "POST", "/api/ai/chat", None, Some(chat_body())).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(body["error"].is_string());
}

#[sqlx::test]
async fn roundtrip_through_mock_upstream(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let mock = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path("/chat/completions"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(upstream_ok()))
        .mount(&mock)
        .await;
    let app = app(pool, hosted(&mock.uri()), 10);

    let token = register_and_login(app.clone(), "rt@example.com").await;
    let (status, body) = call(app, "POST", "/api/ai/chat", Some(&token), Some(chat_body())).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["content"], "hi there");

    // The upstream call carried the hosted key and the clamped model.
    let reqs = mock.received_requests().await.expect("received requests");
    assert_eq!(reqs.len(), 1);
    let sent: Value = serde_json::from_slice(&reqs[0].body).unwrap();
    assert_eq!(sent["model"], "test-model");
    let auth = String::from_utf8_lossy(
        &reqs[0].headers.get("authorization").expect("auth header").as_bytes(),
    );
    assert_eq!(auth, "Bearer mock-hosted-key");
}

#[sqlx::test]
async fn max_tokens_clamped_to_cap(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let mock = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path("/chat/completions"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(upstream_ok()))
        .mount(&mock)
        .await;
    let app = app(pool, hosted(&mock.uri()), 10);

    let token = register_and_login(app.clone(), "clamp@example.com").await;
    let mut body = chat_body();
    body["max_tokens"] = json!(100000);
    let (status, _) = call(app, "POST", "/api/ai/chat", Some(&token), Some(body)).await;
    assert_eq!(status, StatusCode::OK);

    let reqs = mock.received_requests().await.unwrap();
    let sent: Value = serde_json::from_slice(&reqs[0].body).unwrap();
    assert_eq!(sent["max_tokens"], 1024, "max_tokens must be clamped to the default cap");
}

#[sqlx::test]
async fn rate_limit_returns_429(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let mock = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path("/chat/completions"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(upstream_ok()))
        .mount(&mock)
        .await;
    let app = app(pool, hosted(&mock.uri()), 2); // tiny budget

    let token = register_and_login(app.clone(), "rl@example.com").await;
    let (s1, _) = call(app.clone(), "POST", "/api/ai/chat", Some(&token), Some(chat_body())).await;
    let (s2, _) = call(app.clone(), "POST", "/api/ai/chat", Some(&token), Some(chat_body())).await;
    let (s3, body) = call(app.clone(), "POST", "/api/ai/chat", Some(&token), Some(chat_body())).await;
    assert_eq!(s1, StatusCode::OK);
    assert_eq!(s2, StatusCode::OK);
    assert_eq!(s3, StatusCode::TOO_MANY_REQUESTS);
    assert!(body["error"].as_str().unwrap().contains("rate limit"));

    // Another user has an independent budget.
    let token2 = register_and_login(app.clone(), "rl2@example.com").await;
    let (s, _) = call(app, "POST", "/api/ai/chat", Some(&token2), Some(chat_body())).await;
    assert_eq!(s, StatusCode::OK);
}

#[sqlx::test]
async fn upstream_5xx_is_passed_through(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let mock = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path("/chat/completions"))
        .respond_with(
            wiremock::ResponseTemplate::new(503).set_body_string("upstream exploded"),
        )
        .mount(&mock)
        .await;
    let app = app(pool, hosted(&mock.uri()), 10);

    let token = register_and_login(app.clone(), "up@example.com").await;
    let (status, body) = call(app, "POST", "/api/ai/chat", Some(&token), Some(chat_body())).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "upstream status must pass through");
    assert!(
        body["error"].as_str().unwrap().contains("upstream ai error"),
        "body: {body}"
    );
}

#[sqlx::test]
async fn stream_true_is_rejected(pool: sqlx::PgPool) {
    ensure_schema(&pool).await.unwrap();
    let mock = wiremock::MockServer::start().await;
    let app = app(pool, hosted(&mock.uri()), 10);

    let token = register_and_login(app.clone(), "st@example.com").await;
    let mut body = chat_body();
    body["stream"] = json!(true);
    let (status, _) = call(app, "POST", "/api/ai/chat", Some(&token), Some(body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // No request reached the upstream.
    assert!(mock.received_requests().await.unwrap_or_default().is_empty());
}
