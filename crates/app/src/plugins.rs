//! Desktop plugin registry (M2): manifest discovery + real wasmtime
//! execution through `noter_plugin_host`.
//!
//! At startup this module scans `<NOTER_HOME>/plugins/*/plugin.json`,
//! validates each manifest and instantiates the plugin's entry wasm in a
//! sandboxed wasmtime engine (no WASI, no network, no filesystem, no
//! clock — guests can only touch their own linear memory and reach the
//! host through the capability-checked `noter:host/host_call` import).
//!
//! - Manifest-level or instance-level api-version mismatches, missing
//!   entry wasm files and instantiation failures land in `load_errors`;
//!   other plugins are unaffected.
//! - Extension points (commands / panel / events) are still declared
//!   statically per plugin (see `extension_points_for`): the noter plugin
//!   ABI v1 has no discovery message yet, so registration remains
//!   host-side metadata for now.
//! - The built-in demo plugin (`demo-plugin`) is seeded on first run.
//!   Its wasm is compiled from a wat source inlined below (the wasm
//!   binary itself is never checked into the repo); the guest is a thin
//!   proxy that forwards every envelope it receives to the host import,
//!   exercising the full host -> plugin -> host round trip.
//! - Disabled plugins keep their registration but every use site (menu,
//!   panels, event dispatch) filters them out.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use wasmtime::Engine;

use noter_plugin_api::{
    CommandDef, Envelope, EnvelopeBody, EventSubscription, PanelDef, PanelSlot, Permission,
    PluginError, PluginManifest, API_VERSION,
};
use noter_plugin_host::{HostApi, WasmtimePlugin};
use noter_storage::StorageBackend;

/// Plugin id of the bundled demo plugin.
pub const DEMO_PLUGIN_ID: &str = "demo-plugin";

/// How long a toast stays visible.
pub const TOAST_TTL: Duration = Duration::from_secs(3);

/// Maximum number of envelope round-trip lines kept in the plugin panel.
const EVENT_LOG_CAP: usize = 12;

/// Wall-clock budget for one plugin call (epoch-interruption based).
const PLUGIN_CALL_TIMEOUT: Duration = Duration::from_secs(5);

/// Demo plugin guest: forwards every received envelope to the
/// `noter:host` host import and copies the host's reply back. Also
/// exports a `plugin_api_version = 1` global so the instance-level
/// version belt is exercised. Compiled from wat at seed time to avoid
/// committing a wasm binary.
const DEMO_PLUGIN_WAT: &str = r#"
(module
  (import "noter:host" "host_call" (func $hc (param i32 i32) (result i32)))
  (memory (export "memory") 4)
  (global (export "plugin_api_version") i32 (i32.const 1))
  (func (export "host_call") (param $p i32) (param $l i32) (result i32)
    (local $rp i32)
    (local.set $rp (call $hc (local.get $p) (local.get $l)))
    (local.set $l (i32.load (local.get $rp)))
    (memory.copy (i32.const 131076) (i32.add (local.get $rp) (i32.const 4)) (local.get $l))
    (i32.store (i32.const 131072) (local.get $l))
    (i32.const 131072)))
"#;

/// Real host-side API: serves plugin `notes.read` / `notes.write` through
/// the app's shared [`crate::SaveCore`] (DiskBackend + debounced writer
/// thread). `network.fetch` is not supported this milestone (the network
/// proxy is deferred to a later iteration).
///
/// Concurrency: calls arrive from the plugin worker (wasmtime call), so
/// every disk access clones the backend/runtime handles out of the
/// `SaveCore` mutex and blocks on the dedicated IO runtime — the same
/// pattern the writer thread and sync hooks use. No lock is held across
/// an awaited/blocking IO call, and the lock order is always
/// plugins → SaveCore (never the reverse), so no deadlock is possible.
pub struct AppHostApi {
    /// Shared save core (`None` in demo fallback mode: no disk home).
    save: Option<Arc<Mutex<crate::SaveCore>>>,
    /// External (plugin) writes pending application to the UI note cache.
    /// Drained on the UI thread by `State::drain_plugin_writes` during the
    /// view build: open editors get their `TextEdit` replaced and any
    /// debounced pending write for the same path is dropped, so the writer
    /// thread cannot clobber the plugin write with stale editor content.
    inbox: Arc<Mutex<Vec<(String, String)>>>,
}

