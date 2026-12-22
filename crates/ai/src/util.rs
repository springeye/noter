//! Shared provider plumbing: HTTP client construction and response handling.

use crate::error::AiError;
use crate::Result;
use reqwest::{Client, StatusCode};
use serde::de::DeserializeOwned;
use std::time::Duration;

/// Build a reqwest client with sane defaults. Failures surface as
/// [`AiError::Network`].
pub(crate) fn http_client() -> Result<Client> {
    Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| AiError::Network(e.to_string()))
}

/// POST a JSON payload to `base_url + path` and return the raw response text.
/// Maps transport errors to [`AiError::Network`] and HTTP statuses via
/// [`AiError::from_status`].
pub(crate) async fn post_json(
    client: &Client,
    url: &str,
    headers: Vec<(&'static str, String)>,
    body: &serde_json::Value,
) -> Result<String> {
    let mut req = client.post(url);
    for (name, value) in headers {
        req = req.header(name, value);
    }
    let resp = req
        .json(body)
        .send()
        .await
        .map_err(|e| AiError::Network(e.to_string()))?;

    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| AiError::Network(e.to_string()))?;

    if status != StatusCode::OK {
        // Some providers return errors as JSON; keep the body verbatim in the
        // error but strip nothing (callers may display it). Never include the
        // request, so keys cannot leak.
        return Err(AiError::from_status(status.as_u16(), text));
    }
    Ok(text)
}

/// Parse a JSON string into `T`, mapping failures to
/// [`AiError::ResponseFormat`].
pub(crate) fn parse_json<T: DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_str(text)
        .map_err(|e| AiError::ResponseFormat(format!("failed to parse provider response: {e}")))
}

/// Join a base_url (which may or may not end in `/`) with a path starting
/// with `/`.
pub(crate) fn join_url(base: &str, path: &str) -> Result<String> {
    let base = base.trim_end_matches('/');
    if base.is_empty() {
        return Err(AiError::Config("base_url must not be empty".into()));
    }
    Ok(format!("{base}{path}"))
}



