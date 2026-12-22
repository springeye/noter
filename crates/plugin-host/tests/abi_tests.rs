//! ABI v1 integration tests against hand-written `wat` guest modules.
//!
//! Guests:
//! - `echo`: copies the request back as the reply (host -> plugin round trip).
//! - `proxy`: forwards the request envelope it received to the
//!   `noter:host` host import and copies the host's reply back
//!   (plugin -> host path).
//! - `garbage`: replies with non-JSON bytes (bad envelope).
//! - `echo_bad_version`: echo plus a `plugin_api_version = 99` global.
//! - `echo_good_version`: echo plus `plugin_api_version = 1`.
//! - `spin`: infinite loop (timeout via epoch interruption).

use std::sync::Arc;
use std::time::Duration;

use noter_plugin_api::capability::{CapabilitySet, Permission};
use noter_plugin_api::envelope::{Envelope, EnvelopeBody};
use noter_plugin_api::manifest::{API_VERSION, PluginManifest};
use noter_plugin_host::{HostApi, HostError, MockHostApi, WasmtimePlugin};

const ECHO: &str = r#"
(module
  (memory (export "memory") 4)
  (func (export "host_call") (param $p i32) (param $l i32) (result i32)
    (memory.copy (i32.const 131076) (local.get $p) (local.get $l))
    (i32.store (i32.const 131072) (local.get $l))
    (i32.const 131072)))
"#;

const ECHO_BAD_VERSION: &str = r#"
(module
  (memory (export "memory") 4)
  (global (export "plugin_api_version") i32 (i32.const 99))
  (func (export "host_call") (param $p i32) (param $l i32) (result i32)
    (memory.copy (i32.const 131076) (local.get $p) (local.get $l))
    (i32.store (i32.const 131072) (local.get $l))
    (i32.const 131072)))
"#;

const ECHO_GOOD_VERSION: &str = r#"
(module
  (memory (export "memory") 4)
  (global (export "plugin_api_version") i32 (i32.const 1))
  (func (export "host_call") (param $p i32) (param $l i32) (result i32)
    (memory.copy (i32.const 131076) (local.get $p) (local.get $l))
    (i32.store (i32.const 131072) (local.get $l))
    (i32.const 131072)))
"#;

const PROXY: &str = r#"
(module
  (import "noter:host" "host_call" (func $hc (param i32 i32) (result i32)))
  (memory (export "memory") 4)
  (func (export "host_call") (param $p i32) (param $l i32) (result i32)
    (local $rp i32)
    (local.set $rp (call $hc (local.get $p) (local.get $l)))
    (local.set $l (i32.load (local.get $rp)))
    (memory.copy (i32.const 131076) (i32.add (local.get $rp) (i32.const 4)) (local.get $l))
    (i32.store (i32.const 131072) (local.get $l))
    (i32.const 131072)))
"#;

const GARBAGE: &str = r#"
(module
  (memory (export "memory") 4)
  (data (i32.const 4) "{not json")
  (func (export "host_call") (param i32 i32) (result i32)
    (i32.store (i32.const 0) (i32.const 9))
    (i32.const 0)))
"#;

const SPIN: &str = r#"
(module
  (memory (export "memory") 4)
  (func (export "host_call") (param i32 i32) (result i32)
    (loop $l (br $l))
    (i32.const 0)))
"#;

fn manifest(name: &str, permissions: &[Permission]) -> PluginManifest {
    PluginManifest {
        name: name.into(),
        version: "0.1.0".into(),
        api_version: API_VERSION,
        permissions: permissions.to_vec(),
        entry: format!("{name}.wasm"),
    }
}

fn instantiate(
    manifest: &PluginManifest,
    caps: &CapabilitySet,
    wat: &str,
    api: Arc<dyn HostApi>,
) -> WasmtimePlugin {
    let engine = WasmtimePlugin::engine().unwrap();
    WasmtimePlugin::instantiate(&engine, manifest, caps, wat.as_bytes(), api).unwrap()
}

