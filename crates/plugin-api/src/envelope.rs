//! Versioned JSON message protocol between host and plugin.
//!
//! Wire shape (stable, versioned):
//!
//! ```json
//! {
//!   "v": 1,
//!   "correlation_id": "req-7",
//!   "body": {
//!     "type": "request" | "response" | "error",
//!     ...
//!   }
//! }
//! ```
//!
//! - `request`  → `{ "type": "request", "method": "...", "params": {...} }`
//! - `response` → `{ "type": "response", "result": {...} }`
//! - `error`    → `{ "type": "error", "code": "...", "message": "..." }`
//!
//! Every message carries `v` ([`PROTOCOL_VERSION`]); decoding rejects
//! envelopes with an unknown version so both sides fail fast on
//! negotiation mismatch instead of mis-parsing payloads.

use serde::{Deserialize, Serialize};

use crate::error::PluginError;

/// Current wire protocol version.
pub const PROTOCOL_VERSION: u32 = 1;

/// Unique id tying a response to its request.
pub type CorrelationId = String;

/// Outer envelope: version + correlation id + typed body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    /// Protocol version; must equal [`PROTOCOL_VERSION`] to decode.
    pub v: u32,
    /// Correlates responses with requests.
    pub correlation_id: CorrelationId,
    /// Typed message body.
    pub body: EnvelopeBody,
}

impl Envelope {
    /// Build a request envelope with a fresh correlation id.
    pub fn request(correlation_id: impl Into<String>, method: &str, params: serde_json::Value) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            correlation_id: correlation_id.into(),
            body: EnvelopeBody::Request {
                method: method.to_owned(),
                params,
            },
        }
    }

    /// Build a success response for `correlation_id`.
    pub fn response(correlation_id: impl Into<String>, result: serde_json::Value) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            correlation_id: correlation_id.into(),
            body: EnvelopeBody::Response { result },
        }
    }

    /// Build an error response for `correlation_id`.
    pub fn error(correlation_id: impl Into<String>, code: &str, message: &str) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            correlation_id: correlation_id.into(),
            body: EnvelopeBody::Error {
                code: code.to_owned(),
                message: message.to_owned(),
            },
        }
    }

    /// Serialize to the canonical JSON wire format.
    pub fn to_json(&self) -> Result<String, PluginError> {
        serde_json::to_string(self).map_err(|e| PluginError::Envelope(e.to_string()))
    }

    /// Decode from JSON and enforce protocol version compatibility.
    ///
    /// Unknown versions are rejected here — this is the api_version
    /// negotiation point at the message layer (the manifest-level check
    /// lives in [`crate::manifest::is_api_version_compatible`]).
    pub fn from_json(json: &str) -> Result<Self, PluginError> {
        let env: Self = serde_json::from_str(json)
            .map_err(|e| PluginError::Envelope(format!("malformed envelope: {e}")))?;
        if env.v != PROTOCOL_VERSION {
            return Err(PluginError::Envelope(format!(
                "unsupported protocol version {} (host supports {PROTOCOL_VERSION})",
                env.v
            )));
        }
        Ok(env)
    }
}

/// Typed payload inside an envelope. Internally tagged via `"type"` so
/// the discriminator survives JSON round-trips.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EnvelopeBody {
    /// Host → plugin (or plugin → host) call.
    Request {
        /// Method name, e.g. `"notes.read"` or `"ui.registerPanel"`.
        method: String,
        /// JSON-encoded parameters (free-form; schemas are per-method).
        params: serde_json::Value,
    },
    /// Successful reply to a request.
    Response { result: serde_json::Value },
    /// Failed reply to a request.
    Error {
        /// Stable machine-readable code, e.g. `"denied"`, `"not_found"`.
        code: String,
        /// Human-readable detail.
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_response_roundtrip() {
        let req = Envelope::request("req-7", "notes.read", serde_json::json!({"path": "a.md"}));
        let json = req.to_json().unwrap();
        let back = Envelope::from_json(&json).unwrap();
        assert_eq!(back, req);
        assert_eq!(back.correlation_id, "req-7");

        let resp = Envelope::response("req-7", serde_json::json!({"content": "# hi"}));
        let back = Envelope::from_json(&resp.to_json().unwrap()).unwrap();
        assert_eq!(back, resp);
    }

    #[test]
    fn error_response_roundtrip() {
        let err = Envelope::error("req-9", "denied", "note_read not granted");
        let back = Envelope::from_json(&err.to_json().unwrap()).unwrap();
        assert_eq!(back, err);
        match back.body {
            EnvelopeBody::Error { code, message } => {
                assert_eq!(code, "denied");
                assert_eq!(message, "note_read not granted");
            }
            other => panic!("expected error body, got {other:?}"),
        }
    }

    #[test]
    fn wire_shape_is_stable() {
        let req = Envelope::request("c1", "ping", serde_json::json!({}));
        let v: serde_json::Value = serde_json::from_str(&req.to_json().unwrap()).unwrap();
        assert_eq!(v["v"], PROTOCOL_VERSION);
        assert_eq!(v["correlation_id"], "c1");
        assert_eq!(v["body"]["type"], "request");
        assert_eq!(v["body"]["method"], "ping");
    }

    #[test]
    fn unknown_protocol_version_rejected() {
        let mut req = Envelope::request("c1", "ping", serde_json::json!({}));
        req.v = PROTOCOL_VERSION + 1;
        let err = Envelope::from_json(&req.to_json().unwrap()).unwrap_err();
        assert!(matches!(err, PluginError::Envelope(_)));
        assert!(err.to_string().contains("unsupported protocol version"));
    }

    #[test]
    fn malformed_json_rejected() {
        assert!(Envelope::from_json("not json").is_err());
    }

    #[test]
    fn body_tag_survives_roundtrip() {
        let body = EnvelopeBody::Request {
            method: "notes.write".into(),
            params: serde_json::json!({"path": "x.md", "content": "hi"}),
        };
        let s = serde_json::to_string(&body).unwrap();
        assert!(s.contains(r#""type":"request""#));
        assert_eq!(serde_json::from_str::<EnvelopeBody>(&s).unwrap(), body);
    }
}
