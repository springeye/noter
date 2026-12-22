//! Host-side API surface exposed to plugins, plus an in-memory mock.
//!
//! The capability check happens *before* [`HostApi::handle`] is ever
//! invoked (defense in depth: the dispatcher re-checks `NetworkProxy`
//! for `network.fetch` even though a well-behaved host application
//! would already have granted capabilities conservatively).
//!
//! [`HostApi::handle`] takes `&self`: the shared handle lives inside
//! the wasmtime store context, so implementations use interior
//! mutability (`Mutex`/atomics) for state.

use std::collections::BTreeMap;
use std::sync::Mutex;

use noter_plugin_api::capability::Permission;
use noter_plugin_api::envelope::{Envelope, EnvelopeBody};
use noter_plugin_api::error::PluginError;
use noter_plugin_api::extension::{CommandDef, EventSubscription, PanelDef};

/// Implemented by the embedding application to actually service plugin
/// requests (read/write real notes, perform real network fetches, show
/// real UI). The host runtime only forwards validated, capability-checked
/// requests here.
pub trait HostApi: Send + Sync {
    /// Handle one request. `plugin` is the calling plugin's name.
    /// Implementations must not trust `params` (free-form JSON).
    fn handle(
        &self,
        plugin: &str,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, PluginError>;
}

/// Map a host method name to the permission gating it. `None` means the
/// method does not exist (unknown method is an error, not a denial).
/// Mirrors the mapping documented in `noter_plugin_api::testhost`.
pub(crate) fn permission_for_method(method: &str) -> Option<Permission> {
    match method {
        "notes.read" => Some(Permission::NoteRead),
        "notes.write" => Some(Permission::NoteWrite),
        "network.fetch" => Some(Permission::NetworkProxy),
        "ui.registerPanel" => Some(Permission::UiPanels),
        "commands.register" => Some(Permission::Commands),
        "events.subscribe" => Some(Permission::Events),
        _ => None,
    }
}

/// Single funnel used by the host import handler: check the capability
/// implied by the envelope, then forward to [`HostApi`]. Always produces
/// a wire-visible response or error envelope — a denial never aborts
/// the guest call, it is reported through the protocol.
pub(crate) fn dispatch_request(
    api: &dyn HostApi,
    plugin: &str,
    caps: &noter_plugin_api::CapabilitySet,
    envelope: Envelope,
) -> Envelope {
    let correlation_id = envelope.correlation_id.clone();
    let method = match &envelope.body {
        EnvelopeBody::Request { method, .. } => method.clone(),
        _ => {
            return Envelope::error(
                correlation_id,
                "bad_request",
                "host import expects a request envelope",
            )
        }
    };

    let params = match &envelope.body {
        EnvelopeBody::Request { params, .. } => params.clone(),
        _ => serde_json::Value::Null,
    };

    let result = match permission_for_method(&method) {
        None => Err(PluginError::Envelope(format!(
            "unknown host method `{method}`"
        ))),
        Some(permission) => caps
            .require(permission)
            .and_then(|()| api.handle(plugin, &method, &params)),
    };

    match result {
        Ok(result) => Envelope::response(correlation_id, result),
        Err(PluginError::Denied { .. }) => {
            Envelope::error(correlation_id, "denied", "required capability not granted")
        }
        Err(other) => Envelope::error(correlation_id, "internal", &other.to_string()),
    }
}

/// In-memory [`HostApi`] used by tests and as a working default before a
/// real host application wires its own implementation.
#[derive(Debug, Default)]
pub struct MockHostApi {
    state: Mutex<MockState>,
}

#[derive(Debug, Default)]
struct MockState {
    notes: BTreeMap<String, String>,
    registered_panels: Vec<(String, PanelDef)>,
    registered_commands: Vec<(String, CommandDef)>,
    subscriptions: Vec<(String, EventSubscription)>,
    network_calls: Vec<(String, serde_json::Value)>,
}

impl MockHostApi {
    pub fn new() -> Self {
        Self::default()
    }

    /// Seed a note so `notes.read` has something to return.
    pub fn with_note(mut self, path: impl Into<String>, content: impl Into<String>) -> Self {
        self.state.get_mut().unwrap().notes.insert(path.into(), content.into());
        self
    }

