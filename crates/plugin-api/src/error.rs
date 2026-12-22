//! Shared error type for the plugin host boundary.

use crate::capability::Permission;

/// Errors surfaced by the plugin host when talking to (or about) a plugin.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PluginError {
    /// A capability the plugin tried to exercise was not granted.
    /// This is the single funnel for all unauthorized host-entry calls.
    #[error("permission denied: {permission} ({reason})")]
    Denied {
        permission: Permission,
        reason: String,
    },

    /// The manifest failed declarative validation.
    #[error("invalid manifest: {0}")]
    ManifestInvalid(String),

    /// The plugin was built against an incompatible plugin API version.
    #[error("api version incompatible: plugin needs {plugin_version}, host provides {host_version}")]
    ApiVersionIncompatible {
        plugin_version: u32,
        host_version: u32,
    },

    /// An envelope failed to parse or violated the message protocol.
    #[error("envelope error: {0}")]
    Envelope(String),
}
