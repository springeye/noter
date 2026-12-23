//! Shared streaming plumbing: turn a successful streaming HTTP response into
//! a `BoxStream` of incremental text fragments.
//!
//! All three providers stream line-oriented payloads (SSE for OpenAI-compat
//! and Anthropic, NdJSON for Ollama), so a single line-pumping task covers
//! all of them; each provider only supplies a per-line handler.

use crate::error::AiError;
use crate::Result;
use futures_core::stream::BoxStream;
use tokio_stream::wrappers::UnboundedReceiverStream;

/// What a per-line handler wants the pump to do with a parsed line.
pub(crate) enum LineAction {
    /// Emit an incremental text fragment to the consumer.
    Emit(String),
    /// Ignore the line (SSE comments, event names, empty lines, non-content
    /// deltas).
    Skip,
    /// End the stream successfully (`data: [DONE]`, `message_stop`, or
    /// Ollama's `done: true`).
    Done,
    /// Abort the stream with an error.
    Fail(AiError),
}

/// POST a JSON payload expecting a streaming (chunked) response. Non-200
/// statuses are mapped exactly like the non-streaming path
/// ([`AiError::from_status`]), so auth/rate-limit handling is identical.
pub(crate) async fn post_json_stream(
    client: &reqwest::Client,
    url: &str,
    headers: Vec<(&'static str, String)>,
    body: &serde_json::Value,
) -> Result<reqwest::Response> {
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
    if status != reqwest::StatusCode::OK {
        let text = resp
            .text()
            .await
            .map_err(|e| AiError::Network(e.to_string()))?;
        return Err(AiError::from_status(status.as_u16(), text));
    }
    Ok(resp)
}

/// Deliver an action's side effect on the channel, returning `false` when the
/// consumer dropped the stream (the pump should stop).
fn dispatch(tx: &tokio::sync::mpsc::UnboundedSender<Result<String>>, action: LineAction) -> bool {
    match action {
        LineAction::Emit(s) => tx.send(Ok(s)).is_ok(),
        LineAction::Skip => true,
        LineAction::Done => false,
        LineAction::Fail(e) => {
            let _ = tx.send(Err(e));
            false
        }
    }
}

/// Pump `resp`'s byte stream, split it into lines (tolerating `\n` and
/// `\r\n`), feed each line to `handle_line`, and surface emitted fragments as
/// a `BoxStream`. The pump runs on a background task; dropping the returned
/// stream stops it. A final line without a trailing newline is still
/// processed at EOF.
pub(crate) fn line_stream<F>(
    resp: reqwest::Response,
    mut handle_line: F,
) -> Result<BoxStream<'static, Result<String>>>
where
    F: FnMut(&str) -> LineAction + Send + 'static,
{
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        let byte_stream = resp.bytes_stream();
        tokio::pin!(byte_stream);
        let mut buf: Vec<u8> = Vec::new();

        loop {
            // Drain every complete line currently buffered.
            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let mut line: Vec<u8> = buf.drain(..=pos).collect();
                line.pop(); // trailing '\n'
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                let line = String::from_utf8_lossy(&line).into_owned();
                if !dispatch(&tx, handle_line(&line)) {
                    return;
                }
            }
            let chunk = match tokio_stream::StreamExt::next(&mut byte_stream).await {
                Some(Ok(c)) => c,
                Some(Err(e)) => {
                    let _ = tx.send(Err(AiError::Network(e.to_string())));
                    return;
                }
                None => break,
            };
            buf.extend_from_slice(&chunk);
        }

        // EOF: process a trailing line that lacked its newline.
        if !buf.is_empty() {
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            let line = String::from_utf8_lossy(&buf).into_owned();
            let _ = dispatch(&tx, handle_line(&line));
        }
    });
    Ok(Box::pin(UnboundedReceiverStream::new(rx)))
}
