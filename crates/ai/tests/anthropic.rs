//! Tests for the Anthropic provider against a wiremock server.

use noter_ai::{AiError, CompletionRequest, Message, Provider, Role};
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn req() -> CompletionRequest {
    let mut r = CompletionRequest::new(
        "claude-sonnet-4",
        vec![
            Message::new(Role::System, "be terse"),
            Message::new(Role::User, "hi"),
        ],
    );
    r.max_tokens = Some(64);
    r.temperature = Some(0.5);
    r
}

#[tokio::test]
async fn request_shape_and_response_parse() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        
        
        .and(body_partial_json(serde_json::json!({
            "model": "claude-sonnet-4",
            "max_tokens": 64,
            "temperature": 0.5,
            "system": "be terse",
            "messages": [
                {"role": "user", "content": "hi"}
            ]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": "msg_1",
            "model": "claude-sonnet-4",
            "content": [
                {"type": "text", "text": "first"},
                {"type": "text", "text": "second"}
            ],
            "usage": {"input_tokens": 10, "output_tokens": 5}
        })))
        .mount(&server)
        .await;

    let provider = noter_ai::AnthropicProvider::new(
        Some(server.uri()),
        Some("sk-ant-test".into()),
    )
    .unwrap();
    let resp = provider.complete(req()).await.unwrap();
    assert_eq!(resp.content, "first\nsecond");
    assert_eq!(resp.total_tokens, Some(15));
}

#[tokio::test]
async fn missing_api_key_is_config_error() {
    let provider = noter_ai::AnthropicProvider::new(Some("http://127.0.0.1:1".into()), None)
        .unwrap();
    let err = provider.complete(req()).await.unwrap_err();
    assert!(matches!(err, AiError::Config(_)), "got {err:?}");
}

#[tokio::test]
async fn auth_failure_maps_to_authentication() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    let provider =
        noter_ai::AnthropicProvider::new(Some(server.uri()), Some("sk-ant-bad".into())).unwrap();
    let err = provider.complete(req()).await.unwrap_err();
    assert!(matches!(err, AiError::Authentication { status: 403 }), "got {err:?}");
}

#[tokio::test]
async fn rate_limit_maps_to_rate_limited() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&server)
        .await;
    let provider =
        noter_ai::AnthropicProvider::new(Some(server.uri()), Some("sk-ant-x".into())).unwrap();
    let err = provider.complete(req()).await.unwrap_err();
    assert!(matches!(err, AiError::RateLimited), "got {err:?}");
}

#[tokio::test]
async fn malformed_response_maps_to_response_format() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string("oops"))
        .mount(&server)
        .await;
    let provider =
        noter_ai::AnthropicProvider::new(Some(server.uri()), Some("sk-ant-x".into())).unwrap();
    let err = provider.complete(req()).await.unwrap_err();
    assert!(matches!(err, AiError::ResponseFormat(_)), "got {err:?}");
}

#[tokio::test]
async fn no_content_blocks_maps_to_response_format() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({"content": []})),
        )
        .mount(&server)
        .await;
    let provider =
        noter_ai::AnthropicProvider::new(Some(server.uri()), Some("sk-ant-x".into())).unwrap();
    let err = provider.complete(req()).await.unwrap_err();
    assert!(matches!(err, AiError::ResponseFormat(_)), "got {err:?}");
}



