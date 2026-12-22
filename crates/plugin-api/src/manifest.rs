//! Declarative plugin manifest and its validation rules.
//!
//! The manifest is the only place a plugin *declares* what it wants; the
//! host grants a [`crate::capability::CapabilitySet`] derived from it.
//! Nothing here executes plugin code.

use serde::{Deserialize, Serialize};

/// Plugin API version this crate implements.
///
/// Bumped on breaking protocol changes. Compatibility requires an exact
/// major match (see [`is_api_version_compatible`]).
pub const API_VERSION: u32 = 1;

/// Returns `true` when a plugin built for `plugin_version` can run on a
/// host providing [`API_VERSION`]. Currently an exact match is required;
/// relax to major-only matching when a second major version exists.
pub fn is_api_version_compatible(plugin_version: u32) -> bool {
    plugin_version == API_VERSION
}

/// Declarative permission list, mirroring [`crate::capability::Permission`].
///
/// Kept as a separate enum so that the manifest wire format can evolve
/// independently of the runtime capability checks.
pub use crate::capability::Permission;

/// Static description of a plugin, loaded before any instantiation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    /// Plugin id, e.g. `"outline-tree"`. Lowercase letters, digits and
    /// hyphens; 2-64 chars; must start with a letter; no leading/trailing
    /// or consecutive hyphens.
    pub name: String,
    /// Plugin's own semantic version string (informational).
    pub version: String,
    /// Plugin API version the plugin was built against.
    pub api_version: u32,
    /// Capabilities the plugin requests. The host grants a subset of these.
    #[serde(default)]
    pub permissions: Vec<Permission>,
    /// Entry point: a bare `.wasm` file name relative to the plugin root.
    pub entry: String,
}

impl PluginManifest {
    /// Validate all declarative rules.
    ///
    /// Order-stable and pure; returns the first violation found.
    pub fn validate(&self) -> Result<(), crate::error::PluginError> {
        validate_name(&self.name)?;
        if self.version.trim().is_empty() {
            return Err(manifest_err("version must not be empty"));
        }
        if !is_api_version_compatible(self.api_version) {
            return Err(crate::error::PluginError::ApiVersionIncompatible {
                plugin_version: self.api_version,
                host_version: API_VERSION,
            });
        }
        validate_entry(&self.entry)?;
        Ok(())
    }
}

fn manifest_err(msg: impl Into<String>) -> crate::error::PluginError {
    crate::error::PluginError::ManifestInvalid(msg.into())
}

/// Name grammar: `^[a-z][a-z0-9]*(-[a-z0-9]+)*$`, 2-64 chars total.
fn validate_name(name: &str) -> Result<(), crate::error::PluginError> {
    if !(2..=64).contains(&name.len()) {
        return Err(manifest_err(format!(
            "name length must be 2-64 chars, got {}",
            name.len()
        )));
    }
    let segments: Vec<&str> = name.split('-').collect();
    for seg in &segments {
        let valid = !seg.is_empty()
            && seg.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && seg
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
        if !valid {
            return Err(manifest_err(format!(
                "name `{name}` must be lowercase alnum segments joined by single hyphens"
            )));
        }
    }
    Ok(())
}

/// Entry must be a bare file name (no directory traversal) ending in
/// `.wasm`.
fn validate_entry(entry: &str) -> Result<(), crate::error::PluginError> {
    let bad = entry.is_empty()
        || !entry.ends_with(".wasm")
        || entry.contains('/')
        || entry.contains('\\')
        || entry.contains("..")
        || entry.starts_with('.');
    if bad {
        return Err(manifest_err(format!(
            "entry `{entry}` must be a bare `.wasm` file name"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(name: &str, entry: &str, api_version: u32) -> PluginManifest {
        PluginManifest {
            name: name.into(),
            version: "0.1.0".into(),
            api_version,
            permissions: vec![],
            entry: entry.into(),
        }
    }

    #[test]
    fn valid_manifest_passes() {
        assert!(manifest("outline-tree", "plugin.wasm", API_VERSION).validate().is_ok());
    }

    #[test]
    fn name_rules_enforced() {
        assert!(manifest("a", "p.wasm", API_VERSION).validate().is_err()); // too short
        assert!(manifest("Bad-Name", "p.wasm", API_VERSION).validate().is_err()); // uppercase
        assert!(manifest("x-", "p.wasm", API_VERSION).validate().is_err()); // empty segment
        assert!(manifest("-x", "p.wasm", API_VERSION).validate().is_err()); // leading hyphen
        assert!(manifest("x--y", "p.wasm", API_VERSION).validate().is_err()); // double hyphen
    }

    #[test]
    fn entry_rules_enforced() {
        assert!(manifest("ok-plugin", "", API_VERSION).validate().is_err());
        assert!(manifest("ok-plugin", "plugin.js", API_VERSION).validate().is_err());
        assert!(manifest("ok-plugin", "../escape.wasm", API_VERSION).validate().is_err());
        assert!(manifest("ok-plugin", "sub/plugin.wasm", API_VERSION).validate().is_err());
        assert!(manifest("ok-plugin", "C:\\evil.wasm", API_VERSION).validate().is_err());
    }

    #[test]
    fn incompatible_api_version_rejected_at_manifest_level() {
        let err = manifest("ok-plugin", "plugin.wasm", API_VERSION + 1)
            .validate()
            .unwrap_err();
        assert!(matches!(
            err,
            crate::error::PluginError::ApiVersionIncompatible { .. }
        ));
    }

    #[test]
    fn manifest_roundtrips_through_json() {
        let m = PluginManifest {
            name: "theme-dark".into(),
            version: "1.2.3".into(),
            api_version: API_VERSION,
            permissions: vec![
                Permission::UiPanels,
                Permission::NetworkProxy,
            ],
            entry: "theme-dark.wasm".into(),
        };
        let json = serde_json::to_string(&m).unwrap();
        let back: PluginManifest = serde_json::from_str(&json).unwrap();
        assert_eq!(m, back);
    }

    #[test]
    fn compatibility_is_exact_match() {
        assert!(is_api_version_compatible(API_VERSION));
        assert!(!is_api_version_compatible(API_VERSION + 1));
        assert!(!is_api_version_compatible(0));
    }
}
