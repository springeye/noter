//! Settings page structure (EdgeEver `SettingsPane` parity): the left tab
//! navigation table plus the shared design-language helpers used by the
//! rebuilt settings rows in `lib.rs`. The tabs mirror EdgeEver's section
//! list, keeping only the sections noter actually has data for (no
//! connectors / templates / speech placeholders).

use rune::{Color, IconSource, TextStyle, el, row, text};
use rune_kit::glyphs;

use crate::icons;
use crate::i18n::Tr;
use crate::theme::TokenTable;

/// Tab keys mirroring EdgeEver's `TabKey` subset that noter implements.
pub(crate) mod tab {
    pub(crate) const GENERAL: usize = 0;
    pub(crate) const EDITING: usize = 1;
    pub(crate) const ACCOUNT: usize = 2;
    pub(crate) const AI: usize = 3;
    pub(crate) const PLUGINS: usize = 4;
    pub(crate) const SHORTCUTS: usize = 5;
    pub(crate) const SYSTEM: usize = 6;
}

/// Sync-tab index constant used by the sync chip to jump into the settings
/// page (chip = status indicator + "configure in settings" affordance).
/// Sync entries now live inside the General tab's Data group (EdgeEver puts
/// backup/export under "data", which noter folds into general).
#[cfg_attr(not(desktop), allow(dead_code))]
pub(crate) const TAB_SYNC: usize = tab::GENERAL;

/// One entry of the left navigation (EdgeEver `TabItem`).
pub(crate) struct SettingsTab {
    pub(crate) key: usize,
    pub(crate) icon: fn() -> IconSource,
    /// Label resolver on the copy table.
    pub(crate) label: fn(&'static Tr) -> &'static str,
}

/// EdgeEver tab order (general → editing → … → system), filtered to the
/// sections noter implements. General/reading/editing/data collapse into
/// general + editing; sharing/users/mcp/connectors/speech have no noter
/// counterpart and are omitted (no empty sections).
pub(crate) const TABS: &[SettingsTab] = &[
    SettingsTab { key: tab::GENERAL, icon: sliders_icon, label: |t| t.appearance },
    SettingsTab { key: tab::EDITING, icon: cursor_icon, label: |t| t.editor_sec },
    SettingsTab { key: tab::ACCOUNT, icon: user_icon, label: |t| t.account },
    SettingsTab { key: tab::AI, icon: sparkle_icon, label: |_| "AI" },
    SettingsTab { key: tab::PLUGINS, icon: plug_icon, label: |t| t.plugins_sec },
    SettingsTab { key: tab::SHORTCUTS, icon: keyboard_icon, label: |t| t.shortcuts_sec },
    SettingsTab { key: tab::SYSTEM, icon: info_icon, label: |t| t.about },
];

fn sliders_icon() -> IconSource { icons::sliders::get() }
fn cursor_icon() -> IconSource { IconSource::from(&glyphs::CURSOR_TEXT) }
fn user_icon() -> IconSource { icons::user::get() }
fn sparkle_icon() -> IconSource { IconSource::from(&glyphs::SPARKLE) }
fn plug_icon() -> IconSource { icons::plug::get() }
fn keyboard_icon() -> IconSource { IconSource::from(&glyphs::KEYBOARD) }
fn info_icon() -> IconSource { IconSource::from(&glyphs::INFO) }

// ---------------------------------------------------------------------------
// Shared design language (EdgeEver `settings-ui.ts` + `PreferenceSection`)
// ---------------------------------------------------------------------------

/// Typography of one preference-row title (EdgeEver
/// `SETTINGS_ITEM_TITLE_CLASSNAME`: `text-xs font-normal leading-5
/// text-slate-800` → 12 px, weight 400, 20 px line height).
pub(crate) const ITEM_TITLE: TextStyle = TextStyle::new(12.0, 400.0).lh(20.0);

/// Typography of one preference-row secondary description (EdgeEver
/// `SETTINGS_ITEM_DESCRIPTION_CLASSNAME`: `mt-0.5 text-xs leading-4
/// text-slate-500` → 12 px, weight 400, 16 px line height).
pub(crate) const ITEM_DESC: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);

/// Typography of the pane header (EdgeEver `WORKSPACE_PAGE_TITLE_CLASSNAME`).
pub(crate) const PAGE_TITLE: TextStyle = TextStyle::new(13.0, 600.0);

/// Icon size inside a preference row (EdgeEver `h-4 w-4` = 16 px).
pub(crate) const ROW_ICON_PX: f32 = 16.0;

/// Row metrics (EdgeEver rows: `min-h-16 px-4 py-3` → 64 px minimum,
/// 16 px horizontal, 12 px vertical; left column gap-3 = 12 px, gap-2 = 8 px
/// between the title and its description).
pub(crate) const ROW_MIN_H: f32 = 64.0;
pub(crate) const ROW_PX: f32 = 16.0;
pub(crate) const ROW_PY: f32 = 12.0;
pub(crate) const ROW_ICON_GAP: f32 = 12.0;
pub(crate) const TEXT_GAP: f32 = 2.0;

/// Card radius (EdgeEver `rounded-xl` = 12 px) and hairline width
/// (`divide-y divide-slate-100` + `border border-slate-200`).
pub(crate) const CARD_RADIUS: f32 = 12.0;
pub(crate) const HAIRLINE: f32 = 1.0;

