//! noter-plugin-host: wasmtime runtime host for the noter plugin system.
//!
//! Instantiates plugins compiled to WASM and speaks the **noter plugin
//! ABI v1** on top of the [`noter_plugin_api`] envelope protocol.
//!
//! # Noter plugin ABI v1
//!
//! A compliant plugin is a WASM module with these exports:
//!
//! | export | type | required | meaning |
//! |---|---|---|---|
//! | `memory` | memory (≥ 4 pages) | yes | linear memory carrying all buffers |
//! | `host_call` | `(i32, i32) -> i32` | yes | request entry point |
//! | `plugin_api_version` | `i32` global | no | API version the plugin was built against |
//!
//! ## Call flow (host → plugin)
//!
//! 1. The host serializes an [`noter_plugin_api::Envelope`] request to
//!    canonical JSON and writes it to guest memory at address
//!    `ABI_REQ_ADDR` (`0`), length ≤ `ABI_MAX_PAYLOAD`.
//! 2. The host calls `host_call(req_ptr=0, req_len)`. The return value
//!    is a pointer to the guest's reply region, laid out as
//!    `[4-byte LE length][JSON bytes]` (an
//!    [`noter_plugin_api::Envelope`] response or error).
//! 3. The host reads and decodes the reply.
//!
//! ## Call flow (plugin → host)
//!
//! The plugin imports `noter:host/host_call(req_ptr: i32, req_len: i32)
//! -> resp_ptr: i32`. The host reads the request envelope JSON from
//! guest memory at `(req_ptr, req_len)`, capability-checks the method,
//! services it through the [`HostApi`] implementation, and writes the
//! reply envelope (`[4-byte LE length][JSON bytes]`) into the reserved
//! guest scratch area at `ABI_HOST_RESP_ADDR` (`196608`), returning
//! that address.
//!
//! ## Reserved memory layout (ABI v1)
//!
//! | range | owner | purpose |
//! |---|---|---|
//! | `[0, 65536)` | host | request scratch for host → plugin calls |
//! | `[65536, 131072)` | guest | free |
//! | `[131072, 196608)` | guest | reply scratch for host → plugin calls |
//! | `[196608, 262144)` | host | reply scratch for plugin → host imports |
//!
//! Guests must therefore export at least 4 pages of linear memory.
//!
//! ## Versioning
//!
//! - Manifest-level: `PluginManifest::api_version` is validated before
//!   instantiation (first belt).
//! - Instance-level: the optional `plugin_api_version` global is read
//!   right after instantiation; an incompatible value aborts with
//!   [`PluginError::ApiVersionIncompatible`] before any `host_call`
//!   (second belt). A missing global is assumed to be version 1.
//! - Message-level: `Envelope::from_json` rejects unknown protocol
//!   versions (third belt).
//!
//! # Security model
//!
//! - The wasmtime engine is created with default sandboxing: no WASI,
//!   no network, no filesystem, no clock. Plugins can only touch their
//!   own linear memory; everything else must go through host imports,
//!   and every import is capability-checked against the granted
//!   [`noter_plugin_api::CapabilitySet`] (which itself is re-checked
//!   in the dispatcher as defense in depth for `network.fetch`).
//! - Runaway guests are bounded by epoch interruption
//!   ([`WasmtimePlugin::call_with_timeout`]).

pub mod abi;
pub mod error;
pub mod hostapi;
pub mod runtime;

pub use abi::*;
pub use error::HostError;
pub use hostapi::{HostApi, MockHostApi};
pub use runtime::WasmtimePlugin;