#[test]
fn echo_roundtrip() {
    let api = Arc::new(MockHostApi::new().with_note("a.md", "# hello"));
    let mut plugin = instantiate(
        &manifest("echo-plugin", &[Permission::NoteRead]),
        &CapabilitySet::from_permissions([Permission::NoteRead]),
        ECHO,
        api,
    );
    let resp = plugin
        .call(&Envelope::request(
            "req-1",
            "notes.read",
            serde_json::json!({"path": "a.md"}),
        ))
        .unwrap();
    // echo guest copies the request back verbatim...
    assert_eq!(resp.correlation_id, "req-1");
    let EnvelopeBody::Request { method, params } = resp.body else {
        panic!("expected the echoed request, got {:?}", resp.body);
    };
    assert_eq!(method, "notes.read");
    assert_eq!(params["path"], "a.md");
}

#[test]
fn network_fetch_denied_without_capability() {
    let api = Arc::new(MockHostApi::new());
    let mut plugin = instantiate(
        &manifest("netless-plugin", &[]),
        &CapabilitySet::from_permissions([]),
        PROXY,
        api.clone(),
    );
    // The host-side pre-check denies before the guest ever runs (the
    // wire-level denial funnel is covered by `dispatch_request` unit
    // tests in the library).
    let err = plugin
        .call(&Envelope::request(
            "req-2",
            "network.fetch",
            serde_json::json!({"url": "https://example.com"}),
        ))
        .unwrap_err();
    assert!(
        matches!(
            err,
            HostError::Api(noter_plugin_api::PluginError::Denied {
                permission: Permission::NetworkProxy,
                ..
            })
        ),
        "got {err:?}"
    );
    assert!(api.network_calls().is_empty());
}

#[test]
fn network_fetch_allowed_with_capability() {
    let api = Arc::new(MockHostApi::new());
    let mut plugin = instantiate(
        &manifest("netty-plugin", &[Permission::NetworkProxy]),
        &CapabilitySet::from_permissions([Permission::NetworkProxy]),
        PROXY,
        api.clone(),
    );
    let resp = plugin
        .call(&Envelope::request(
            "req-3",
            "network.fetch",
            serde_json::json!({"url": "https://example.com"}),
        ))
        .unwrap();
    let EnvelopeBody::Response { result } = resp.body else {
        panic!("expected response envelope, got {:?}", resp.body);
    };
    assert_eq!(result["status"], 200);
    let calls = api.network_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "netty-plugin");
}

#[test]
fn notes_write_then_read_through_mock() {
    let api = Arc::new(MockHostApi::new());
    let mut plugin = instantiate(
        &manifest("writer-plugin", &[Permission::NoteWrite, Permission::NoteRead]),
        &CapabilitySet::from_permissions([Permission::NoteWrite, Permission::NoteRead]),
        PROXY,
        api.clone(),
    );
    let resp = plugin
        .call(&Envelope::request(
            "w1",
            "notes.write",
            serde_json::json!({"path": "x.md", "content": "written by plugin"}),
        ))
        .unwrap();
    assert!(matches!(resp.body, EnvelopeBody::Response { .. }));

    let resp = plugin
        .call(&Envelope::request(
            "r1",
            "notes.read",
            serde_json::json!({"path": "x.md"}),
        ))
        .unwrap();
    let EnvelopeBody::Response { result } = resp.body else {
        panic!("expected response envelope, got {:?}", resp.body);
    };
    assert_eq!(result["content"], "written by plugin");
}

#[test]
fn api_version_global_mismatch_rejected() {
    let engine = WasmtimePlugin::engine().unwrap();
    let err = match WasmtimePlugin::instantiate(
        &engine,
        &manifest("stale-plugin", &[]),
        &CapabilitySet::default(),
        ECHO_BAD_VERSION.as_bytes(),
        Arc::new(MockHostApi::new()),
    ) {
        Err(e) => e,
        Ok(_) => panic!("expected instantiation to fail"),
    };
    assert!(
        matches!(err, HostError::Api(noter_plugin_api::PluginError::ApiVersionIncompatible { plugin_version: 99, host_version: 1 })),
        "got {err:?}"
    );
}

#[test]
fn api_version_global_match_accepted() {
    let mut plugin = instantiate(
        &manifest("fresh-plugin", &[Permission::NoteRead]),
        &CapabilitySet::from_permissions([Permission::NoteRead]),
        ECHO_GOOD_VERSION,
        Arc::new(MockHostApi::new().with_note("a", "hi")),
    );
    assert!(plugin.call(&Envelope::request("c", "notes.read", serde_json::json!({"path": "a"}))).is_ok());
}

