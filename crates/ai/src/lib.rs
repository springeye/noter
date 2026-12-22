//! noter-ai: BYOK multi-provider AI client abstraction.
//!
//! Providers: OpenAI-compatible endpoints (OpenAI / DeepSeek / any
//! `/chat/completions` server), Anthropic (`/v1/messages`), and local Ollama
//! (`/api/chat`). API keys are supplied at runtime and are never logged or
//! serialized; the crate contains no persistence.

pub mod anthropic;
pub mod error;
mod util;

pub mod ollama;
pub mod openai;
pub mod settings;

pub use anthropic::AnthropicProvider;
pub use error::AiError;
pub use ollama::OllamaProvider;
pub use openai::OpenAiCompatProvider;
pub use settings::{AiSettings, ProviderKind, SecretString};

use serde::{Deserialize, Serialize};

/// Result alias for this crate.
pub type Result<T> = std::result::Result<T, AiError>;

/// Chat message role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

/// A single chat message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

impl Message {
    pub fn new(role: Role, content: impl Into<String>) -> Self {
        Self { role, content: content.into() }
    }
}

/// A completion request in the crate's neutral shape.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompletionRequest {
    pub model: String,
    pub messages: Vec<Message>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
}

impl CompletionRequest {
    pub fn new(model: impl Into<String>, messages: Vec<Message>) -> Self {
        Self { model: model.into(), messages, max_tokens: None, temperature: None }
    }
}

/// A completion response in the crate's neutral shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompletionResponse {
    pub content: String,
    /// Model as reported by the provider (may be empty if absent).
    #[serde(default)]
    pub model: String,
    /// Total tokens reported by the provider, when available.
    #[serde(default)]
    pub total_tokens: Option<u64>,
}

/// Streaming is planned but not implemented yet; the default method is a
/// placeholder so the trait surface is stable for callers.
#[async_trait::async_trait]
pub trait Provider: Send + Sync {
    /// Perform a non-streaming completion.
    async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse>;

    /// Optional streaming completion. Not implemented yet.
    async fn complete_stream(
        &self,
        _req: CompletionRequest,
    ) -> Result<futures_core::stream::BoxStream<'static, Result<String>>> {
        Err(AiError::Unsupported(
            "streaming is not implemented yet".to_string(),
        ))
    }

    /// Human-readable provider name, for logs and settings UI.
    fn name(&self) -> &'static str;
}

/// Build a provider from settings. `api_key` must be passed at runtime.
pub fn build_provider(settings: &AiSettings) -> Result<Box<dyn Provider>> {
    let key = settings.api_key.as_ref().map(|s| s.expose());
    Ok(match settings.provider_kind {
        ProviderKind::OpenAiCompat => Box::new(OpenAiCompatProvider::new(
            settings.base_url.clone(),
            key.map(str::to_string),
        )?),
        ProviderKind::Anthropic => Box::new(AnthropicProvider::new(
            settings.base_url.clone(),
            key.map(str::to_string),
        )?),
        ProviderKind::Ollama => {
            Box::new(OllamaProvider::new(settings.base_url.clone())?)
        }
    })
}

