//! Tests for the Ollama provider against a wiremock server.

use noter_ai::{AiError, CompletionRequest, Message, Provider, Role};
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn req() -> CompletionRequest {
    let mut r = CompletionRequest::new("qwen2.5", vec![Message::new(Role::User, "hi")]);
    r.max_tokens = Some(64);
    r.temperature = Some(0.5);
    r
}

#[tokio::test]
async fn request_shape_and_response_parse() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .and(body_partial_json(serde_json::json!({
            "model": "qwen2.5",
            "stream": false,
            "options": {"num_predict": 64, "temperature": 0.5},
            "messages": [{"role": "user", "content": "hi"}]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "model": "qwen2.5",
            "message": {"role": "assistant", "content": "local hello"},
            "eval_count": 7,
            "prompt_eval_count": 3
        })))
        .mount(&server)
        .await;

    let provider = noter_ai::OllamaProvider::new(Some(server.uri())).unwrap();
    let resp = provider.complete(req()).await.unwrap();
    assert_eq!(resp.content, "local hello");
    assert_eq!(resp.model, "qwen2.5");
    assert_eq!(resp.total_tokens, Some(7));
}

#[tokio::test]
async fn no_auth_header_needed() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "model": "qwen2.5",
            "message": {"role": "assistant", "content": "ok"}
        })))
        .mount(&server)
        .await;
    let provider = noter_ai::OllamaProvider::new(Some(server.uri())).unwrap();
    let resp = provider
        .complete(CompletionRequest::new("qwen2.5", vec![Message::new(Role::User, "hi")]))
        .await
        .unwrap();
    assert_eq!(resp.content, "ok");
}

#[tokio::test]
async fn missing_message_content_maps_to_response_format() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({"done": true})),
        )
        .mount(&server)
        .await;
    let provider = noter_ai::OllamaProvider::new(Some(server.uri())).unwrap();
    let err = provider.complete(req()).await.unwrap_err();
    assert!(matches!(err, AiError::ResponseFormat(_)), "got {err:?}");
}

#[tokio::test]
async fn server_error_maps_to_api_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(404).set_body_string("model not found"))
        .mount(&server)
        .await;
    let provider = noter_ai::OllamaProvider::new(Some(server.uri())).unwrap();
    let err = provider.complete(req()).await.unwrap_err();
    assert!(matches!(err, AiError::Api { status: 404, .. }), "got {err:?}");
}

#[tokio::test]
async fn refused_connection_maps_to_network() {
    let provider = noter_ai::OllamaProvider::new(Some("http://127.0.0.1:1".into())).unwrap();
    let err = provider.complete(req()).await.unwrap_err();
    assert!(matches!(err, AiError::Network(_)), "got {err:?}");
}

#[tokio::test]
async fn streaming_roundtrip_emits_deltas() {
    let server = MockServer::start().await;
    let body = concat!(
        "{\"model\":\"qwen2.5\",\"message\":{\"content\":\"Hel\"},\"done\":false}\n",
        "{\"model\":\"qwen2.5\",\"message\":{\"content\":\"lo\"},\"done\":false}\n",
        "{\"model\":\"qwen2.5\",\"message\":{\"content\":\"\"},\"done\":true}\n",
    );
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .and(body_partial_json(serde_json::json!({"stream": true})))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(&server)
        .await;
    let provider = noter_ai::OllamaProvider::new(Some(server.uri())).unwrap();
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
        "{\"message\":{\"content\":\"ok\"},\"done\":false}\n",
        "{bad json line}\n",
    );
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(&server)
        .await;
    let provider = noter_ai::OllamaProvider::new(Some(server.uri())).unwrap();
    let mut stream = provider.complete_stream(req()).await.unwrap();
    let first = tokio_stream::StreamExt::next(&mut stream).await.unwrap().unwrap();
    assert_eq!(first, "ok");
    let err = tokio_stream::StreamExt::next(&mut stream).await.unwrap().unwrap_err();
    assert!(matches!(err, AiError::ResponseFormat(_)), "got {err:?}");
}

