//! Desktop plugin scaffolding (M2): manifest discovery + extension point
//! registration through `noter_plugin_api::TestPluginHost`.
//!
//! This module is the UI-side half of the plugin system until the real
//! wasmtime host lands in `noter-plugin-host`:
//!
//! - At startup it scans `<NOTER_HOME>/plugins/*/plugin.json`, validates each
//!   manifest and registers it (with extension points) in a `TestPluginHost`
//!   in-memory mock. No wasm is instantiated; the mock only holds metadata
//!   and answers dispatch calls with capability checks.
//! - The built-in demo plugin (`demo-plugin`) is seeded into the plugins
//!   directory on first run so the registry has something to discover. Its
//!   extension points (commands / panel / events) are declared statically
//!   here because a manifest alone cannot express them; the real host will
//!   discover them at plugin instantiation instead.
//! - Disabled plugins keep their registration but every use site (menu,
//!   panels, event dispatch) filters them out, which is the observable
//!   equivalent of not registering their extension points.
//!
//! Swapping in the wasmtime host later only means replacing the `host` field
//! and the `dispatch` funnel; discovery, the UI wiring and the event hooks
//! stay as-is.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use noter_plugin_api::{
    CommandDef, Envelope, EnvelopeBody, EventSubscription, PanelDef, PanelSlot, Permission,
    PluginManifest, TestPluginHost, API_VERSION,
};

/// Plugin id of the bundled demo plugin.
pub const DEMO_PLUGIN_ID: &str = "demo-plugin";

/// How long a toast stays visible.
pub const TOAST_TTL: Duration = Duration::from_secs(3);

/// Maximum number of envelope round-trip lines kept in the plugin panel.
const EVENT_LOG_CAP: usize = 12;

/// One discovered plugin: its validated manifest plus the in-memory
/// enabled switch (persisting the switch is deferred to a later milestone).
pub struct PluginEntry {
    pub manifest: PluginManifest,
    pub enabled: bool,
}

impl PluginEntry {
    /// Permission badges shown in the settings list and the panel header.
    pub fn permission_labels(&self) -> Vec<String> {
        if self.manifest.permissions.is_empty() {
            vec!["none".into()]
        } else {
            // Display strings mirror the serde wire names (Permission's
            // Display impl); sorted for a stable order.
            let mut names: Vec<String> = self
                .manifest
                .permissions
                .iter()
                .map(|p| format!("{p}"))
                .collect();
            names.sort();
            names
        }
    }
}

/// UI-facing plugin registry shared between the UI thread and the sync /
/// event hooks.
pub struct Plugins {
    /// In-memory mock executor (metadata + capability-checked dispatch).
    host: TestPluginHost,
    /// Discovery order preserved for stable rendering.
    pub entries: Vec<PluginEntry>,
    /// One line per manifest that failed validation / parsing.
    pub load_errors: Vec<String>,
    /// Envelope round-trip log shown in the plugin panel.
    pub event_log: Vec<String>,
    /// Correlation id counter for dispatches.
    corr: u64,
}

impl Default for Plugins {
    fn default() -> Self {
        Self::empty()
    }
}

impl Plugins {
    /// Empty registry (demo fallback state: no disk home to scan).
    pub fn empty() -> Self {
        Plugins {
            host: TestPluginHost::new(),
            entries: Vec::new(),
            load_errors: Vec::new(),
            event_log: Vec::new(),
            corr: 0,
        }
    }

    /// Scan `<root>/plugins/*/plugin.json`, seed the demo plugin when it is
    /// missing, validate every manifest and register it with the mock host.
    pub fn load(root: &Path) -> Plugins {
        let plugins_dir = plugin_dir(root);
        seed_demo_plugin(&plugins_dir);

        let mut out = Plugins::empty();
        let Ok(dir_iter) = std::fs::read_dir(&plugins_dir) else {
            // No plugins directory (or unreadable): empty state, not an error.
            return out;
        };
        let mut dirs: Vec<PathBuf> = dir_iter
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        for dir in dirs {
            let manifest_path = dir.join("plugin.json");
            let Ok(raw) = std::fs::read_to_string(&manifest_path) else {
                out.load_errors
                    .push(format!("{}: plugin.json unreadable", dir.display()));
                continue;
            };
            let manifest: PluginManifest = match serde_json::from_str(&raw) {
                Ok(m) => m,
                Err(e) => {
                    out.load_errors
                        .push(format!("{}: invalid plugin.json: {e}", dir.display()));
                    continue;
                }
            };
            let (commands, panels, events) = extension_points_for(&manifest.name);
            if let Err(e) = out.host.register(manifest.clone(), commands, panels, events) {
                out.load_errors.push(format!("{}: {e}", dir.display()));
                continue;
            }
            out.entries.push(PluginEntry { manifest, enabled: true });
        }
        out
    }