impl AppHostApi {
    /// Build the real host api on top of the app's save core.
    pub fn new(save: Option<Arc<Mutex<crate::SaveCore>>>) -> Self {
        AppHostApi { save, inbox: Arc::new(Mutex::new(Vec::new())) }
    }

    /// Take the external writes accumulated so far (UI-thread drain).
    pub fn take_writes(&self) -> Vec<(String, String)> {
        let mut inbox = self
            .inbox
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *inbox)
    }
}

impl HostApi for AppHostApi {
    fn handle(
        &self,
        _plugin: &str,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, PluginError> {
        match method {
            "notes.read" => {
                let Some(save) = &self.save else {
                    return Err(PluginError::Envelope(
                        "note storage unavailable (demo mode has no disk home)".into(),
                    ));
                };
                let path = params
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        PluginError::Envelope("params.path must be a string".into())
                    })?;
                // Prefer a not-yet-flushed editor edit over the stale disk
                // copy so a read never lags behind pending typing.
                {
                    let core = save.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(p) = &core.pending {
                        if p.path == path {
                            return Ok(serde_json::json!({
                                "path": path,
                                "content": p.text,
                            }));
                        }
                    }
                }
                let (backend, rt) = {
                    let core = save.lock().unwrap_or_else(|e| e.into_inner());
                    (Arc::clone(&core.backend), Arc::clone(&core.rt))
                };
                let bytes = rt
                    .block_on(backend.read(path))
                    .map_err(|e| PluginError::Envelope(format!("read failed: {e}")))?;
                let content = String::from_utf8(bytes).map_err(|_| {
                    PluginError::Envelope("note is not valid UTF-8".into())
                })?;
                Ok(serde_json::json!({ "path": path, "content": content }))
            }
            "notes.write" => {
                let Some(save) = &self.save else {
                    return Err(PluginError::Envelope(
                        "note storage unavailable (demo mode has no disk home)".into(),
                    ));
                };
                let path = params
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        PluginError::Envelope("params.path must be a string".into())
                    })?;
                let content = params
                    .get("content")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        PluginError::Envelope("params.content must be a string".into())
                    })?;
                let (backend, rt) = {
                    let core = save.lock().unwrap_or_else(|e| e.into_inner());
                    (Arc::clone(&core.backend), Arc::clone(&core.rt))
                };
                rt.block_on(backend.write(path, content.as_bytes()))
                    .map_err(|e| PluginError::Envelope(format!("write failed: {e}")))?;
                self.inbox
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push((path.to_owned(), content.to_owned()));
                Ok(serde_json::json!({ "status": "ok" }))
            }
            // Registration / subscription points: accepted (the app reads
            // its static extension-point table; the ABI has no discovery
            // flow yet), no storage needed.
            "ui.registerPanel" | "commands.register" | "events.subscribe" => {
                Ok(serde_json::json!({ "status": "ok" }))
            }
            // Deferred: the network proxy ships in a later iteration.
            "network.fetch" => Err(PluginError::Envelope(
                "network.fetch is not supported yet".into(),
            )),
            other => Err(PluginError::Envelope(format!(
                "unknown host method `{other}`"
            ))),
        }
    }
}

/// One instantiated plugin: the wasmtime instance plus the static
/// extension points it contributes (see `extension_points_for`).
struct HostedPlugin {
    instance: WasmtimePlugin,
    commands: Vec<CommandDef>,
    panels: Vec<PanelDef>,
    events: Vec<EventSubscription>,
}

