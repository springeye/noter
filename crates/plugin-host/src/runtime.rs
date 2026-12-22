//! wasmtime-backed plugin instance.
//!
//! One [`WasmtimePlugin`] owns one guest `Store` whose data is the
//! plugin context (name, granted [`CapabilitySet`], [`HostApi`] handle).
//! See `lib.rs` for the ABI v1 contract.

use std::sync::Arc;
use std::time::Duration;

use noter_plugin_api::capability::CapabilitySet;
use noter_plugin_api::envelope::Envelope;
use noter_plugin_api::error::PluginError;
use noter_plugin_api::manifest::{is_api_version_compatible, API_VERSION};
use wasmtime::{Caller, Engine, Instance, Linker, Module, Store, TypedFunc};

use crate::abi::*;
use crate::error::{classify_call_error, HostError};
use crate::hostapi::{dispatch_request, HostApi};

/// Per-guest store context handed to import handlers.
#[derive(Clone)]
struct PluginCtx {
    name: String,
    caps: CapabilitySet,
    api: Arc<dyn HostApi>,
}

/// A guest that passed api-version negotiation and exposes the ABI v1
/// entry points. Drive it with [`WasmtimePlugin::call`].
pub struct WasmtimePlugin {
    engine: Engine,
    store: Store<PluginCtx>,
    instance: Instance,
    host_call: TypedFunc<(i32, i32), i32>,
}

impl WasmtimePlugin {
    /// Engine with the sandbox defaults this crate mandates:
    /// epoch interruption on, no WASI, no host features. Wasmtime
    /// modules get no filesystem, no sockets, no clock unless the
    /// embedding application explicitly links them (this crate never does).
    pub fn engine() -> Result<Engine, HostError> {
        let mut config = wasmtime::Config::new();
        config.epoch_interruption(true);
        Engine::new(&config).map_err(|e| HostError::Module(format!("{e}")))
    }

    /// Load and instantiate a plugin.
    ///
    /// Compatibility gates, in order:
    /// 1. manifest validation (includes the manifest-level
    ///    `api_version` check — the first belt),
    /// 2. post-instantiation read of the optional `plugin_api_version`
    ///    global (the second belt). Wasmtime cannot inspect global
    ///    *values* before instantiation, so the value check necessarily
    ///    happens right after; on mismatch the instance is discarded
    ///    and [`PluginError::ApiVersionIncompatible`] is returned
    ///    before any `host_call` can run. A missing global is treated
    ///    as version 1.
    pub fn instantiate(
        engine: &Engine,
        manifest: &noter_plugin_api::PluginManifest,
        caps: &CapabilitySet,
        wasm: &[u8],
        api: Arc<dyn HostApi>,
    ) -> Result<Self, HostError> {
        manifest.validate()?;

        let module =
            Module::new(engine, wasm).map_err(|e| HostError::Module(format!("{e}")))?;

        let mut store = Store::new(
            engine,
            PluginCtx {
                name: manifest.name.clone(),
                caps: caps.clone(),
                api,
            },
        );
        // Stores with epoch interruption enabled default to a deadline
        // of 0, which traps on the first guest instruction. Lift it so
        // instantiation and explicit deadline-less calls run freely;
        // `call_with_timeout` tightens it per call.
        store.set_epoch_deadline(u64::MAX);

        let mut linker: Linker<PluginCtx> = Linker::new(engine);
        linker
            .func_wrap(
                ABI_IMPORT_MODULE,
                ABI_IMPORT_FUNC,
                |mut caller: Caller<'_, PluginCtx>, req_ptr: i32, req_len: i32| -> i32 {
                    host_import(&mut caller, req_ptr, req_len)
                },
            )
            .map_err(|e| HostError::Abi(format!("import registration failed: {e}")))?;

        let instance = linker
            .instantiate(&mut store, &module)
            .map_err(|e| HostError::Module(format!("instantiation failed: {e}")))?;

