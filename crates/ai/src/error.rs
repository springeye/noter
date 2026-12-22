//! Unified error type for all providers.

/// Errors that can occur while talking to an AI provider.
///
/// HTTP status mapping (shared by all providers):
/// - 401/403 -> [`AiError::Authentication`]
/// - 429 -> [`AiError::RateLimited`]
/// - transport failure -> [`AiError::Network`]
/// - malformed payload -> [`AiError::ResponseFormat`]
#[derive(Debug, thiserror::Error)]
pub enum AiError {
    /// API key missing, rejected, or otherwise unauthorized.
    #[error("authentication failed (HTTP {status})")]
    Authentication { status: u16 },

    /// Provider asked us to slow down.
    #[error("rate limited (HTTP 429)")]
    RateLimited,

    /// Connection / timeout / DNS failure, or the request could not be sent.
    #[error("network error: {0}")]
    Network(String),

    /// The provider replied with a payload we could not parse.
    #[error("invalid response format: {0}")]
    ResponseFormat(String),

    /// Any other non-success HTTP status.
    #[error("provider returned HTTP {status}: {body}")]
    Api { status: u16, body: String },

    /// Feature not implemented / not supported by this provider.
    #[error("unsupported: {0}")]
    Unsupported(String),

    /// Bad settings (e.g. missing api key for a provider that requires one).
    #[error("configuration error: {0}")]
    Config(String),
}

impl AiError {
    /// Map an HTTP status + body to the appropriate error variant.
    pub fn from_status(status: u16, body: impl Into<String>) -> Self {
        match status {
            401 | 403 => AiError::Authentication { status },
            429 => AiError::RateLimited,
            _ => AiError::Api { status, body: body.into() },
        }
    }
}