#[test]
fn missing_api_version_global_assumed_compatible() {
    // PROXY has no plugin_api_version global.
    let mut plugin = instantiate(
        &manifest("legacy-plugin", &[Permission::NetworkProxy]),
        &CapabilitySet::from_permissions([Permission::NetworkProxy]),
        PROXY,
        Arc::new(MockHostApi::new()),
    );
    assert!(plugin
        .call(&Envelope::request("c", "network.fetch", serde_json::json!({})))
        .is_ok());
}

#[test]
fn manifest_api_version_is_first_belt() {
    let engine = WasmtimePlugin::engine().unwrap();
    let mut m = manifest("future-plugin", &[]);
    m.api_version = API_VERSION + 1;
    let err = match WasmtimePlugin::instantiate(
        &engine,
        &m,
        &CapabilitySet::default(),
        ECHO.as_bytes(),
        Arc::new(MockHostApi::new()),
    ) {
        Err(e) => e,
        Ok(_) => panic!("expected instantiation to fail"),
    };
    assert!(matches!(
        err,
        HostError::Api(noter_plugin_api::PluginError::ApiVersionIncompatible { .. })
    ));
}

#[test]
fn bad_envelope_from_plugin_is_reported() {
    let mut plugin = instantiate(
        &manifest("garbage-plugin", &[Permission::NoteRead]),
        &CapabilitySet::from_permissions([Permission::NoteRead]),
        GARBAGE,
        Arc::new(MockHostApi::new()),
    );
    let err = plugin
        .call(&Envelope::request("c", "notes.read", serde_json::json!({"path": "a"})))
        .unwrap_err();
    match err {
        HostError::Api(noter_plugin_api::PluginError::Envelope(msg)) => {
            assert!(msg.contains("malformed"), "got: {msg}");
        }
        other => panic!("expected Envelope error, got {other:?}"),
    }
}

#[test]
fn runaway_guest_times_out_via_epoch() {
    let mut plugin = instantiate(
        &manifest("spinner-plugin", &[Permission::NoteRead]),
        &CapabilitySet::from_permissions([Permission::NoteRead]),
        SPIN,
        Arc::new(MockHostApi::new()),
    );
    let err = plugin
        .call_with_timeout(
            &Envelope::request("c", "notes.read", serde_json::json!({"path": "a"})),
            Duration::from_millis(300),
        )
        .unwrap_err();
    assert!(matches!(err, HostError::Timeout), "got {err:?}");
}

#[test]
fn registration_methods_reach_host_registry() {
    let api = Arc::new(MockHostApi::new());
    let mut plugin = instantiate(
        &manifest(
            "ui-plugin",
            &[Permission::UiPanels, Permission::Commands, Permission::Events],
        ),
        &CapabilitySet::from_permissions([
            Permission::UiPanels,
            Permission::Commands,
            Permission::Events,
        ]),
        PROXY,
        api.clone(),
    );
    for (method, params) in [
        (
            "ui.registerPanel",
            serde_json::json!({"id": "ui.outline", "title": "Outline", "slot": "sidebar"}),
        ),
        (
            "commands.register",
            serde_json::json!({"id": "ui.insert", "title": "Insert"}),
        ),
        ("events.subscribe", serde_json::json!("note_changed")),
    ] {
        let resp = plugin.call(&Envelope::request("c", method, params)).unwrap();
        assert!(matches!(resp.body, EnvelopeBody::Response { .. }), "{method} failed: {resp:?}");
    }
    assert_eq!(api.registered_panels().len(), 1);
    assert_eq!(api.registered_commands().len(), 1);
    assert_eq!(api.subscriptions().len(), 1);
}

#[test]
fn undersized_memory_rejected() {
    let tiny = r#"
    (module
      (memory (export "memory") 1)
      (func (export "host_call") (param i32 i32) (result i32) (i32.const 0)))
    "#;
    let engine = WasmtimePlugin::engine().unwrap();
    let err = match WasmtimePlugin::instantiate(
        &engine,
        &manifest("tiny-plugin", &[]),
        &CapabilitySet::default(),
        tiny.as_bytes(),
        Arc::new(MockHostApi::new()),
    ) {
        Err(e) => e,
        Ok(_) => panic!("expected instantiation to fail"),
    };
    assert!(matches!(err, HostError::Abi(_)), "got {err:?}");
}