        // Second belt: optional exported api version global.
        if let Some(extern_global) = instance.get_export(&mut store, ABI_VERSION_GLOBAL) {
            let global = extern_global
                .into_global()
                .ok_or_else(|| HostError::Abi("plugin_api_version export is not a global".into()))?;
            let version = match global.get(&mut store) {
                wasmtime::Val::I32(v) => v as u32,
                _ => {
                    return Err(HostError::Abi(
                        "plugin_api_version global must be i32".into(),
                    ))
                }
            };
            if !is_api_version_compatible(version) {
                return Err(PluginError::ApiVersionIncompatible {
                    plugin_version: version,
                    host_version: API_VERSION,
                }
                .into());
            }
        }

        let memory = instance
            .get_export(&mut store, ABI_MEMORY_EXPORT)
            .and_then(|e| e.into_memory())
            .ok_or_else(|| HostError::Abi("missing linear memory export".into()))?;
        if memory.data_size(&store) < ABI_MIN_MEMORY_BYTES {
            return Err(HostError::Abi(format!(
                "linear memory too small: {} bytes, ABI v1 requires at least {ABI_MIN_MEMORY_BYTES}",
                memory.data_size(&store)
            )));
        }

        let host_call = instance
            .get_typed_func::<(i32, i32), i32>(&mut store, ABI_EXPORT_FUNC)
            .map_err(|e| {
                HostError::Abi(format!(
                    "missing export `{ABI_EXPORT_FUNC}` with signature (i32, i32) -> i32: {e}"
                ))
            })?;

        Ok(Self {
            engine: engine.clone(),
            store,
            instance,
            host_call,
        })
    }

    /// Call the plugin with a request envelope and decode its reply.
    pub fn call(&mut self, request: &Envelope) -> Result<Envelope, HostError> {
        self.call_inner(request, None)
    }

    /// Same as [`call`](Self::call) but aborts the guest with an epoch
    /// interrupt after `timeout`.
    ///
    /// Trade-off note: epoch interruption is a cooperative check the
    /// compiler inserts at loop back-edges and call returns — it cannot
    /// preempt long straight-line code, but unlike killing a thread it
    /// leaves the host process intact (a guest cannot be forcibly
    /// killed in-process; the alternatives are a separate OS process per
    /// plugin or simply hanging). For noter's use cases the cooperative
    /// bound is sufficient.
    pub fn call_with_timeout(
        &mut self,
        request: &Envelope,
        timeout: Duration,
    ) -> Result<Envelope, HostError> {
        self.call_inner(request, Some(timeout))
    }

    fn call_inner(
        &mut self,
        request: &Envelope,
        timeout: Option<Duration>,
    ) -> Result<Envelope, HostError> {
        let json = request.to_json()?;
        if json.len() > ABI_MAX_PAYLOAD {
            return Err(HostError::Abi(format!(
                "request payload exceeds ABI v1 cap of {ABI_MAX_PAYLOAD} bytes"
            )));
        }
        self.store
            .data_mut()
            .caps
            .require(request_permission(request).ok_or_else(|| {
                PluginError::Envelope("host can only dispatch known request methods".into())
            })?)?;

        self.write_guest(ABI_REQ_ADDR, json.as_bytes())?;

        match timeout {
            None => self.store.set_epoch_deadline(u64::MAX),
            Some(d) => {
                let engine = self.engine.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(d);
                    engine.increment_epoch();
                });
                self.store.set_epoch_deadline(1);
            }
        }

        let resp_ptr = self
            .host_call
            .call(&mut self.store, (ABI_REQ_ADDR as i32, json.len() as i32))
            .map_err(classify_call_error)?;
        self.store.set_epoch_deadline(u64::MAX);

        let resp_ptr = resp_ptr as u32;
        let len_bytes = self.read_guest(resp_ptr, 4)?;
        let len = u32::from_le_bytes([len_bytes[0], len_bytes[1], len_bytes[2], len_bytes[3]])
            as usize;
        if len > ABI_MAX_PAYLOAD {
            return Err(HostError::Abi(format!(
                "response payload exceeds ABI v1 cap of {ABI_MAX_PAYLOAD} bytes"
            )));
        }
        let payload = self.read_guest(resp_ptr + 4, len)?;
        let payload = String::from_utf8(payload)
            .map_err(|e| HostError::Abi(format!("reply is not valid UTF-8: {e}")))?;
        Envelope::from_json(&payload).map_err(HostError::from)
    }

    fn write_guest(&mut self, addr: u32, bytes: &[u8]) -> Result<(), HostError> {
        let memory = self
            .instance
            .get_export(&mut self.store, ABI_MEMORY_EXPORT)
            .and_then(|e| e.into_memory())
            .ok_or_else(|| HostError::Abi("missing linear memory export".into()))?;
        memory
            .write(&mut self.store, addr as usize, bytes)
            .map_err(|e| HostError::Abi(format!("guest memory write failed: {e}")))?;
        Ok(())
    }

    fn read_guest(&mut self, addr: u32, len: usize) -> Result<Vec<u8>, HostError> {
        let memory = self
            .instance
            .get_export(&mut self.store, ABI_MEMORY_EXPORT)
            .and_then(|e| e.into_memory())
            .ok_or_else(|| HostError::Abi("missing linear memory export".into()))?;
        let mut buf = vec![0u8; len];
        memory
            .read(&self.store, addr as usize, &mut buf)
            .map_err(|e| HostError::Abi(format!("guest memory read failed: {e}")))?;
        Ok(buf)
    }
}

