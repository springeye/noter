//! In-memory mock plugin executor for host-side integration tests.
//!
//! `TestPluginHost` registers plugins (manifest + granted capabilities +
//! declared extension points) without any WASM instantiation. The real
//! host (wasmtime, next iteration) should reproduce exactly this
//! capability-check wiring at every entry point.

use std::collections::HashMap;

use crate::capability::{CapabilitySet, Permission};
use crate::envelope::{Envelope, EnvelopeBody};
use crate::error::PluginError;
use crate::extension::{CommandDef, EventSubscription, PanelDef};
use crate::manifest::PluginManifest;

/// Static registration of one plugin inside the test host.
#[derive(Debug, Clone)]
pub struct RegisteredPlugin {
    pub manifest: PluginManifest,
    pub capabilities: CapabilitySet,
    pub commands: Vec<CommandDef>,
    pub panels: Vec<PanelDef>,
    pub event_subscriptions: Vec<EventSubscription>,
}

/// Host-side mock executor. Owns one registration slot per plugin name.
#[derive(Debug, Default)]
pub struct TestPluginHost {
    plugins: HashMap<String, RegisteredPlugin>,
}

impl TestPluginHost {
    /// Create an empty host.
    pub fn new() -> Self {
        Self::default()
    }

    /// Validate the manifest, derive capabilities from it, and register
    /// the plugin's extension points. Registration of panels/commands/
    /// events is itself capability-checked, mirroring the real host.
    pub fn register(
        &mut self,
        manifest: PluginManifest,
        commands: Vec<CommandDef>,
        panels: Vec<PanelDef>,
        event_subscriptions: Vec<EventSubscription>,
    ) -> Result<(), PluginError> {
        manifest.validate()?;
        let capabilities = CapabilitySet::from_manifest(&manifest);
        if !panels.is_empty() {
            capabilities.require(Permission::UiPanels)?;
        }
        if !commands.is_empty() {
            capabilities.require(Permission::Commands)?;
        }
        if !event_subscriptions.is_empty() {
            capabilities.require(Permission::Events)?;
        }
        let name = manifest.name.clone();
        self.plugins.insert(
            name,
            RegisteredPlugin {
                manifest,
                capabilities,
                commands,
                panels,
                event_subscriptions,
            },
        );
        Ok(())
    }

    /// Look up a registered plugin by name.
    pub fn plugin(&self, name: &str) -> Option<&RegisteredPlugin> {
        self.plugins.get(name)
    }

    /// The single funnel for a plugin → host entry call. Checks the
    /// capability implied by `method` first; unauthorized calls never
    /// reach method dispatch.
    ///
    /// Method → permission mapping:
    /// - `notes.read`            → [`Permission::NoteRead`]
    /// - `notes.write`           → [`Permission::NoteWrite`]
    /// - `network.fetch`         → [`Permission::NetworkProxy`]
    /// - `ui.registerPanel`      → [`Permission::UiPanels`]
    /// - `commands.register`     → [`Permission::Commands`]
    /// - `events.subscribe`      → [`Permission::Events`]
    pub fn dispatch(
        &self,
        plugin_name: &str,
        envelope: Envelope,
    ) -> Result<Envelope, PluginError> {
        let method = match &envelope.body {
            EnvelopeBody::Request { method, .. } => method.clone(),
            _ => {
                return Err(PluginError::Envelope(
                    "dispatch expects a request envelope".into(),
                ))
            }
        };
        let permission = permission_for_method(&method).ok_or_else(|| {
            PluginError::Envelope(format!("unknown host method `{method}`"))
        })?;

        let plugin = self
            .plugins
            .get(plugin_name)
            .ok_or_else(|| PluginError::Envelope(format!("plugin `{plugin_name}` not registered")))?;
        plugin.capabilities.require(permission)?;

        Ok(Envelope::response(
            envelope.correlation_id,
            serde_json::json!({ "method": method, "status": "ok" }),
        ))
    }
}