    /// Commands of all enabled plugins (plugin name + definition).
    pub fn enabled_commands(&self) -> Vec<(String, CommandDef)> {
        let mut out = Vec::new();
        for e in &self.entries {
            if !e.enabled {
                continue;
            }
            if let Some(reg) = self.host.plugin(&e.manifest.name) {
                for c in &reg.commands {
                    out.push((e.manifest.name.clone(), c.clone()));
                }
            }
        }
        out
    }

    /// Panels of all enabled plugins docked in `slot`.
    pub fn enabled_panels(&self, slot: PanelSlot) -> Vec<(String, PanelDef)> {
        let mut out = Vec::new();
        for e in &self.entries {
            if !e.enabled {
                continue;
            }
            if let Some(reg) = self.host.plugin(&e.manifest.name) {
                for p in reg.panels.iter().filter(|p| p.slot == slot) {
                    out.push((e.manifest.name.clone(), p.clone()));
                }
            }
        }
        out
    }

    /// In-memory enable/disable toggle. Disabled plugins' extension points
    /// are filtered out at every use site (menu / panels / events).
    pub fn set_enabled(&mut self, name: &str, enabled: bool) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.manifest.name == name) {
            e.enabled = enabled;
        }
    }

    /// Fire a host event: every enabled plugin subscribed to `ev` gets one
    /// envelope request dispatched through the mock host, and the envelope
    /// round-trip (or the denial) is recorded for the plugin panel.
    pub fn on_event(&mut self, ev: EventSubscription) {
        let ev_name = match ev {
            EventSubscription::SaveRequested => "save_requested",
            EventSubscription::NoteChanged => "note_changed",
            EventSubscription::SyncCompleted => "sync_completed",
        };
        let names: Vec<String> = self
            .entries
            .iter()
            .filter(|e| e.enabled)
            .map(|e| e.manifest.name.clone())
            .collect();
        for name in names {
            let Some(reg) = self.host.plugin(&name) else { continue };
            if !reg.event_subscriptions.contains(&ev) {
                continue;
            }
            self.dispatch_and_log(
                &name,
                "events.subscribe",
                serde_json::json!({ "event": ev_name }),
            );
        }
    }

    /// Run a plugin command (mock): dispatch a `notes.read` envelope through
    /// the mock host so the permission plumbing is exercised, and show the
    /// mock toast. Returns the toast text.
    pub fn run_command(&mut self, plugin: &str, command: &CommandDef) -> String {
        self.dispatch_and_log(plugin, "notes.read", serde_json::json!({ "path": "current" }));
        format!("plugin command executed (mock): {}", command.title)
    }

    /// Build a request envelope, push it through `TestPluginHost::dispatch`
    /// and record the round-trip result in the event log.
    fn dispatch_and_log(&mut self, plugin: &str, method: &str, params: serde_json::Value) {
        self.corr += 1;
        let req = Envelope::request(format!("corr-{}", self.corr), method, params);
        let line = match self.host.dispatch(plugin, req.clone()) {
            Ok(resp) => {
                let result = match &resp.body {
                    EnvelopeBody::Response { result } => {
                        serde_json::to_string(result).unwrap_or_default()
                    }
                    _ => String::new(),
                };
                format!("[{plugin}] {method} → {result}")
            }
            Err(e) => format!("[{plugin}] {method} → error: {e}"),
        };
        self.event_log.push(line);
        if self.event_log.len() > EVENT_LOG_CAP {
            self.event_log.remove(0);
        }
    }
}

/// `<root>/plugins` — the plugin discovery root under the note home.
fn plugin_dir(root: &Path) -> PathBuf {
    root.join("plugins")
}

