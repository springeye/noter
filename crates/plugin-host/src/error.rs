//! Host-side error type for the WASM runtime layer.
//!
//! [`noter_plugin_api::PluginError`] covers protocol/capability/manifest
//! failures. This crate adds runtime failures that only exist once real
//! WASM execution is involved (traps, ABI violations, timeouts) and wraps
//! the API-level errors unchanged via [`HostError::Api`].

use noter_plugin_api::PluginError;

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    /// A plugin-api level failure (capability denial, envelope protocol
    /// violation, manifest validation, api-version mismatch).
    #[error(transparent)]
    Api(#[from] PluginError),

    /// The guest trapped during a call (OOB memory, division by zero,
    /// unreachable, ...).
    #[error("plugin trap: {0}")]
    Trap(String),

    /// The guest exceeded its epoch deadline.
    #[error("plugin call timed out")]
    Timeout,

    /// The guest violated the noter plugin ABI v1 (missing/undersized
    /// memory, missing export, malformed pointer region, ...).
    #[error("abi violation: {0}")]
    Abi(String),

    /// Loading/compiling the WASM module failed.
    #[error("module load failed: {0}")]
    Module(String),
}

/// Classify a wasmtime call error into a [`HostError`].
pub(crate) fn classify_call_error(err: wasmtime::Error) -> HostError {
    if let Some(trap) = err.downcast_ref::<wasmtime::Trap>() {
        if matches!(*trap, wasmtime::Trap::Interrupt) {
            return HostError::Timeout;
        }
        return HostError::Trap(format!("{trap}"));
    }
    HostError::Trap(format!("{err}"))
}
