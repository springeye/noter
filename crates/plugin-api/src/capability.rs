//! Capability model: declared permissions and the granted set.
//!
//! Every host entry point a plugin can call goes through
//! [`CapabilitySet::require`]. An unauthorized call yields
//! [`PluginError::Denied`] — there is no other rejection path for
//! capabilities, so audit only needs one funnel.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::error::PluginError;
use crate::manifest::PluginManifest;

/// A capability a plugin may declare in its manifest and be granted by
/// the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Permission {    /// May register panels (sidebar / main slots).
    #[serde(rename = "ui_panels")]
    UiPanels,
    /// May register commands.
    #[serde(rename = "commands")]
    Commands,
    /// May read note content through the host.
    #[serde(rename = "note_read")]
    NoteRead,
    /// May create/modify/delete note content through the host.
    #[serde(rename = "note_write")]
    NoteWrite,
    /// May subscribe to host events.
    #[serde(rename = "events")]
    Events,
    /// May perform network access — exclusively through the host's
    /// network proxy; direct sockets are impossible inside the sandbox,
    /// but this permission gates the proxy route as well.
    #[serde(rename = "network_proxy")]
    NetworkProxy,
}

impl std::fmt::Display for Permission {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Matches the serde wire names.
        let s = match self {
            Permission::UiPanels => "ui_panels",
            Permission::Commands => "commands",
            Permission::NoteRead => "note_read",
            Permission::NoteWrite => "note_write",
            Permission::Events => "events",
            Permission::NetworkProxy => "network_proxy",
        };
        f.write_str(s)
    }
}

/// The set of permissions actually granted to a plugin by the host.
///
/// Typically derived from the manifest (possibly narrowed by user
/// consent). Held by the host next to each plugin instance.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CapabilitySet {
    granted: HashSet<Permission>,
}

impl CapabilitySet {
    /// Build a set from the manifest's declared permission list.
    ///
    /// This is the default grant policy: grant exactly what the plugin
    /// declares (the user prompt flow narrows it *before* this call).
    pub fn from_manifest(manifest: &PluginManifest) -> Self {
        Self {
            granted: manifest.permissions.iter().copied().collect(),
        }
    }

    /// Build a set from an explicit grant list (used by tests and by a
    /// consent UI that narrows the declaration).
    pub fn from_permissions(perms: impl IntoIterator<Item = Permission>) -> Self {
        Self {
            granted: perms.into_iter().collect(),
        }
    }

    /// Non-mutating check: `true` iff the permission is granted.
    pub fn is_granted(&self, permission: Permission) -> bool {
        self.granted.contains(&permission)
    }

    /// The host-side capability check funnel. Returns `Ok(())` if
    /// granted, otherwise [`PluginError::Denied`] with the permission
    /// that was missing.
    pub fn require(&self, permission: Permission) -> Result<(), PluginError> {
        if self.is_granted(permission) {
            Ok(())
        } else {
            Err(PluginError::Denied {
                permission,
                reason: format!("{permission:?} was not granted to this plugin"),
            })
        }
    }

    /// All granted permissions (unordered).
    pub fn granted(&self) -> impl Iterator<Item = Permission> + '_ {
        self.granted.iter().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_passes_when_granted() {
        let cs = CapabilitySet::from_permissions([Permission::NoteRead]);
        assert!(cs.require(Permission::NoteRead).is_ok());
    }

    #[test]
    fn require_denies_when_not_granted() {
        let cs = CapabilitySet::from_permissions([Permission::NoteRead]);
        let err = cs.require(Permission::NoteWrite).unwrap_err();
        match err {
            PluginError::Denied { permission, .. } => {
                assert_eq!(permission, Permission::NoteWrite)
            }
            other => panic!("expected Denied, got {other:?}"),
        }
    }

    #[test]
    fn empty_set_denies_everything() {
        let cs = CapabilitySet::default();
        for p in [
            Permission::UiPanels,
            Permission::Commands,
            Permission::NoteRead,
            Permission::NoteWrite,
            Permission::Events,
            Permission::NetworkProxy,
        ] {
            assert!(cs.require(p).is_err());
        }
    }

    #[test]
    fn from_manifest_grants_exactly_the_declaration() {
        let m = PluginManifest {
            name: "demo".into(),
            version: "0.1.0".into(),
            api_version: crate::manifest::API_VERSION,
            permissions: vec![Permission::Commands, Permission::Events],
            entry: "demo.wasm".into(),
        };
        let cs = CapabilitySet::from_manifest(&m);
        assert!(cs.is_granted(Permission::Commands));
        assert!(cs.is_granted(Permission::Events));
        assert!(!cs.is_granted(Permission::NoteRead));
        assert!(!cs.is_granted(Permission::NetworkProxy));
    }

    #[test]
    fn permission_serialization_uses_snake_case_names() {
        let json = serde_json::to_string(&Permission::NetworkProxy).unwrap();
        assert_eq!(json, r#""network_proxy""#);
        let back: Permission = serde_json::from_str(&json).unwrap();
        assert_eq!(back, Permission::NetworkProxy);
        // Round-trip every variant.
        for p in [
            Permission::UiPanels,
            Permission::Commands,
            Permission::NoteRead,
            Permission::NoteWrite,
            Permission::Events,
            Permission::NetworkProxy,
        ] {
            let s = serde_json::to_string(&p).unwrap();
            assert_eq!(serde_json::from_str::<Permission>(&s).unwrap(), p);
        }
    }

    #[test]
    fn unknown_permission_name_fails_to_deserialize() {
        assert!(serde_json::from_str::<Permission>(r#""root""#).is_err());
    }
}