/// Extension points registered for a discovered plugin. Without a wasm
/// runtime the manifest cannot express them, so only the built-in demo
/// plugin contributes points (declared statically here).
fn extension_points_for(name: &str) -> (Vec<CommandDef>, Vec<PanelDef>, Vec<EventSubscription>) {
    if name != DEMO_PLUGIN_ID {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let commands = vec![
        CommandDef {
            id: "demo.insert-template".into(),
            title: "Insert template".into(),
            hotkey_hint: Some("Ctrl+Shift+K".into()),
        },
        CommandDef {
            id: "demo.word-count".into(),
            title: "Word count".into(),
            hotkey_hint: None,
        },
    ];
    let panels = vec![PanelDef {
        id: "demo.outline".into(),
        title: "Outline".into(),
        slot: PanelSlot::Sidebar,
    }];
    let events = vec![EventSubscription::SaveRequested, EventSubscription::SyncCompleted];
    (commands, panels, events)
}

/// Write the demo plugin manifest into the plugins directory on first run
/// (best-effort; a failure just means the demo plugin is not discovered).
fn seed_demo_plugin(plugins_dir: &Path) {
    let dir = plugins_dir.join(DEMO_PLUGIN_ID);
    let manifest_path = dir.join("plugin.json");
    if manifest_path.exists() {
        return;
    }
    let manifest = PluginManifest {
        name: DEMO_PLUGIN_ID.into(),
        version: "0.1.0".into(),
        api_version: API_VERSION,
        permissions: vec![
            Permission::UiPanels,
            Permission::Commands,
            Permission::Events,
            Permission::NoteRead,
        ],
        entry: "demo.wasm".into(),
    };
    let Ok(json) = serde_json::to_string_pretty(&manifest) else { return };
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(manifest_path, json);
    }
}

/// Shared registry handle passed around the app (UI + background threads).
pub type SharedPlugins = Arc<Mutex<Plugins>>;

/// Lock helper mirroring the app's other shared-state access patterns.
pub fn lock_plugins(p: &SharedPlugins) -> std::sync::MutexGuard<'_, Plugins> {
    // Poisoned locks are practically unreachable (no panics while holding);
    // recover so a poisoned lock cannot brick the UI permanently.
    p.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use noter_plugin_api::API_VERSION;

    #[test]
    fn load_discovers_demo_plugin_and_registers_points() {
        let root = std::env::temp_dir().join(format!("noter-plugins-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut p = Plugins::load(&root);
        assert_eq!(p.entries.len(), 1, "demo plugin must be seeded + discovered");
        assert_eq!(p.entries[0].manifest.name, DEMO_PLUGIN_ID);
        assert!(p.load_errors.is_empty());
        assert_eq!(p.enabled_commands().len(), 2);
        assert_eq!(p.enabled_panels(PanelSlot::Sidebar).len(), 1);

        // Event dispatch round-trips through the mock host.
        p.lock_free_on_event();
    }

    // Small helper so the test can call on_event without a full State.
    impl Plugins {
        fn lock_free_on_event(&mut self) {
            self.on_event(EventSubscription::SaveRequested);
            assert!(self.event_log.iter().any(|l| l.contains("events.subscribe") && l.contains("status")));
            // Toggle off: no new dispatches.
            self.set_enabled(DEMO_PLUGIN_ID, false);
            let before = self.event_log.len();
            self.on_event(EventSubscription::SyncCompleted);
            assert_eq!(self.event_log.len(), before, "disabled plugins must not receive events");
        }
    }

    #[test]
    fn invalid_manifest_is_reported_not_fatal() {
        let root = std::env::temp_dir().join(format!("noter-plugins-bad-{}", std::process::id()));
        let dir = root.join("plugins").join("bad-plugin");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            format!(
                r#"{{"name":"bad-plugin","version":"0.1.0","api_version":{},"entry":"evil.js"}}"#,
                API_VERSION
            ),
        )
        .unwrap();
        let p = Plugins::load(&root);
        // The demo plugin is seeded and discovered; the bad one is skipped.
        assert_eq!(p.entries.len(), 1);
        assert_eq!(p.load_errors.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
