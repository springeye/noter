//! Local Ollama provider: `/api/chat`.
//!
//! No api key, no auth header. `max_tokens` maps to `options.num_predict`,
//! `temperature` to `options.temperature`, and streaming is disabled by
//! passing `"stream": false`.

use crate::error::AiError;
use crate::stream::{line_stream, post_json_stream, LineAction};
use crate::util::{http_client, join_url, parse_json, post_json};
use crate::{CompletionRequest, CompletionResponse, Provider, Result};
use serde_json::json;

/// Default base URL for a local Ollama daemon.
pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:11434";

pub struct OllamaProvider {
    client: reqwest::Client,
    base_url: String,
}

impl OllamaProvider {
    pub fn new(base_url: Option<String>) -> Result<Self> {
        Ok(Self {
            client: http_client()?,
            base_url: base_url.unwrap_or_else(|| DEFAULT_BASE_URL.to_string()),
        })
    }
}

#[async_trait::async_trait]
impl Provider for OllamaProvider {
    async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse> {
        let url = join_url(&self.base_url, "/api/chat")?;

        let mut options = serde_json::Map::new();
        if let Some(max_tokens) = req.max_tokens {
            options.insert("num_predict".into(), json!(max_tokens));
        }
        if let Some(temperature) = req.temperature {
            options.insert("temperature".into(), json!(temperature));
        }

        let mut body = json!({
            "model": req.model,
            "messages": req.messages,
            "stream": false,
        });
        if !options.is_empty() {
            body["options"] = serde_json::Value::Object(options);
        }

        // Ollama has no auth; an api key, if misconfigured, is simply unused.
        let headers = vec![("Content-Type", "application/json".to_string())];

        let text = post_json(&self.client, &url, headers, &body).await?;
        let v: serde_json::Value = parse_json(&text)?;

        let content = v
            .pointer("/message/content")
            .and_then(|c| c.as_str())
            .map(str::to_string)
            .ok_or_else(|| {
                AiError::ResponseFormat("missing message.content in Ollama response".into())
            })?;
        let model = v
            .get("model")
            .and_then(|m| m.as_str())
            .unwrap_or_default()
            .to_string();
        let total_tokens = v
            .pointer("/eval_count")
            .and_then(|t| t.as_u64())
            .or_else(|| v.pointer("/prompt_eval_count").and_then(|t| t.as_u64()));

        Ok(CompletionResponse { content, model, total_tokens })
    }

    async fn complete_stream(
        &self,
        req: CompletionRequest,
    ) -> Result<futures_core::stream::BoxStream<'static, Result<String>>> {
        let url = join_url(&self.base_url, "/api/chat")?;

        let mut options = serde_json::Map::new();
        if let Some(max_tokens) = req.max_tokens {
            options.insert("num_predict".into(), json!(max_tokens));
        }
        if let Some(temperature) = req.temperature {
            options.insert("temperature".into(), json!(temperature));
        }

        let mut body = json!({
            "model": req.model,
            "messages": req.messages,
            // Ollama defaults to streaming; keep the request explicit.
            "stream": true,
        });
        if !options.is_empty() {
            body["options"] = serde_json::Value::Object(options);
        }

        let headers = vec![("Content-Type", "application/json".into())];

        let resp = post_json_stream(&self.client, &url, headers, &body).await?;
        line_stream(resp, |line| {
            // Ollama streams NdJSON: one JSON object per line, final line
            // has `"done": true`.
            let line = line.trim();
            if line.is_empty() {
                return LineAction::Skip;
            }
            let v: serde_json::Value = match serde_json::from_str(line) {
                Ok(v) => v,
                Err(e) => {
                    return LineAction::Fail(AiError::ResponseFormat(format!(
                        "invalid JSON line in Ollama stream: {e}"
                    )))
                }
            };
            if v.get("done").and_then(|d| d.as_bool()) == Some(true) {
                return LineAction::Done;
            }
            match v.pointer("/message/content").and_then(|c| c.as_str()) {
                Some(t) if !t.is_empty() => LineAction::Emit(t.to_string()),
                _ => LineAction::Skip,
            }
        })
    }

    fn name(&self) -> &'static str {
        "ollama"
    }
}