    /// Panels registered through `ui.registerPanel`, as `(plugin, def)`.
    pub fn registered_panels(&self) -> Vec<(String, PanelDef)> {
        self.state.lock().unwrap().registered_panels.clone()
    }

    /// Commands registered through `commands.register`.
    pub fn registered_commands(&self) -> Vec<(String, CommandDef)> {
        self.state.lock().unwrap().registered_commands.clone()
    }

    /// Event subscriptions registered through `events.subscribe`.
    pub fn subscriptions(&self) -> Vec<(String, EventSubscription)> {
        self.state.lock().unwrap().subscriptions.clone()
    }

    /// `network.fetch` calls observed by the mock, as `(plugin, params)`.
    pub fn network_calls(&self) -> Vec<(String, serde_json::Value)> {
        self.state.lock().unwrap().network_calls.clone()
    }
}

impl HostApi for MockHostApi {
    fn handle(
        &self,
        plugin: &str,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, PluginError> {
        let mut state = self.state.lock().unwrap();
        match method {
            "notes.read" => {
                let path = params
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| PluginError::Envelope("params.path must be a string".into()))?;
                let content = state.notes.get(path).ok_or_else(|| {
                    PluginError::Envelope(format!("note not found: {path}"))
                })?;
                Ok(serde_json::json!({ "path": path, "content": content }))
            }
            "notes.write" => {
                let path = params
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| PluginError::Envelope("params.path must be a string".into()))?;
                let content = params
                    .get("content")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        PluginError::Envelope("params.content must be a string".into())
                    })?;
                state.notes.insert(path.to_owned(), content.to_owned());
                Ok(serde_json::json!({ "status": "ok" }))
            }
            "network.fetch" => {
                state.network_calls.push((plugin.to_owned(), params.clone()));
                Ok(serde_json::json!({ "status": 200, "body": "mock-response" }))
            }
            "ui.registerPanel" => {
                let panel: PanelDef = serde_json::from_value(params.clone())
                    .map_err(|e| PluginError::Envelope(format!("bad panel def: {e}")))?;
                state.registered_panels.push((plugin.to_owned(), panel));
                Ok(serde_json::json!({ "status": "ok" }))
            }
            "commands.register" => {
                let cmd: CommandDef = serde_json::from_value(params.clone())
                    .map_err(|e| PluginError::Envelope(format!("bad command def: {e}")))?;
                state.registered_commands.push((plugin.to_owned(), cmd));
                Ok(serde_json::json!({ "status": "ok" }))
            }
            "events.subscribe" => {
                let event: EventSubscription = serde_json::from_value(params.clone())
                    .map_err(|e| PluginError::Envelope(format!("bad subscription: {e}")))?;
                state.subscriptions.push((plugin.to_owned(), event));
                Ok(serde_json::json!({ "status": "ok" }))
            }
            other => Err(PluginError::Envelope(format!(
                "unknown host method `{other}`"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use noter_plugin_api::CapabilitySet;

    #[test]
    fn dispatch_denies_on_the_wire_without_capability() {
        let api = MockHostApi::new();
        let caps = CapabilitySet::from_permissions([]);
        let resp = dispatch_request(
            &api,
            "p",
            &caps,
            Envelope::request("c1", "network.fetch", serde_json::json!({})),
        );
        match resp.body {
            EnvelopeBody::Error { code, .. } => assert_eq!(code, "denied"),
            other => panic!("expected error envelope, got {other:?}"),
        }
    }

    #[test]
    fn dispatch_unknown_method_is_internal_error_not_denial() {
        let api = MockHostApi::new();
        let caps = CapabilitySet::from_permissions([Permission::NoteRead]);
        let resp = dispatch_request(
            &api,
            "p",
            &caps,
            Envelope::request("c1", "fs.rawAccess", serde_json::json!({})),
        );
        match resp.body {
            EnvelopeBody::Error { code, .. } => assert_eq!(code, "internal"),
            other => panic!("expected error envelope, got {other:?}"),
        }
    }
}