/// Permission implied by an outgoing request envelope (used for the
/// host-side pre-check before the guest even sees the call).
fn request_permission(envelope: &Envelope) -> Option<noter_plugin_api::capability::Permission> {
    match &envelope.body {
        noter_plugin_api::envelope::EnvelopeBody::Request { method, .. } => {
            crate::hostapi::permission_for_method(method)
        }
        _ => None,
    }
}

/// Handler for the plugin -> host import. Always writes a response (or
/// error) envelope into the host reply scratch area of guest memory and
/// returns its address; failures are reported on the wire, never by
/// trapping the guest call.
fn host_import(caller: &mut Caller<'_, PluginCtx>, req_ptr: i32, req_len: i32) -> i32 {
    let reply = host_import_inner(caller, req_ptr, req_len);
    let memory = caller
        .get_export(ABI_MEMORY_EXPORT)
        .and_then(|e| e.into_memory());
    let Some(memory) = memory else {
        return -1;
    };
    let json = match reply.to_json() {
        Ok(json) => json,
        Err(e) => format!(
            r#"{{"v":1,"correlation_id":"-","body":{{"type":"error","code":"internal","message":"{e}"}}}}"#
        ),
    };
    if json.len() > ABI_HOST_RESP_AREA as usize - 4 {
        return -1;
    }
    if memory
        .write(&mut *caller, ABI_HOST_RESP_ADDR as usize, &(json.len() as u32).to_le_bytes())
        .is_err()
    {
        return -1;
    }
    if memory
        .write(&mut *caller, ABI_HOST_RESP_ADDR as usize + 4, json.as_bytes())
        .is_err()
    {
        return -1;
    }
    ABI_HOST_RESP_ADDR as i32
}

fn host_import_inner(
    caller: &mut Caller<'_, PluginCtx>,
    req_ptr: i32,
    req_len: i32,
) -> Envelope {
    if req_ptr < 0 || req_len < 0 || req_len as usize > ABI_MAX_PAYLOAD {
        return Envelope::error("-", "bad_request", "invalid request pointer/length");
    }
    let memory = match caller
        .get_export(ABI_MEMORY_EXPORT)
        .and_then(|e| e.into_memory())
    {
        Some(m) => m,
        None => return Envelope::error("-", "internal", "guest has no memory export"),
    };
    let mut buf = vec![0u8; req_len as usize];
    if memory.read(&mut *caller, req_ptr as usize, &mut buf).is_err() {
        return Envelope::error("-", "bad_request", "request region out of bounds");
    }
    let json = match String::from_utf8(buf) {
        Ok(s) => s,
        Err(_) => return Envelope::error("-", "bad_request", "request is not valid UTF-8"),
    };
    let envelope = match Envelope::from_json(&json) {
        Ok(e) => e,
        Err(e) => return Envelope::error("-", "bad_request", &format!("{e}")),
    };

    let ctx = caller.data().clone();
    dispatch_request(ctx.api.as_ref(), &ctx.name, &ctx.caps, envelope)
}