/// Map a host method name to the permission gating it. `None` means the
/// method does not exist at all (unknown method ≠ denied).
fn permission_for_method(method: &str) -> Option<Permission> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::envelope::PROTOCOL_VERSION;
    use crate::manifest::API_VERSION;

    fn manifest(name: &str, permissions: &[Permission]) -> PluginManifest {
        PluginManifest {
            name: name.into(),
            version: "0.1.0".into(),
            api_version: API_VERSION,
            permissions: permissions.to_vec(),
            entry: format!("{name}.wasm"),
        }
    }

    fn request(id: &str, method: &str) -> Envelope {
        Envelope::request(id, method, serde_json::json!({}))
    }

    #[test]
    fn registration_requires_capabilities_for_declared_points() {
        let mut host = TestPluginHost::new();
        // Declares panels but lacks UiPanels → registration denied.
        let err = host
            .register(
                manifest("p1", &[Permission::Commands]),
                vec![],
                vec![PanelDef {
                    id: "p1.panel".into(),
                    title: "P".into(),
                    slot: crate::extension::PanelSlot::Sidebar,
                }],
                vec![],
            )
            .unwrap_err();
        assert!(matches!(err, PluginError::Denied { .. }));
        assert!(host.plugin("p1").is_none(), "denied plugin must not register");
    }

    #[test]
    fn registration_rejects_invalid_manifest() {
        let mut host = TestPluginHost::new();
        let mut m = manifest("p1", &[]);
        m.entry = "evil.js".into();
        assert!(matches!(
            host.register(m, vec![], vec![], vec![]).unwrap_err(),
            PluginError::ManifestInvalid(_)
        ));
    }

    #[test]
    fn dispatch_denies_ungranted_capability() {
        let mut host = TestPluginHost::new();
        host.register(manifest("reader", &[Permission::NoteRead]), vec![], vec![], vec![])
            .unwrap();

        // Allowed:
        let resp = host.dispatch("reader", request("c1", "notes.read")).unwrap();
        assert_eq!(resp.correlation_id, "c1");

        // Denied (NoteWrite not granted):
        let err = host.dispatch("reader", request("c2", "notes.write")).unwrap_err();
        match err {
            PluginError::Denied { permission, .. } => {
                assert_eq!(permission, Permission::NoteWrite)
            }
            other => panic!("expected Denied, got {other:?}"),
        }
    }

    #[test]
    fn network_access_is_gated_by_network_proxy() {
        let mut host = TestPluginHost::new();
        host.register(manifest("netless", &[]), vec![], vec![], vec![]).unwrap();
        let err = host
            .dispatch("netless", request("c1", "network.fetch"))
            .unwrap_err();
        assert!(matches!(err, PluginError::Denied { permission, .. } if permission == Permission::NetworkProxy));

        host.register(manifest("netty", &[Permission::NetworkProxy]), vec![], vec![], vec![])
            .unwrap();
        assert!(host.dispatch("netty", request("c2", "network.fetch")).is_ok());
    }

    #[test]
    fn unknown_method_and_unregistered_plugin_fail_without_denial() {
        let mut host = TestPluginHost::new();
        host.register(manifest("p1", &[Permission::NoteRead]), vec![], vec![], vec![])
            .unwrap();
        let err = host.dispatch("p1", request("c1", "fs.rawAccess")).unwrap_err();
        assert!(matches!(err, PluginError::Envelope(_)));
        let err = host.dispatch("ghost", request("c2", "notes.read")).unwrap_err();
        assert!(matches!(err, PluginError::Envelope(_)));
    }

    #[test]
    fn dispatch_rejects_non_request_envelopes() {
        let mut host = TestPluginHost::new();
        host.register(manifest("p1", &[]), vec![], vec![], vec![]).unwrap();
        let resp = Envelope {
            v: PROTOCOL_VERSION,
            correlation_id: "c".into(),
            body: EnvelopeBody::Response { result: serde_json::json!({}) },
        };
        assert!(host.dispatch("p1", resp).is_err());
    }

    #[test]
    fn full_envelope_roundtrip_through_host() {
        let mut host = TestPluginHost::new();
        host.register(manifest("full", &[Permission::Events]), vec![], vec![], vec![
            EventSubscription::SyncCompleted,
        ])
        .unwrap();
        let req = Envelope::request(
            "corr-42",
            "events.subscribe",
            serde_json::json!({"event": "sync_completed"}),
        );
        let resp = host.dispatch("full", req).unwrap();
        // Wire round-trip on the response as well:
        let back = Envelope::from_json(&resp.to_json().unwrap()).unwrap();
        assert_eq!(back.correlation_id, "corr-42");
        match back.body {
            EnvelopeBody::Response { result } => {
                assert_eq!(result["status"], "ok");
            }
            other => panic!("expected response body, got {other:?}"),
        }
    }
}
