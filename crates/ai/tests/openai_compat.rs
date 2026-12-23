//! Tests for the OpenAI-compatible provider against a wiremock server.
//! No real network calls are made.

use noter_ai::{build_provider, AiError, AiSettings, CompletionRequest, Message, Provider, ProviderKind, Role};
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn req() -> CompletionRequest {
    let mut r = CompletionRequest::new(
        "gpt-4o-mini",
        vec![
            Message::new(Role::System, "be terse"),
            Message::new(Role::User, "hi"),
        ],
    );
    r.max_tokens = Some(64);
    r.temperature = Some(0.5);
    r
}

fn ok_body() -> serde_json::Value {
    serde_json::json!({
        "id": "c1",
        "model": "gpt-4o-mini",
        "choices": [
            {"index": 0, "message": {"role": "assistant", "content": "hello!"}}
        ],
        "usage": {"total_tokens": 42}
    })
}

#[tokio::test]
async fn request_shape_and_response_parse() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("Authorization", "Bearer sk-test"))
        .and(header("Content-Type", "application/json"))
        .and(body_partial_json(serde_json::json!({
            "model": "gpt-4o-mini",
            "max_tokens": 64,
            "temperature": 0.5,
            "messages": [
                {"role": "system", "content": "be terse"},
                {"role": "user", "content": "hi"}
            ]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
        .mount(&server)
        .await;

    let provider = noter_ai::OpenAiCompatProvider::new(
        Some(server.uri() + "/v1"),
        Some("sk-test".into()),
    )
    .unwrap();
    let resp = provider.complete(req()).await.unwrap();
    assert_eq!(resp.content, "hello!");
    assert_eq!(resp.model, "gpt-4o-mini");
    assert_eq!(resp.total_tokens, Some(42));
}

#[tokio::test]
async fn auth_failure_maps_to_authentication() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401).set_body_string("bad key"))
        .mount(&server)
        .await;
    let provider =
        noter_ai::OpenAiCompatProvider::new(Some(server.uri()), Some("sk-bad".into())).unwrap();
    let err = provider.complete(req()).await.unwrap_err();
    assert!(matches!(err, AiError::Authentication { status: 401 }), "got {err:?}");
}

#[tokio::test]
async fn rate_limit_maps_to_rate_limited() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&server)
        .await;
    let provider =
        noter_ai::OpenAiCompatProvider::new(Some(server.uri()), Some("sk-x".into())).unwrap();
    let err = provider.complete(req()).await.unwrap_err();
    assert!(matches!(err, AiError::RateLimited), "got {err:?}");
}

#[tokio::test]
async fn malformed_response_maps_to_response_format() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>not json</html>"))
        .mount(&server)
        .await;
    let provider =
        noter_ai::OpenAiCompatProvider::new(Some(server.uri()), Some("sk-x".into())).unwrap();
    let err = provider.complete(req()).await.unwrap_err();
    assert!(matches!(err, AiError::ResponseFormat(_)), "got {err:?}");
}

#[tokio::test]
async fn missing_choices_maps_to_response_format() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({"choices": []})),
        )
        .mount(&server)
        .await;
    let provider =
        noter_ai::OpenAiCompatProvider::new(Some(server.uri()), Some("sk-x".into())).unwrap();
    let err = provider.complete(req()).await.unwrap_err();
    assert!(matches!(err, AiError::ResponseFormat(_)), "got {err:?}");
}

#[tokio::test]
async fn settings_build_openai_compat() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
        .mount(&server)
        .await;
    let mut settings = AiSettings::new(ProviderKind::OpenAiCompat, "gpt-4o-mini");
    settings.base_url = Some(server.uri());
    settings.api_key = Some(noter_ai::SecretString::new("sk-test"));
    let provider = build_provider(&settings).unwrap();
    let resp = provider
        .complete(CompletionRequest::new(
            "gpt-4o-mini",
            vec![Message::new(Role::User, "hi")],
        ))
        .await
        .unwrap();
    assert_eq!(resp.content, "hello!");
}

#[test]
fn api_key_never_leaks_in_debug_or_json() {
    let mut settings = AiSettings::new(ProviderKind::OpenAiCompat, "m");
    settings.api_key = Some(noter_ai::SecretString::new("super-secret-key"));
    let dbg = format!("{settings:?}");
    assert!(!dbg.contains("super-secret-key"));
    let json = settings.to_json_safe();
    assert!(!json.contains("super-secret-key"));
}





#[tokio::test]
async fn streaming_roundtrip_emits_deltas() {
    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}\n\n",
        "data: [DONE]\n\n",
    );
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .and(body_partial_json(serde_json::json!({"stream": true})))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(&server)
        .await;

    let provider =
        noter_ai::OpenAiCompatProvider::new(Some(server.uri()), Some("sk-test".into())).unwrap();
    let mut stream = provider.complete_stream(req()).await.unwrap();
    let mut parts = Vec::new();
    while let Some(item) = tokio_stream::StreamExt::next(&mut stream).await {
        parts.push(item.unwrap());
    }
    assert_eq!(parts.join(""), "Hello");
}

#[tokio::test]
async fn streaming_midstream_error_maps_to_response_format() {
    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n",
        "data: {not json}\n\n",
    );
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(&server)
        .await;
    let provider =
        noter_ai::OpenAiCompatProvider::new(Some(server.uri()), Some("sk-x".into())).unwrap();
    let mut stream = provider.complete_stream(req()).await.unwrap();
    let first = tokio_stream::StreamExt::next(&mut stream).await.unwrap().unwrap();
    assert_eq!(first, "ok");
    let err = tokio_stream::StreamExt::next(&mut stream).await.unwrap().unwrap_err();
    assert!(matches!(err, AiError::ResponseFormat(_)), "got {err:?}");
}