/// Real wasmtime host: one shared engine + one instantiated guest per
/// discovered plugin, keyed by plugin name (discovery order preserved by
/// the BTreeMap-free `entries` vec below).
struct WasmHost {
    engine: Engine,
    /// Host-side request servicing: the real app backend (note reads and
    /// writes through the shared SaveCore; `network.fetch` unsupported).
    api: Arc<AppHostApi>,
    plugins: BTreeMap<String, HostedPlugin>,
}

impl WasmHost {
    /// Engine failure is practically unreachable; an empty host simply
    /// instantiates nothing. `save` is the app's shared debounced-save
    /// core (`None` in demo fallback mode: every note request errors).
    fn new(save: Option<Arc<Mutex<crate::SaveCore>>>) -> Self {
        let engine = WasmtimePlugin::engine().unwrap_or_else(|_| {
            // A throwaway config-less engine; every later instantiate call
            // will fail with its own load error.
            Engine::default()
        });
        WasmHost {
            engine,
            api: Arc::new(AppHostApi::new(save)),
            plugins: BTreeMap::new(),
        }
    }

    /// Instantiate `manifest` from its entry wasm bytes. All failures are
    /// returned (never fatal) so the caller can route them to
    /// `load_errors`.
    fn instantiate(
        &mut self,
        manifest: &PluginManifest,
        wasm: &[u8],
        commands: Vec<CommandDef>,
        panels: Vec<PanelDef>,
        events: Vec<EventSubscription>,
    ) -> Result<(), noter_plugin_host::HostError> {
        // Manifest validation (including the api_version belt) happens
        // inside `WasmtimePlugin::instantiate`; every failure is mapped to
        // a load error by the caller.
        let caps = noter_plugin_api::CapabilitySet::from_manifest(manifest);
        let instance = WasmtimePlugin::instantiate(
            &self.engine,
            manifest,
            &caps,
            wasm,
            Arc::clone(&self.api) as Arc<dyn HostApi>,
        )?;
        self.plugins.insert(
            manifest.name.clone(),
            HostedPlugin { instance, commands, panels, events },
        );
        Ok(())
    }
}

/// One discovered plugin: its validated manifest plus the in-memory
/// enabled switch (persisting the switch is deferred to a later milestone).
pub struct PluginEntry {
    pub manifest: PluginManifest,
    pub enabled: bool,
}

