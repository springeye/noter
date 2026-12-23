//! Settings page structure (EdgeEver `SettingsPane` parity): the left tab
//! navigation table. The tabs mirror EdgeEver's section list, keeping only
//! the sections noter actually has data for (no connectors / templates /
//! speech placeholders).

use rune::IconSource;

use crate::icons;
use crate::i18n::Tr;

/// Tab keys mirroring EdgeEver's `TabKey` subset that noter implements.
pub(crate) mod tab {
    pub(crate) const GENERAL: usize = 0;
    pub(crate) const EDITING: usize = 1;
    pub(crate) const SYNC: usize = 2;
    pub(crate) const ACCOUNT: usize = 3;
    pub(crate) const AI: usize = 4;
    pub(crate) const PLUGINS: usize = 5;
    pub(crate) const SHORTCUTS: usize = 6;
    pub(crate) const SYSTEM: usize = 7;
}

/// Sync-tab index constant used by the sync chip to jump into the settings
/// page (chip = status indicator + "configure in settings" affordance).
pub(crate) const TAB_SYNC: usize = tab::SYNC;

/// One entry of the left navigation (EdgeEver `TabItem`).
pub(crate) struct SettingsTab {
    pub(crate) key: usize,
    pub(crate) icon: fn() -> IconSource,
    /// Label resolver on the copy table.
    pub(crate) label: fn(&'static Tr) -> &'static str,
}

/// EdgeEver tab order (general → editing → … → system), filtered to the
/// sections noter implements. General/reading/editing collapse into
/// general + editing; data/sharing/users/advanced/mcp/connectors/speech
/// have no noter counterpart and are omitted (no empty sections).
pub(crate) const TABS: &[SettingsTab] = &[
    SettingsTab { key: tab::GENERAL, icon: sliders_icon, label: |t| t.appearance },
    SettingsTab { key: tab::EDITING, icon: cursor_icon, label: |t| t.editor_sec },
    SettingsTab { key: tab::SYNC, icon: cloud_icon, label: |t| t.sync_sec },
    SettingsTab { key: tab::ACCOUNT, icon: user_icon, label: |t| t.account },
    SettingsTab { key: tab::AI, icon: sparkle_icon, label: |_| "AI" },
    SettingsTab { key: tab::PLUGINS, icon: plug_icon, label: |t| t.plugins_sec },
    SettingsTab { key: tab::SHORTCUTS, icon: keyboard_icon, label: |t| t.shortcuts_sec },
    SettingsTab { key: tab::SYSTEM, icon: info_icon, label: |t| t.about },
];

fn sliders_icon() -> IconSource { icons::sliders::get() }
fn cursor_icon() -> IconSource { IconSource::from(&rune_kit::glyphs::CURSOR_TEXT) }
fn cloud_icon() -> IconSource { icons::cloud::get() }
fn user_icon() -> IconSource { icons::user::get() }
fn sparkle_icon() -> IconSource { IconSource::from(&rune_kit::glyphs::SPARKLE) }
fn plug_icon() -> IconSource { icons::plug::get() }
fn keyboard_icon() -> IconSource { IconSource::from(&rune_kit::glyphs::KEYBOARD) }
fn info_icon() -> IconSource { IconSource::from(&rune_kit::glyphs::INFO) }
