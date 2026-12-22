//! Minimal text/event-stream parser for `GET /api/sync/sse`.
//!
//! The server (axum SSE) emits one `event: changed` / `data: 1` block per
//! push plus periodic keep-alive comments (`: ...`). We parse per the SSE
//! spec's line rules just enough to surface those events: field lines split
//! on the first colon, optional single leading space stripped, `\r\n` and
//! `\n` both accepted, comments (`:` first char) ignored, blank line
//! dispatches the pending event.

use bytes::Bytes;
use futures_util::Stream;
use futures_util::StreamExt as _;

/// Events the sync server emits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncEvent {
    /// A push landed for this user; clients should run a pull diff.
    Changed,
}

/// Incremental line-based SSE parser fed with decoded body chunks.
#[derive(Debug, Default)]
struct SseParser {
    buffer: String,
    event: Option<String>,
    data: String,
}

impl SseParser {
    fn new() -> Self {
        Self::default()
    }

    fn feed(&mut self, bytes: &[u8]) {
        self.buffer.push_str(&String::from_utf8_lossy(bytes));
    }

    /// Pop all complete events currently in the buffer (one per blank line).
    fn next_event(&mut self) -> Option<SyncEvent> {
        while let Some(idx) = self.buffer.find(['\n']) {
            let line = self.buffer[..idx].trim_end_matches('\r').to_string();
            self.buffer.drain(..idx + 1);
            if line.is_empty() {
                if let Some(event) = self.take_event() {
                    return Some(event);
                }
                continue;
            }
            if line.starts_with(':') {
                continue; // comment / keep-alive
            }
            let (field, value) = match line.split_once(':') {
                Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
                None => (line.as_str(), ""),
            };
            match field {
                "event" => self.event = Some(value.to_string()),
                "data" => {
                    if !self.data.is_empty() {
                        self.data.push('\n');
                    }
                    self.data.push_str(value);
                }
                _ => {} // id / retry / unknown: not needed
            }
        }
        None
    }

    /// Emit a trailing event if the stream ended right after complete fields
    /// without a final blank line.
    fn finish(&mut self) -> Option<SyncEvent> {
        if self.buffer.trim().is_empty() {
            return None;
        }
        // Close the trailing event with a blank line so it dispatches.
        self.buffer.push_str("\n\n");
        self.next_event()
    }

    fn take_event(&mut self) -> Option<SyncEvent> {
        let name = self.event.take();
        let has_data = !self.data.is_empty();
        self.data.clear();
        match (name.as_deref(), has_data) {
            (Some("changed"), true) => Some(SyncEvent::Changed),
            _ => None,
        }
    }
}

/// Live SSE connection; iterate with [`SseStream::events`].
#[derive(Debug)]
pub struct SseStream {
    response: reqwest::Response,
}

impl SseStream {
    pub(crate) fn new(response: reqwest::Response) -> Self {
        Self { response }
    }

    /// Stream of sync events. Ends when the server closes the connection
    /// (the server does not replay missed events; do a full pull on connect).
    pub fn events(self) -> impl Stream<Item = Result<SyncEvent, crate::Error>> {
        type ChunkStream =
            std::pin::Pin<Box<dyn Stream<Item = reqwest::Result<Bytes>> + Send>>;
        let state = (Some(self.response), None::<ChunkStream>, SseParser::new());
        futures_util::stream::unfold(state, |(mut response, mut chunks, mut parser)| async move {
            loop {
                if let Some(event) = parser.next_event() {
                    return Some((Ok(event), (response, chunks, parser)));
                }
                if chunks.is_none() {
                    let resp = response.take().expect("response consumed twice");
                    chunks = Some(Box::pin(resp.bytes_stream()));
                }
                match chunks.as_mut().expect("body stream").next().await {
                    Some(Ok(bytes)) => parser.feed(&bytes),
                    Some(Err(err)) => return Some((Err(crate::Error::Transport(err)), (response, chunks, parser))),
                    None => {
                        return parser
                            .finish()
                            .map(|event| (Ok(event), (response, chunks, parser)));
                    }
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_all(chunks: &[&str]) -> Vec<SyncEvent> {
        let mut parser = SseParser::new();
        let mut events = Vec::new();
        for chunk in chunks {
            parser.feed(chunk.as_bytes());
            while let Some(event) = parser.next_event() {
                events.push(event);
            }
        }
        if let Some(event) = parser.finish() {
            events.push(event);
        }
        events
    }

    #[test]
    fn parses_changed_event() {
        assert_eq!(parse_all(&["event: changed\ndata: 1\n\n"]), vec![SyncEvent::Changed]);
    }

    #[test]
    fn ignores_keepalive_comments_and_unknown_events() {
        let events = parse_all(&[": ping\n\nevent: other\ndata: x\n\nevent: changed\ndata: 1\n\n"]);
        assert_eq!(events, vec![SyncEvent::Changed]);
    }

    #[test]
    fn handles_crlf_and_chunk_boundaries() {
        let events = parse_all(&["event: chan", "ged\r\nda", "ta: 1\r\n", "\r\n"]);
        assert_eq!(events, vec![SyncEvent::Changed]);
    }

    #[test]
    fn finish_emits_trailing_event_without_final_blank_line() {
        assert_eq!(parse_all(&["event: changed\ndata: 1"]), vec![SyncEvent::Changed]);
        assert!(parse_all(&["event: changed\n"]).is_empty()); // no data dispatch
    }

    #[test]
    fn empty_stream_yields_nothing() {
        assert!(parse_all(&[""]).is_empty());
        assert!(parse_all(&[": only comments\n\n"]).is_empty());
    }
}
