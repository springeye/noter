//! Anthropic provider: `/v1/messages`.
//!
//! Differences from the OpenAI protocol: system prompt goes in a top-level
//! `system` field, `max_tokens` is required, auth uses the `x-api-key` header
//! plus an `anthropic-version` header, and the reply content is a block array.

use crate::error::AiError;
use crate::util::{http_client, join_url, parse_json, post_json};
use crate::{CompletionRequest, CompletionResponse, Message, Provider, Role, Result};
use serde_json::json;

/// Default base URL if none is configured.
pub const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
/// Anthropic API version sent in the `anthropic-version` header.
pub const ANTHROPIC_VERSION: &str = "2023-06-01";

pub struct AnthropicProvider {
    client: reqwest::Client,
    base_url: String,
    /// Sent as `x-api-key`; never logged or serialized.
    api_key: Option<String>,
}

impl AnthropicProvider {
    pub fn new(base_url: Option<String>, api_key: Option<String>) -> Result<Self> {
        Ok(Self {
            client: http_client()?,
            base_url: base_url.unwrap_or_else(|| DEFAULT_BASE_URL.to_string()),
            api_key,
        })
    }

    /// Anthropic requires an api key for cloud usage.
    fn require_key(&self) -> Result<&str> {
        self.api_key
            .as_deref()
            .ok_or_else(|| AiError::Config("anthropic provider requires an api key".into()))
    }
}

#[async_trait::async_trait]
impl Provider for AnthropicProvider {
    async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse> {
        let url = join_url(&self.base_url, "/v1/messages")?;
        let _key = self.require_key()?;

        // Anthropic takes system messages in a top-level `system` field and
        // rejects `system` inside `messages`.
        let mut system_parts: Vec<&str> = Vec::new();
        let mut messages: Vec<&Message> = Vec::new();
        for m in &req.messages {
            match m.role {
                Role::System => system_parts.push(m.content.as_str()),
                _ => messages.push(m),
            }
        }

        let mut body = json!({
            "model": req.model,
            "messages": messages,
            // Anthropic's max_tokens is mandatory.
            "max_tokens": req.max_tokens.unwrap_or(1024),
        });
        if !system_parts.is_empty() {
            body["system"] = json!(system_parts.join("\n"));
        }
        if let Some(temperature) = req.temperature {
            body["temperature"] = json!(temperature);
        }

        let headers = vec![
            ("Content-Type", "application/json".to_string()),
            ("x-api-key", _key.to_string()),
            ("anthropic-version", ANTHROPIC_VERSION.to_string()),
        ];

        let text = post_json(&self.client, &url, headers, &body).await?;
        let v: serde_json::Value = parse_json(&text)?;

        // Concatenate all text blocks of the reply.
        let mut content = String::new();
        if let Some(blocks) = v.get("content").and_then(|c| c.as_array()) {
            for block in blocks {
                if block.get("type").and_then(|t| t.as_str()) == Some("text") {
                    if let Some(t) = block.get("text").and_then(|t| t.as_str()) {
                        if !content.is_empty() {
                            content.push('\n');
                        }
                        content.push_str(t);
                    }
                }
            }
        } else {
            return Err(AiError::ResponseFormat(
                "missing content array in Anthropic response".into(),
            ));
        }
        if content.is_empty() {
            return Err(AiError::ResponseFormat(
                "no text blocks in Anthropic response".into(),
            ));
        }

        let model = v
            .get("model")
            .and_then(|m| m.as_str())
            .unwrap_or_default()
            .to_string();
        let total_tokens = v
            .pointer("/usage/input_tokens")
            .and_then(|t| t.as_u64())
            .zip(v.pointer("/usage/output_tokens").and_then(|t| t.as_u64()))
            .map(|(i, o)| i + o);

        Ok(CompletionResponse { content, model, total_tokens })
    }

    fn name(&self) -> &'static str {
        "anthropic"
    }
}