impl PluginEntry {
    /// Permission badges shown in the plugin list and the panel header.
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
    /// Real wasmtime executor (one sandboxed guest per plugin).
    host: WasmHost,
    /// Discovery order preserved for stable rendering.
    pub entries: Vec<PluginEntry>,
    /// One line per manifest that failed validation / parsing /
    /// instantiation.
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
            host: WasmHost::new(None),
            entries: Vec::new(),
            load_errors: Vec::new(),
            event_log: Vec::new(),
            corr: 0,
        }
    }

    /// Scan `<root>/plugins/*/plugin.json`, seed the demo plugin when it
    /// is missing, validate every manifest and instantiate each entry
    /// wasm in the shared wasmtime engine. `save` is the app's shared
    /// debounced-save core backing the real host api.
    pub fn load(
        root: &Path,
        save: Option<Arc<Mutex<crate::SaveCore>>>,
    ) -> Plugins {
        let plugins_dir = plugin_dir(root);
        seed_demo_plugin(&plugins_dir);

        let mut out = Plugins {
            host: WasmHost::new(save),
            entries: Vec::new(),
            load_errors: Vec::new(),
            event_log: Vec::new(),
            corr: 0,
        };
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
            let wasm_path = dir.join(&manifest.entry);
            let Ok(wasm) = std::fs::read(&wasm_path) else {
                out.load_errors.push(format!(
                    "{}: entry wasm unreadable: {}",
                    dir.display(),
                    wasm_path.display()
                ));
                continue;
            };
            let (commands, panels, events) = extension_points_for(&manifest.name);
            if let Err(e) = out.host.instantiate(&manifest, &wasm, commands, panels, events) {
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
            if let Some(reg) = self.host.plugins.get(&e.manifest.name) {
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
            if let Some(reg) = self.host.plugins.get(&e.manifest.name) {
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

    /// Direct host-api call, bypassing the wasm guest (used by tests and
    /// available for future host-side plumbing). Capability checks still
    /// apply on the guest path; this raw entry point is for trusted use.
    #[allow(dead_code)] // test helper; kept pub for future host plumbing
    pub fn host_call(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, PluginError> {
        self.host.api.handle("host", method, &params)
    }

    /// Take the external (plugin) note writes accumulated since the last
    /// drain. The UI thread calls this during the view build and applies
    /// them to the open-editor cache (see `State::drain_plugin_writes`).
    pub fn take_plugin_writes(&self) -> Vec<(String, String)> {
        self.host.api.take_writes()
    }

    /// Fire a host event: every enabled plugin subscribed to `ev` gets one
    /// envelope request dispatched through its wasmtime guest, and the
    /// envelope round-trip (or the failure) is recorded for the plugin
    /// panel.
    pub fn on_event(&mut self, ev: EventSubscription) {
        let names: Vec<String> = self
            .entries
            .iter()
            .filter(|e| e.enabled)
            .map(|e| e.manifest.name.clone())
            .collect();
        for name in names {
            let Some(reg) = self.host.plugins.get(&name) else { continue };
            if !reg.events.contains(&ev) {
                continue;
            }
            // The host api deserializes the params straight into an
            // EventSubscription, so the wire form is the bare event name.
            let params = serde_json::to_value(&ev).unwrap_or(serde_json::Value::Null);
            self.dispatch_and_log(&name, "events.subscribe", params);
        }
    }

    /// Run a plugin command: dispatch a `notes.read` envelope through the
    /// plugin's sandboxed guest so the permission plumbing is exercised,
    /// and report the result in a toast.
    pub fn run_command(&mut self, plugin: &str, command: &CommandDef) -> String {
        self.dispatch_and_log(plugin, "notes.read", serde_json::json!({ "path": "current" }));
        format!("plugin command executed: {}", command.title)
    }

    /// Build a request envelope, push it through the plugin's wasmtime
    /// guest (with a call timeout) and record the round-trip result in
    /// the event log. Timeout / trap / capability-denial failures are
    /// rendered as English error lines.
    fn dispatch_and_log(&mut self, plugin: &str, method: &str, params: serde_json::Value) {
        self.corr += 1;
        let req = Envelope::request(format!("corr-{}", self.corr), method, params);
        let line = match self.host.plugins.get_mut(plugin) {
            None => format!("[{plugin}] {method} → error: plugin not instantiated"),
            Some(hosted) => match hosted.instance.call_with_timeout(&req, PLUGIN_CALL_TIMEOUT) {
                Ok(resp) => {
                    let result = match &resp.body {
                        EnvelopeBody::Response { result } => {
                            serde_json::to_string(result).unwrap_or_default()
                        }
                        EnvelopeBody::Error { code, message } => {
                            format!("error {code}: {message}")
                        }
                        _ => String::new(),
                    };
                    format!("[{plugin}] {method} → {result}")
                }
                Err(e) => format!("[{plugin}] {method} → {}", describe_host_error(&e)),
            },
        };
        self.event_log.push(line);
        if self.event_log.len() > EVENT_LOG_CAP {
            self.event_log.remove(0);
        }
    }
}

/// Map a host-side failure to a short English log line (timeout / trap /
/// capability denial / api-version mismatch / abi / module).
fn describe_host_error(e: &noter_plugin_host::HostError) -> String {
    match e {
        noter_plugin_host::HostError::Api(PluginError::Denied { permission, .. }) => {
            format!("denied: required capability {permission} not granted")
        }
        noter_plugin_host::HostError::Api(PluginError::ApiVersionIncompatible {
            plugin_version,
            host_version,
        }) => {
            format!("api version incompatible: plugin needs {plugin_version}, host provides {host_version}")
        }
        noter_plugin_host::HostError::Timeout => "plugin call timed out".into(),
        noter_plugin_host::HostError::Trap(msg) => format!("plugin trap: {msg}"),
        other => format!("error: {other}"),
    }
}

/// `<root>/plugins` — the plugin discovery root under the note home.
fn plugin_dir(root: &Path) -> PathBuf {
    root.join("plugins")
}

/// Extension points registered for a discovered plugin. The noter plugin
/// ABI v1 has no discovery message, so the manifest cannot express them:
/// only the built-in demo plugin contributes points (declared statically
/// here until the protocol grows a registration flow).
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

/// Write the demo plugin (manifest + entry wasm) into the plugins
/// directory on first run (best-effort; a failure just means the demo
/// plugin is not discovered).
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
    // Compile the inlined wat to a portable wasm binary on first run so
    // no wasm binary needs to be committed to the repo.
    let Ok(wasm) = wat::parse_str(DEMO_PLUGIN_WAT) else { return };
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(manifest_path, json);
        let _ = std::fs::write(dir.join("demo.wasm"), wasm);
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
        let mut p = Plugins::load(&root, None);
        assert_eq!(p.entries.len(), 1, "demo plugin must be seeded + discovered");
        assert_eq!(p.entries[0].manifest.name, DEMO_PLUGIN_ID);
        assert!(p.load_errors.is_empty(), "{:?}", p.load_errors);
        assert_eq!(p.enabled_commands().len(), 2);
        assert_eq!(p.enabled_panels(PanelSlot::Sidebar).len(), 1);

        // Event dispatch round-trips through the real wasmtime guest.
        p.lock_free_on_event();
    }

    // Small helper so the test can call on_event without a full State.
    impl Plugins {
        fn lock_free_on_event(&mut self) {
            self.on_event(EventSubscription::SaveRequested);
            assert!(
                self.event_log.iter().any(|l| l.contains("events.subscribe") && l.contains("status")),
                "event log: {:?}",
                self.event_log
            );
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
        let p = Plugins::load(&root, None);
        // The demo plugin is seeded, instantiated and discovered; the bad
        // one is skipped into load_errors.
        assert_eq!(p.entries.len(), 1);
        assert_eq!(p.load_errors.len(), 1, "{:?}", p.load_errors);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn incompatible_api_version_plugin_lands_in_load_errors() {
        let root =
            std::env::temp_dir().join(format!("noter-plugins-ver-{}", std::process::id()));
        let demo_dir = root.join("plugins").join(DEMO_PLUGIN_ID);
        std::fs::create_dir_all(&demo_dir).unwrap();
        // Reuse the seeded demo wasm with a future api_version manifest.
        let p = Plugins::load(&root, None);
        assert_eq!(p.entries.len(), 1);
        let wasm = std::fs::read(demo_dir.join("demo.wasm")).unwrap();
        let stale_dir = root.join("plugins").join("stale-plugin");
        std::fs::create_dir_all(&stale_dir).unwrap();
        std::fs::write(
            stale_dir.join("plugin.json"),
            format!(
                r#"{{"name":"stale-plugin","version":"0.1.0","api_version":{},"entry":"stale.wasm"}}"#,
                API_VERSION + 1
            ),
        )
        .unwrap();
        std::fs::write(stale_dir.join("stale.wasm"), wasm).unwrap();
        let mut p = Plugins::load(&root, None);
        assert_eq!(p.entries.len(), 1, "only the demo plugin must load");
        assert_eq!(p.load_errors.len(), 1);
        assert!(p.load_errors[0].contains("api version incompatible"));
        // The healthy plugin still dispatches.
        p.on_event(EventSubscription::SaveRequested);
        assert!(!p.event_log.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn seeded_demo_wasm_is_a_valid_abi_module() {
        // The wat-compiled seed binary must instantiate on its own.
        let root = std::env::temp_dir().join(format!("noter-plugins-wasm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let p = Plugins::load(&root, None);
        assert!(p.load_errors.is_empty());
        let wasm = std::fs::read(root.join("plugins").join(DEMO_PLUGIN_ID).join("demo.wasm")).unwrap();
        let engine = WasmtimePlugin::engine().unwrap();
        let manifest = PluginManifest {
            name: DEMO_PLUGIN_ID.into(),
            version: "0.1.0".into(),
            api_version: API_VERSION,
            permissions: vec![Permission::Events],
            entry: "demo.wasm".into(),
        };
        let caps = noter_plugin_api::CapabilitySet::from_permissions([Permission::Events]);
        let mut plugin = WasmtimePlugin::instantiate(
            &engine,
            &manifest,
            &caps,
            &wasm,
            Arc::new(AppHostApi::new(None)),
        )
        .unwrap();
        let resp = plugin
            .call(&Envelope::request(
                "c1",
                "events.subscribe",
                // Wire form is the bare event name (deserialized straight
                // into an EventSubscription by the host api).
                serde_json::json!("save_requested"),            ))
            .unwrap();
        match resp.body {
            EnvelopeBody::Response { result } => assert_eq!(result["status"], "ok"),
            other => panic!("expected response envelope, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn plugin_host_api_reads_and_writes_real_notes() {
        let root =
            std::env::temp_dir().join(format!("noter-plugins-real-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let backend = noter_storage::DiskBackend::new(&root).unwrap();
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        rt.block_on(backend.write("Welcome.md", b"# Welcome")).unwrap();
        let save = Arc::new(Mutex::new(crate::SaveCore {
            backend: Arc::new(backend),
            rt,
            last_rev: 0,
            pending: None,
            client: crate::SyncClient::new(crate::DEFAULT_SERVER).unwrap(),
            base_url: String::new(),
            sync_busy: false,
            debounce: std::time::Duration::from_millis(800),
        }));
        let mut p = Plugins::load(&root, Some(Arc::clone(&save)));

        // notes.read round-trips the real file content.
        let got = p
            .host_call("notes.read", serde_json::json!({ "path": "Welcome.md" }))
            .unwrap();
        assert_eq!(got["content"], "# Welcome");

        // notes.write lands on disk through the backend and reads back.
        let st = p
            .host_call(
                "notes.write",
                serde_json::json!({ "path": "From Plugin.md", "content": "hello" }),
            )
            .unwrap();
        assert_eq!(st["status"], "ok");
        let got = p
            .host_call("notes.read", serde_json::json!({ "path": "From Plugin.md" }))
            .unwrap();
        assert_eq!(got["content"], "hello");
        let on_disk = std::fs::read(root.join("From Plugin.md")).unwrap();
        assert_eq!(on_disk, b"hello", "the plugin write must hit the real disk");

        // The write is queued once for the UI note cache, then drained.
        assert_eq!(
            p.take_plugin_writes(),
            vec![("From Plugin.md".to_string(), "hello".to_string())]
        );
        assert!(p.take_plugin_writes().is_empty());

        // A pending editor edit wins over the stale disk copy.
        {
            let mut core = save.lock().unwrap();
            core.pending = Some(crate::Pending {
                path: "Welcome.md".into(),
                text: "# Draft".into(),
                at: std::time::Instant::now(),
            });
        }
        let got = p
            .host_call("notes.read", serde_json::json!({ "path": "Welcome.md" }))
            .unwrap();
        assert_eq!(got["content"], "# Draft");

        // network.fetch is unsupported this milestone.
        let err = p.host_call("network.fetch", serde_json::json!({})).unwrap_err();
        assert!(err.to_string().contains("not supported"), "{err}");

        let _ = std::fs::remove_dir_all(&root);
    }
}