/// Gap between stacked group cards (EdgeEver `grid gap-6` = 24 px) and the
/// gap between a group title and its card (`grid gap-2` = 8 px).
pub(crate) const GROUP_GAP: f32 = 24.0;
pub(crate) const TITLE_GAP: f32 = 8.0;

/// Title (+ optional muted description) column of a preference row. An
/// empty description renders nothing (EdgeEver: the `<p>` simply isn't
/// mounted when there is no copy).
pub(crate) fn row_text(key: &str, title: String, description: Option<String>, tk: &TokenTable) -> rune::El {
    let mut c = rune::col().key(format!("{key}-text")).gap(TEXT_GAP).shrink();
    c = c.child(text(title).key(format!("{key}-title")).font(ITEM_TITLE).color(tk.text));
    if let Some(d) = description {
        c = c.child(text(d).key(format!("{key}-desc")).font(ITEM_DESC).color(tk.text_secondary).wrap());
    }
    c
}

/// One EdgeEver preference row: left icon + (title + optional description)
/// + a right-side control slot. `min-h-16 px-4 py-3`, hover wash; the
/// hairline divider is drawn by the enclosing group card.
pub(crate) fn preference_row(
    key: &str,
    icon: IconSource,
    title: String,
    description: Option<String>,
    control: rune::El,
    tk: &TokenTable,
) -> rune::El {
    preference_row_with_icon_color(key, icon, tk.text_secondary, title, description, control, tk)
}

/// Typography of one explanatory note line (smaller than a row title, on
/// purpose: desktop acceptance 2026-12-24 — explanation text must be
/// visually distinct from interactive entries at a glance).
pub(crate) const NOTE_TEXT: TextStyle = TextStyle::new(11.0, 400.0).lh(15.0);

/// One explanatory note line — deliberately NOT a preference row: no hover
/// wash, no press affordance, a compact min-height, one shared "i" info
/// icon tinted with the secondary text color and note text in the smaller
/// secondary style. Every explanation/info line on the settings page goes
/// through this builder so "this is copy, not a control" reads at a glance
/// (desktop acceptance 2026-12-24: 说明文字应与可操作条目明显区分).
pub(crate) fn note_row(key: &str, label: String, tk: &TokenTable) -> rune::El {
    row()
        .key(format!("{key}-note"))
        .w_full()
        .min_h(28.0)
        .px(ROW_PX)
        .py(7.0)
        .gap(ROW_ICON_GAP)
        .center_y()
        .child(el::icon(IconSource::from(&glyphs::INFO), 14.0).color(tk.text_secondary))
        .child(text(label).key(format!("{key}-note-text"))
            .font(NOTE_TEXT).color(tk.text_secondary).wrap().shrink())
}

/// [`note_row`] with an explicit icon tint (the login-error note tints the
/// info icon with the danger color).
pub(crate) fn note_row_with_icon(
    key: &str,
    icon: IconSource,
    label: String,
    tk: &TokenTable,
) -> rune::El {
    row()
        .key(format!("{key}-note"))
        .w_full()
        .min_h(28.0)
        .px(ROW_PX)
        .py(7.0)
        .gap(ROW_ICON_GAP)
        .center_y()
        .child(el::icon(icon, 14.0).color(tk.text_secondary))
        .child(text(label).key(format!("{key}-note-text"))
            .font(NOTE_TEXT).color(tk.text_secondary).wrap().shrink())
}

/// [`preference_row`] with an explicit icon tint (the accent row tints its
/// palette icon with the currently applied accent so the choice is visible
/// on the row itself).
pub(crate) fn preference_row_with_icon_color(
    key: &str,
    icon: IconSource,
    icon_color: Color,
    title: String,
    description: Option<String>,
    control: rune::El,
    tk: &TokenTable,
) -> rune::El {
    row()
        .key(format!("{key}-row"))
        .w_full()
        .min_h(ROW_MIN_H)
        .px(ROW_PX)
        .py(ROW_PY)
        .gap(16.0)
        .center_y()
        .hover(tk.hover)
        .hover_motion(crate::hover_in(), crate::hover_out())
        .child(
            rune::row()
                .key(format!("{key}-left"))
                .gap(ROW_ICON_GAP)
                .center_y()
                .grow(1.0)
                .shrink()
                .child(el::icon(icon, ROW_ICON_PX).color(icon_color))
                .child(row_text(key, title, description, tk)),
        )
        .child(control)
}

/// The EdgeEver `PreferenceSection`: a muted section title above a
/// `rounded-xl border` card holding the row list, hairline dividers
/// between rows (first row has none, matching `divide-y`).
pub(crate) fn group_card(key: &str, title: String, rows: Vec<rune::El>, tk: &TokenTable) -> rune::El {
    let mut card = rune::col().key(format!("{key}-card")).w_full();
    for (i, r) in rows.into_iter().enumerate() {
        // EdgeEver `divide-y`: every row after the first carries a top
        // hairline ([top, right, bottom, left] side widths).
        card = if i > 0 {
            card.child(r.border_sides([HAIRLINE, 0.0, 0.0, 0.0], tk.border))
        } else {
            card.child(r)
        };
    }
    rune::col()
        .key(key)
        .w_full()
        .gap(TITLE_GAP)
        .child(text(title).key(format!("{key}-title")).font(ITEM_TITLE).color(tk.text_secondary))
        .child(
            rune::col()
                .key(format!("{key}-body"))
                .w_full()
                .radius(CARD_RADIUS)
                .fill(tk.card)
                .border(HAIRLINE, tk.border)
                .clip_rounded(CARD_RADIUS)
                .child(card),
        )
}
