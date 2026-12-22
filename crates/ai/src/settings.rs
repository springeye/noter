//! User-facing settings structure for AI providers (BYOK).

use serde::{Deserialize, Serialize};

/// Which protocol family to speak.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderKind {
    /// OpenAI-compatible `/chat/completions` (OpenAI, DeepSeek, ...).
    OpenAiCompat,
    /// Anthropic `/v1/messages`.
    Anthropic,
    /// Local Ollama `/api/chat`.
    Ollama,
}

/// API key wrapper whose `Debug`/`Display` output is fully redacted, so a
/// stray `dbg!` or log line can never leak it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Deliberately explicit: the only way to read the key back.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SecretString(***)")
    }
}

impl std::fmt::Display for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "***")
    }
}

/// AI provider settings. `api_key` is supplied at runtime and never persisted
/// or logged by this crate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiSettings {
    pub provider_kind: ProviderKind,
    /// Endpoint override; `None` uses the provider default.
    #[serde(default)]
    pub base_url: Option<String>,
    /// Model name as known to the provider (e.g. `gpt-4o-mini`, `qwen2.5`).
    pub model: String,
    /// API key, injected at runtime. `None` for Ollama.
    #[serde(skip)]
    pub api_key: Option<SecretString>,
}

impl AiSettings {
    pub fn new(provider_kind: ProviderKind, model: impl Into<String>) -> Self {
        Self {
            provider_kind,
            base_url: None,
            model: model.into(),
            api_key: None,
        }
    }

    /// Serialize without ever including the api key (it is `skip`-ed, but this
    /// makes the guarantee explicit for tests and reviewers).
    pub fn to_json_safe(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}
