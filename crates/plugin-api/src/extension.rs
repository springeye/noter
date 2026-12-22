//! Extension point definitions a plugin may register with the host.
//!
//! Registration itself is gated by capabilities: panels need
//! [`Permission::UiPanels`], commands need [`Permission::Commands`], and
//! event subscriptions need [`Permission::Events`] (see
//! [`crate::testhost::TestPluginHost`] for the check wiring).

use serde::{Deserialize, Serialize};

/// A command the plugin contributes to the command palette.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandDef {
    /// Namespaced id, e.g. `"demo.insert-template"`. Host prefixes the
    /// plugin name at registration time.
    pub id: String,
    /// Human-readable title shown in the palette.
    pub title: String,
    /// Optional hint string, e.g. `"Ctrl+Shift+K"` (display only; binding
    /// resolution stays host-side).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hotkey_hint: Option<String>,
}

/// Where a panel is docked in the main window layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PanelSlot {
    /// A collapsible panel in the sidebar column.
    #[serde(rename = "sidebar")]
    Sidebar,
    /// A panel replacing (or overlaying) the editor's main area.
    #[serde(rename = "main")]
    Main,
}

/// A UI panel the plugin contributes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelDef {
    /// Namespaced id, e.g. `"demo.outline"`.
    pub id: String,
    /// Human-readable title shown as the panel header.
    pub title: String,
    /// Docking slot.
    pub slot: PanelSlot,
}

/// Host events a plugin may subscribe to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EventSubscription {
    /// Fired when the user triggers a save on the active note.
    #[serde(rename = "save_requested")]
    SaveRequested,
    /// Fired after the active note's content changed.
    #[serde(rename = "note_changed")]
    NoteChanged,
    /// Fired when a sync round completes successfully.
    #[serde(rename = "sync_completed")]
    SyncCompleted,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defs_roundtrip_through_json() {
        let cmd = CommandDef {
            id: "demo.insert-template".into(),
            title: "Insert template".into(),
            hotkey_hint: Some("Ctrl+Shift+K".into()),
        };
        let panel = PanelDef {
            id: "demo.outline".into(),
            title: "Outline".into(),
            slot: PanelSlot::Sidebar,
        };
        // Typed round-trips:
        let s = serde_json::to_string(&cmd).unwrap();
        assert_eq!(serde_json::from_str::<CommandDef>(&s).unwrap(), cmd);
        let s = serde_json::to_string(&panel).unwrap();
        assert_eq!(serde_json::from_str::<PanelDef>(&s).unwrap(), panel);
    }

    #[test]
    fn event_subscription_serialization_names() {
        let s = serde_json::to_string(&EventSubscription::SaveRequested).unwrap();
        assert_eq!(s, r#""save_requested""#);
        for e in [
            EventSubscription::SaveRequested,
            EventSubscription::NoteChanged,
            EventSubscription::SyncCompleted,
        ] {
            let s = serde_json::to_string(&e).unwrap();
            assert_eq!(serde_json::from_str::<EventSubscription>(&s).unwrap(), e);
        }
    }

    #[test]
    fn panel_slot_serialization_names() {
        assert_eq!(
            serde_json::to_string(&PanelSlot::Main).unwrap(),
            r#""main""#
        );
    }
}
