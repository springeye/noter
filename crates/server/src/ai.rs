//! Hosted AI proxy: `POST /api/ai/chat`.
//!
//! Lets users of the official instance call AI without configuring their own
//! key (BYOK): the server holds one provider account configured via
//! `NOTER_AI_*` environment variables and forwards authenticated chat
//! requests to the upstream provider. The upstream implementation is reused
//! from the `noter-ai` crate (OpenAI-compatible / Anthropic / Ollama), so
//! this module contains no provider protocol code.
//!
//! Abuse protection:
//! - per-user fixed-window rate limit (`NOTER_AI_RATE_LIMIT`, default 10/min);
//! - `max_tokens` is clamped to `NOTER_AI_MAX_TOKENS` (default 1024);
//! - request body capped at 256 KB (route-level `DefaultBodyLimit`).
//!
//! When `NOTER_AI_PROVIDER` / `NOTER_AI_MODEL` are unset the endpoint answers
//! `501 {error: "hosted ai not configured"}`, mirroring the OAuth pattern.

#![forbid(unsafe_code)]

use axum::{Json, extract::State, http::StatusCode};
use noter_ai::{AiSettings, CompletionRequest, Provider, ProviderKind, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{ApiError, SharedState};

/// Max request body size for `/api/ai/chat` (256 KB).
pub const AI_BODY_LIMIT: usize = 256 * 1024;

/// The hosted provider account, built once from `NOTER_AI_*` env vars.
pub struct HostedAi {
    /// Upstream client (already holds base URL + API key internally).
    pub provider: Box<dyn Provider>,
    /// Model name as known to the provider.
    pub model: String,
}

/// Build the hosted provider from the `NOTER_AI_*` environment variables.
/// Returns `None` when `NOTER_AI_PROVIDER` or `NOTER_AI_MODEL` is unset
/// (the endpoint is then disabled and answers 501).
pub fn hosted_ai_from_env() -> Option<HostedAi> {
    let provider = std::env::var("NOTER_AI_PROVIDER").ok()?;
    let model = std::env::var("NOTER_AI_MODEL").ok()?;
    let kind = parse_provider_kind(&provider)?;
    let api_key = std::env::var("NOTER_AI_API_KEY").ok().map(SecretString::new);
    let settings = AiSettings {
        provider_kind: kind,
        base_url: std::env::var("NOTER_AI_BASE_URL").ok(),
        model,
        api_key,
    };
    Some(HostedAi {
        provider: noter_ai::build_provider(&settings).ok()?,
        model: settings.model,
    })
}

/// Parse the provider name (`openai` / `anthropic` / `ollama`).
fn parse_provider_kind(name: &str) -> Option<ProviderKind> {
    match name.trim().to_ascii_lowercase().as_str() {
        "openai" | "openai-compat" => Some(ProviderKind::OpenAiCompat),
        "anthropic" => Some(ProviderKind::Anthropic),
        "ollama" => Some(ProviderKind::Ollama),
        _ => None,
    }
}

/// Wire request body: `{"messages": [...], "max_tokens"?, "temperature"?, "stream"?}`.
/// `stream: true` is rejected for now (non-streaming only in this iteration).
#[derive(Debug, Deserialize)]
pub struct ChatRequestIn {
    pub messages: Vec<noter_ai::Message>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub stream: Option<bool>,
}

#[derive(Serialize)]
pub struct ChatResponseOut {
    pub content: String,
}

fn not_configured() -> ApiError {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(json!({ "error": "hosted ai not configured" })),
    )
}

fn bad_request(msg: &str) -> ApiError {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": msg })),
    )
}

/// Map a `noter-ai` error to an HTTP response. Upstream HTTP status codes
/// other than 401/403/429 are passed through as-is (e.g. upstream 5xx
/// surfaces as the same 5xx); transport/parse failures become 502.
fn map_ai_error(e: noter_ai::AiError) -> ApiError {
    let msg = e.to_string();
    let status = match &e {
        noter_ai::AiError::Authentication { status } => {
            StatusCode::from_u16(*status).unwrap_or(StatusCode::BAD_GATEWAY)
        }
        noter_ai::AiError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        noter_ai::AiError::Api { status, .. } => {
            StatusCode::from_u16(*status).unwrap_or(StatusCode::BAD_GATEWAY)
        }
        _ => StatusCode::BAD_GATEWAY,
    };
    (status, Json(json!({ "error": format!("upstream ai error: {msg}") })))
}

/// Per-user fixed-window AI rate limit (same pattern as the push limiter).
async fn check_ai_rate(state: &SharedState, user_id: i64) -> Result<(), ApiError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let window_start = now - (now % 60);
    let mut counters = state.ai_counters.lock().await;
    let entry = counters
        .entry(user_id)
        .or_insert((0, window_start));
    if entry.1 != window_start {
        *entry = (0, window_start);
    }
    entry.0 += 1;
    if entry.0 > state.ai_rate_limit {
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "error": format!(
                    "rate limit exceeded: max {} ai requests per minute",
                    state.ai_rate_limit
                )
            })),
        ));
    }
    Ok(())
}

/// `POST /api/ai/chat` (Bearer): forward the chat to the hosted provider.
pub async fn chat(
    State(state): State<SharedState>,
    user: crate::auth::AuthUser,
    Json(req): Json<ChatRequestIn>,
) -> Result<Json<ChatResponseOut>, ApiError> {
    if req.stream == Some(true) {
        return Err(bad_request("streaming is not supported yet; use stream=false"));
    }
    if req.messages.is_empty() {
        return Err(bad_request("messages must not be empty"));
    }
    let hosted = state.hosted_ai.as_ref().ok_or_else(not_configured)?;
    check_ai_rate(&state, user.user_id).await?;

    // Clamp (and default) max_tokens to the server-side cap.
    let max_tokens = req
        .max_tokens
        .unwrap_or(state.ai_max_tokens)
        .min(state.ai_max_tokens);

    let out = hosted
        .provider
        .complete(CompletionRequest {
            model: hosted.model.clone(),
            messages: req.messages,
            max_tokens: Some(max_tokens),
            temperature: req.temperature,
        })
        .await
        .map_err(map_ai_error)?;

    Ok(Json(ChatResponseOut { content: out.content }))
}

/// Helper used only by tests to build a hosted provider with explicit
/// settings (env vars cannot be set per-test in a parallel test binary).
#[doc(hidden)]
pub fn hosted_ai_for_test(settings: &AiSettings) -> Option<HostedAi> {
    Some(HostedAi {
        provider: noter_ai::build_provider(settings).ok()?,
        model: settings.model.clone(),
    })
}
