//! OpenAI-compatible provider: `/chat/completions`.
//!
//! Covers OpenAI, DeepSeek, and any other server implementing the same
//! protocol. The base URL is configurable (e.g. `https://api.openai.com/v1`,
//! `https://api.deepseek.com/v1`, or a local proxy).

use crate::error::AiError;
use crate::util::{http_client, join_url, parse_json, post_json};
use crate::{CompletionRequest, CompletionResponse, Provider, Result};
use serde_json::json;

/// Default base URL if none is configured.
pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";

pub struct OpenAiCompatProvider {
    client: reqwest::Client,
    base_url: String,
    /// Bearer token; never logged or serialized.
    api_key: Option<String>,
}

impl OpenAiCompatProvider {
    pub fn new(base_url: Option<String>, api_key: Option<String>) -> Result<Self> {
        Ok(Self {
            client: http_client()?,
            base_url: base_url.unwrap_or_else(|| DEFAULT_BASE_URL.to_string()),
            api_key,
        })
    }
}

#[async_trait::async_trait]
impl Provider for OpenAiCompatProvider {
    async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse> {
        let url = join_url(&self.base_url, "/chat/completions")?;

        let mut body = json!({
            "model": req.model,
            "messages": req.messages,
        });
        if let Some(max_tokens) = req.max_tokens {
            body["max_tokens"] = json!(max_tokens);
        }
        if let Some(temperature) = req.temperature {
            body["temperature"] = json!(temperature);
        }

        let mut headers = Vec::new();
        headers.push(("Content-Type", "application/json".to_string()));
        if let Some(key) = &self.api_key {
            headers.push(("Authorization", format!("Bearer {key}")));
        }

        let text = post_json(&self.client, &url, headers, &body).await?;
        let v: serde_json::Value =
            parse_json(&text).map_err(|e| match e {
                AiError::ResponseFormat(m) => AiError::ResponseFormat(m),
                other => other,
            })?;

        let content = v
            .pointer("/choices/0/message/content")
            .and_then(|c| c.as_str())
            .map(str::to_string)
            .ok_or_else(|| {
                AiError::ResponseFormat(
                    "missing choices[0].message.content in OpenAI response".into(),
                )
            })?;
        let model = v
            .get("model")
            .and_then(|m| m.as_str())
            .unwrap_or_default()
            .to_string();
        let total_tokens = v
            .pointer("/usage/total_tokens")
            .and_then(|t| t.as_u64());

        Ok(CompletionResponse { content, model, total_tokens })
    }

    fn name(&self) -> &'static str {
        "openai-compat"
    }
}
