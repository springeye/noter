//! noter app shell: three-pane workspace (sidebar tree / editor / preview) with a
//! top bar switching between Edit / Split / Preview modes.
//!
//! Desktop: the note library is loaded at startup from a local directory
//! (`NOTER_HOME`, falling back to `./notes` next to the executable) through
//! [`noter_storage::DiskBackend`], and edits are written back with an ~800 ms
//! debounce on a background thread. wasm32 has no disk backend: it keeps the
//! static demo library.
//!
//! Mirrors `rune/examples/web-hello`: lib with `start()` (wasm-bindgen start on
//! wasm32), thin `main.rs` bin for desktop. All colors come from
//! [`crate::theme::TokenTable`] (built-in Light/Dark, plus theme packs).

#![forbid(unsafe_code)]

#[cfg(desktop)]
mod ai;
#[cfg(desktop)]
mod plugins;
#[cfg(desktop)]
mod secure_store;
mod i18n;
mod icons;
mod settings;
mod theme;
mod wysiwyg;

use noter_markdown::{Block, Document, Inline, ListItem, extract_tasks, toggle_task_at_line};

use rune::tok::{radius, type_, Family, TextStyle};

// ---------------------------------------------------------------------------
// Paper-workshop heading typography (Batch 4)
//
// Serif contrast for title-layer text: the note-list card titles, the editor
// pane header, and the large empty-state headings render in a serif family
// while body/UI text stays on the default sans slot.
//
// `Family::Named` accepts a comma-separated CSS family list tried in order
// before the sans-slot fallback (rune-core/src/tok.rs). DirectWrite exposes
// installed families by their en-US name first
// (rune-text-fonts/src/fonts/system_fonts/direct_write.rs
// `localized_family_name`), so the Windows serif fallback uses "SimSun"
// (NSimSun's public name) rather than the localized name. Source Han Serif /
// Noto Serif CJK are tried first when installed; "Georgia" covers Latin-only
// titles on systems without a CJK serif.
// ---------------------------------------------------------------------------

/// CSS family list for heading-layer text (see the module comment above).
pub(crate) const FAMILY_HEADING: &str =
    "Source Han Serif SC, Noto Serif CJK SC, SimSun, Georgia, serif";

/// Base sans `TextStyle` re-faced with the heading serif family.
pub(crate) const fn heading(style: TextStyle) -> TextStyle {
    style.family(Family::Named(FAMILY_HEADING))
}
// Native pop-up menus are a macOS/Windows shell capability; wasm keeps the
// centered modal fallback, so the menu types are desktop-only imports.
#[cfg(desktop)]
#[cfg(desktop)]
use rune::{PopupItem, PopupMenu, PopupMenuStyle, popup_menu_supported};
use rune::{
    Anim, AppSpec, Color, Curve, Cx, Drag, Easing, El, IconSource, Key, KeyEvent,
    Phase, PointerPress, ScrollSpec, Span, TextEdit, Transition, Tx, col, el, row, text, text_input,
};
#[cfg(desktop)]
use rune::LoopSpec;
use crate::theme::TokenTable;

// ---------------------------------------------------------------------------
// Motion constants (the EdgeEver `lib/motion.ts` table, spec §6). Every
// hover/press/presence curve in the UI goes through these named values:
// durations sit in the 150–200 ms window, exits use the soft out-curve.
// Rune's motion pipeline applies Reduce Motion automatically (timed curves
// are shortened/crossfaded at the token layer), so no app-side gate is
// needed.
// ---------------------------------------------------------------------------

/// The spec's shared out-curve: `cubic-bezier(0.22, 1, 0.36, 1)`
/// (motion.ts `contentEnter` easing).
const MOTION_EASE_OUT_SOFT: Easing = Easing::cubic(0.22, 1.0, 0.36, 1.0);

/// Hover / arrow-rotation enter: 150 ms (motion.ts `contentEnter`).
const MOTION_HOVER_ENTER_MS: u64 = 150;
/// Pane / presence enter: 180 ms (motion.ts `paneEnter`).
const MOTION_PANE_ENTER_MS: u64 = 180;
/// Shared hover-exit / transition duration: 200 ms (Tailwind `duration-200`).
const MOTION_TRANSITION_MS: u64 = 200;
/// Presence exit: 150 ms.
const MOTION_EXIT_MS: u64 = 150;
/// Hover / drag auto-expand and long-press delay: 520 ms
/// (EdgeEver `NOTEBOOK_DRAG_EXPAND_DELAY_MS`, spec §3/§6).
const MOTION_HOVER_EXPAND_MS: u64 = 520;

/// Milliseconds → tween seconds (`Curve::tween` takes seconds).
const fn secs(ms: u64) -> f32 {
    ms as f32 / 1000.0
}

/// Hover-enter curve (fast soft ease-out, motion.ts easing).
fn hover_in() -> Anim {
    Curve::tween(secs(MOTION_HOVER_ENTER_MS), MOTION_EASE_OUT_SOFT).into()
}

/// Hover-exit curve (the shared 200 ms transition, soft ease-out).
fn hover_out() -> Anim {
    Curve::tween(secs(MOTION_TRANSITION_MS), MOTION_EASE_OUT_SOFT).into()
}

/// Shared hover fill for row-like controls (tree rows, note cards, outline
/// rows, todo rows, group rows): the theme's neutral hover wash (EdgeEver
/// `--workspace-hover`, batch A), no longer an accent derivation — brand
/// green is reserved for the "New note" primary button. Works on both
/// built-in themes; hover only changes the row fill, never the text color,
/// so WCAG text contrast is unchanged.
fn row_hover(tk: TokenTable) -> Color {
    tk.hover
}

/// Presence enter curve (panel/menu appearance, motion.ts `paneEnter`).
fn enter_in() -> Anim {
    Curve::tween(secs(MOTION_PANE_ENTER_MS), MOTION_EASE_OUT_SOFT).into()
}

/// Presence exit curve (panel/menu dismissal).
fn exit_out() -> Anim {
    Curve::tween(secs(MOTION_EXIT_MS), Easing::EASE_IN).into()
}

#[cfg(desktop)]
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(desktop)]
use std::sync::{Arc, Mutex};
#[cfg(desktop)]
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
#[cfg(desktop)]
use futures_util::StreamExt as _;
#[cfg(desktop)]
use noter_storage::StorageBackend;
#[cfg(desktop)]
use noter_sync_client::SyncClient;
#[cfg(desktop)]
use noter_sync_executor::{SyncExecutor, SyncReport};

/// Which panes are visible: editor only / editor + preview / preview only.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Edit,
    Split,
    Preview,
}

impl Mode {
    fn next(self) -> Mode {
        match self {
            Mode::Edit => Mode::Split,
            Mode::Split => Mode::Preview,
            Mode::Preview => Mode::Edit,
        }
    }
}

// ---------------------------------------------------------------------------
// Window-level keyboard shortcuts (single source of truth).
//
// Bound through `App::on_key_capture` (capture phase, before any focused
// control), so they work while the editor or a text field has focus. The
// handler only takes `Key::Command(c)` chords — produced only with the
// platform's primary modifier (Ctrl off macOS, ⌘ on macOS) — so plain typing
// and unmodified editing keys are never intercepted.
// ---------------------------------------------------------------------------

/// 0-based index of the line holding byte offset `at` (clamped to the last
/// line). Shared by the Ctrl+L task toggle.
fn focus_line(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].matches('\n').count()
}

/// Ctrl+L core: the caret's line index (1-based, matching
/// `toggle_task_at_line`) when that line is a task item (reuses
/// `toggle_task_at_line`; a non-task line toggles to itself, which we treat
/// as "not a task line"). `None` lets the key fall through to the focused
/// control. Pure so it is unit-testable without a full `State`.
fn caret_task_line(text: &str, focus: usize) -> Option<usize> {
    let line = focus_line(text, focus) + 1;
    let toggled = toggle_task_at_line(text, line);
    (toggled != text).then_some(line)
}

/// One row of the shortcut table. `label`/`action` also render the settings
/// page's Shortcuts section; `bound` distinguishes live bindings from the
/// ones planned but not yet wired (listed in the table for visibility).
struct ShortcutDef {
    label: &'static str,
    /// Whether the chord is live (false = planned, rendered as such).
    /// Action descriptions are translated at render time via the i18n
    /// table (matched on `label`).
    bound: bool,
}

/// Wake key for the drag-hover auto-expand timer (spec §3: 520 ms). Armed
/// on payload-hover enter, replaced on re-enter, cancelled on leave/drop;
/// the poll hook performs the actual expansion (desktop — `spec.poll` is
/// only wired there; web keeps the plain-hover expand, which is timer-free).
const HOVER_EXPAND_WAKE: rune::WakeKey = rune::WakeKey::new(0x4E_07_1C);

const SHORTCUTS: &[ShortcutDef] = &[
    ShortcutDef { label: "Ctrl+S", bound: true },
    ShortcutDef { label: "Ctrl+N", bound: true },
    ShortcutDef { label: "Ctrl+Shift+N", bound: true },
    ShortcutDef { label: "Ctrl+F", bound: true },
    ShortcutDef { label: "Ctrl+E", bound: true },
    ShortcutDef { label: "Ctrl+T", bound: true },
    ShortcutDef { label: "Ctrl+,", bound: true },
    ShortcutDef { label: "Ctrl+L", bound: true },
    ShortcutDef { label: "Ctrl+K", bound: true },
    ShortcutDef { label: "Ctrl+B", bound: true },
    ShortcutDef { label: "Ctrl+I", bound: true },
    ShortcutDef { label: "Ctrl+\\", bound: true },
];

/// Capture-phase window shortcut dispatch. Returns true only for chords it
/// handled, leaving every other key (all typing, arrows, plain Enter, ...)
/// to the focused control as if the handler were absent.
fn handle_shortcut(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.is_command('s') {
        s.flush_pending_save();
        return true;
    }
    if ev.is_command('n') {
        if ev.mods.shift {
            // Ctrl+Shift+N: new directory in the current scope (EdgeEver
            // `createNotebook`).
            s.begin_new_dir(s.current_dir().unwrap_or_default());
        } else {
            s.create_note_in(s.current_dir());
        }
        return true;
    }
    if ev.is_command('f') {
        // Ctrl+F: focus the sidebar's notebook filter box (EdgeEver
        // `focusSearch`). The input is keyed `search-tree-input`; focusing
        // is deferred until the element is on screen, and is a no-op while
        // the sidebar is collapsed to the rail.
        tx.focus("search-tree-input", false);
        return true;
    }
    if ev.is_command('b') {
        // Ctrl+B: toggle the `**` bold wrapper on the selection (same path
        // as the toolbar button; rune's TextEdit has no built-in Ctrl+B).
        if s.selected.is_some() {
            let ph = s.t().tb_text;
            toggle_wrap_marker(s.editor_lens(), "**", ph);
            return true;
        }
        return false;
    }
    if ev.is_command('i') {
        // Ctrl+I: toggle the `*` italic wrapper (rune's TextEdit has no
        // built-in Ctrl+I).
        if s.selected.is_some() {
            let ph = s.t().tb_text;
            toggle_wrap_marker(s.editor_lens(), "*", ph);
            return true;
        }
        return false;
    }
    if ev.is_command('\\') {
        // Ctrl+\: collapse / expand the sidebar (EdgeEver `toggleSidebar`).
        s.toggle_sidebar_collapsed();
        return true;
    }
    if ev.is_command('e') {
        s.cycle_mode();
        return true;
    }
    if ev.is_command('t') {
        s.todo_view = !s.todo_view;
        s.settings_open = false;
        return true;
    }
    if ev.is_command(',') {
        s.settings_open = !s.settings_open;
        s.todo_view = false;
        return true;
    }
    if ev.is_command('l') {
        return s.toggle_task_at_caret();
    }
    if ev.is_command('k') {
        // Toggle the path-search panel; a fresh open resets the query and
        // the highlighted result.
        s.search_open = !s.search_open;
        if s.search_open {
            s.search_edit = TextEdit::new(String::new());
            s.search_sel = 0;
        }
        return true;
    }
    // Layered Escape: close the topmost open surface first — rename overlay
    // → Ctrl+K panel → context menu → plugins menu → connection panel → AI
    // panel → Tasks view → Settings page. Everything below the closed layer
    // stays open for the next press.
    if ev.key == Key::Escape {
        if s.mkdir.is_some() {
            s.mkdir = None;
            return true;
        }
        if s.rename.is_some() {
            s.rename = None;
            return true;
        }
        if s.search_open {
            s.search_open = false;
            return true;
        }
        if s.ctx.is_some() {
            s.ctx = None;
            return true;
        }
        #[cfg(desktop)]
        {
            if s.plugins_menu_open {
                s.plugins_menu_open = false;
                return true;
            }
            if s.sync_panel {
                s.sync_panel = false;
                return true;
            }
            if s.ai.open {
                crate::ai::close_ai(s);
                return true;
            }
        }
        if s.settings_open {
            s.settings_open = false;
            return true;
        }
        if s.todo_view {
            s.todo_view = false;
            return true;
        }
        return false;
    }
    // While the rename overlay is open, its modal takes typing (autofocus
    // field); the capture phase routes only Enter (confirm) — Esc is
    // handled by the ladder above.
    if s.mkdir.is_some() {
        if ev.key == Key::Enter {
            s.mkdir_confirm();
            return true;
        }
    }
    if s.rename.is_some() {
        if ev.key == Key::Enter {
            s.rename_confirm();
            return true;
        }
    }
    // While the search panel is open, its modal takes typing (autofocus
    // field); the capture phase routes only the navigation keys here.
    if s.search_open {
        match ev.key {
            Key::Enter => {
                s.open_search_selection();
                return true;
            }
            Key::Up => {
                s.search_sel = s.search_sel.saturating_sub(1);
                return true;
            }
            Key::Down => {
                let last = s.search_matches().len().saturating_sub(1);
                s.search_sel = (s.search_sel + 1).min(last);
                return true;
            }
            _ => {}
        }
    }
    false
}

/// One row in the sidebar tree: the "All notes" root, directory nodes
/// (derived from note-path prefixes; `ghost` rows are pending empty
/// directories that materialize with their first note) and the `.trash`
/// pseudo-entry. Notes never appear as tree rows (EdgeEver convention:
/// the middle column lists them).
struct TreeRow {
    key: String,
    label: String,
    /// Kept for the tree tests (depth assertions); the `Tree` widget
    /// derives indentation from the model itself.
    #[cfg_attr(not(test), allow(dead_code))]
    depth: f32,
    /// The "All notes" virtual root (key ""). A click clears the list scope.
    all: bool,
    /// Pending empty directory: rendered weakly until its first note lands.
    ghost: bool,
    /// Direct-child note count (the root counts every note).
    count: u32,
    /// Renders muted style (the `.trash` node).
    trash: bool,
    /// Has subdirectories (drives the ▾/▸ collapse glyph; leaf
    /// directories get an empty spacer instead so labels stay aligned).
    has_children: bool,
}

/// Per-node payload of the sidebar `TreeModel` (rune-kit `Tree`): what the
/// row builder needs to draw a row and what the handlers need to map a
/// model id back to app state. The model id itself is the directory path
/// (or the `::all` / `.trash` pseudo-ids).
#[derive(Clone)]
struct TreeData {
    /// Last path segment; the root resolves it to the localized label in
    /// the row builder (the model is i18n-free).
    label: String,
    /// The "All notes" virtual root (a click clears the list scope).
    all: bool,
    /// The `.trash` pseudo-entry (muted, no folder icon).
    trash: bool,
    /// Pending empty directory: dimmed label + placeholder affordances.
    ghost: bool,
    /// Direct-child note count (the trailing badge; the root counts every
    /// note — patched in by the row builder from the tree rows).
    count: u32,
}

/// Model id of the "All notes" virtual root (an empty string is not a
/// usable `TreeModel` id).
const ALL_KEY: &str = "::all";

/// Build the tree rows for a sorted list of note paths: the "All notes"
/// root, one row per directory (sorted so parents precede children), ghost
/// rows for pending empty directories, then the `.trash` pseudo-entry.
/// Files are never rows.
fn build_tree(paths: &[String], pending: &[String]) -> Vec<TreeRow> {
    let mut dirs: Vec<String> = Vec::new();
    for path in paths {
        let segs: Vec<&str> = path.split('/').collect();
        for d in 1..segs.len() {
            let dir = segs[..d].join("/");
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    for p in pending {
        if !dirs.contains(p) {
            dirs.push(p.clone());
        }
    }
    // A parent path always sorts before its children ("a" < "a/b").
    dirs.sort();
    let mut rows = vec![TreeRow {
        key: String::new(),
        label: String::new(),
        depth: 0.0,
        all: true,
        ghost: false,
        count: paths.len() as u32,
        trash: false,
        has_children: false,
    }];
    for dir in &dirs {
        let prefix = format!("{dir}/");
        // Ghost when no note lives under the prefix: the directory is a
        // pending placeholder that has not materialized on disk.
        let ghost = !paths.iter().any(|p| p.starts_with(&prefix));
        rows.push(TreeRow {
            key: dir.clone(),
            label: dir.rsplit('/').next().unwrap_or(dir).to_owned(),
            depth: (dir.split('/').count() - 1) as f32,
            all: false,
            ghost,
            count: paths
                .iter()
                .filter(|p| parent_dir(p).as_deref() == Some(dir.as_str()))
                .count() as u32,
            trash: false,
            // A strict descendant directory ("a/b" under "a") makes this
            // row collapsible.
            has_children: dirs
                .iter()
                .any(|d| d.len() > prefix.len() && d.starts_with(&prefix)),
        });
    }
    rows.push(TreeRow {
        key: String::from(".trash"),
        label: String::from(".trash"),
        depth: 0.0,
        all: false,
        ghost: false,
        count: 0,
        trash: true,
        has_children: false,
    });
    rows
}

// Note list column (EdgeEver-style middle pane): pure helpers.
// ---------------------------------------------------------------------------

/// Parent directory of a note path (`None` for top-level files).
fn parent_dir(path: &str) -> Option<String> {
    let cut = path.rfind('/')?;
    Some(path[..cut].to_string())
}

/// Target path of moving `note_path` into `dst_dir` ("" = root). `None` when
/// the move is meaningless: no file name, or the note is already there.
fn move_note_target(note_path: &str, dst_dir: &str) -> Option<String> {
    let name = note_path.rsplit('/').next()?;
    if name.is_empty() {
        return None;
    }
    let target = if dst_dir.is_empty() {
        String::from(name)
    } else {
        format!("{dst_dir}/{name}")
    };
    if target == note_path {
        None
    } else {
        Some(target)
    }
}

/// Display title of a note: the first H1 heading's plain text, falling back
/// to the file-name stem.
fn note_title(path: &str, text: &str) -> String {
    let doc = noter_markdown::parse_document_tree(text);
    for b in &doc.blocks {
        if let Block::Heading { level: 1, inlines } = b {
            let t = inline_text(inlines);
            if !t.trim().is_empty() {
                return t;
            }
        }
    }
    let stem = path.rsplit('/').next().unwrap_or(path);
    stem.strip_suffix(".md").unwrap_or(stem).to_string()
}

/// First non-empty, non-heading paragraph line, flattened to plain text
/// (the card's one-line summary).
fn note_summary(text: &str) -> String {
    let doc = noter_markdown::parse_document_tree(text);
    for b in &doc.blocks {
        if let Block::Paragraph { inlines } = b {
            let t = inline_text(inlines);
            let t = t.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
    }
    String::new()
}

/// H1-H3 headings of a document as (level, plain-text) pairs, in document
/// order. Recurses into block quotes and list items so nested headings are
/// not lost.
fn headings_of(blocks: &[Block]) -> Vec<(u8, String)> {
    let mut out = Vec::new();
    fn walk(blocks: &[Block], out: &mut Vec<(u8, String)>) {
        for b in blocks {
            match b {
                Block::Heading { level, inlines } => {
                    if *level <= 3 {
                        let t = inline_text(inlines);
                        if !t.trim().is_empty() {
                            out.push((*level, t));
                        }
                    }
                }
                Block::BlockQuote { blocks } => walk(blocks, out),
                Block::List { items, .. } => {
                    for item in items {
                        walk(&item.blocks, out);
                    }
                }
                _ => {}
            }
        }
    }
    walk(blocks, &mut out);
    out
}

/// Sort key of the note list column.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ListSort {
    Title,
    Updated,
}

/// A right-click menu target. `Dir`/`GhostDir` are tree rows, `Card` is a
/// note list card, `TrashItem` a soft-deleted path.
#[derive(Clone, PartialEq, Eq)]
enum Ctx {
    /// The "All notes" virtual root (scope above every notebook).
    Root,
    Dir(String),
    /// Pending empty directory (no backing notes yet).
    GhostDir(String),
    Card(String),
    /// wasm fallback: the "Move to notebook…" picker for `Card(path)`,
    /// listing every directory (the desktop popup shows this as a submenu).
    MovePicker(String),
    TrashItem(String),
}

/// In-app tree drag payload: the directory being dragged (EdgeEver
/// notebook-move analog; a drop rewrites the note-path prefix).
#[derive(Clone, Debug, PartialEq, Eq)]
struct TreeDrag {
    path: String,
}

/// The note-list drag payload: the note being dragged onto a tree row (a
/// drop moves the note into that notebook, or the "All notes" root).
#[derive(Clone, Debug, PartialEq, Eq)]
struct NoteDrag {
    path: String,
}

/// The context-menu target of a tree row id (shared by the right press,
/// the hover ⋯ button and the drag/drop predicates; free function so the
/// state-borrowing tree builder closures can call it).
fn tree_ctx_target(s: &State, id: &str) -> (Ctx, String) {
    let target = if id == ALL_KEY {
        Ctx::Root
    } else if s.pending_dirs.iter().any(|d| d == id) {
        Ctx::GhostDir(id.to_string())
    } else {
        Ctx::Dir(id.to_string())
    };
    (target, id.to_string())
}

/// The rename overlay: the path being renamed plus its input field. `is_dir`
/// targets a directory prefix rename (tree folder rows).
struct RenameData {
    old: String,
    edit: TextEdit,
    is_dir: bool,
}

/// Filter applied to the aggregated todo view.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TaskFilter {
    All,
    Open,
    Done,
}

impl TaskFilter {
    // Filter pill labels are looked up in the i18n table at render time
    // (see `todo_pane`); no `label` accessor is needed.
}

/// One note of the library. The editable state lives in the note itself, so
/// typing in the editor updates the aggregated todo view in real time.
struct NoteDoc {
    path: String,
    text: TextEdit,
}

/// A remote change touching an open note. `conflict_copy` is `Some` when the
/// executor kept the local version and materialized the server copy as a
/// numbered conflict file (the banner then names that copy instead of
/// offering a plain reload of diverging content).
#[cfg(desktop)]
struct RemoteBanner {
    path: String,
    conflict_copy: Option<String>,
}

/// Demo library used on wasm and as the desktop fallback (backend unusable or
/// empty-without-seed). Same content as the previous static phase.
const NOTE_PATHS: &[&str] = &[
    "Work Notes/Project Plan.md",
    "Work Notes/Meeting Notes.md",
    "Work Notes/Random Thoughts.md",
    "Work Notes/Subfolder/Research Notes.md",
];

const TODO_NOTES: &[&str] = &[
    "# Project Plan

Phase plan for noter's three-pane main interface.

## Todo

- [x] Build the app shell (Rune) #infra
- [x] Static tree nodes #ui
- [ ] Wire the editor to the sync engine #sync
- [ ] Rich preview typography #ui

> Phase artifact; styles inlined for now, design-system tokens later.
",
    "# Meeting Notes

Weekly meeting conclusions and follow-ups.

## Action Items

- [ ] Write up the sync conflict policy #sync
- [x] Confirm the M1 scope (three panes + Todo) #plan
- [ ] Invite review of the preview typography #ui

Meeting adjourned.
",
    "# Random Thoughts

Fleeting ideas, to be organized.

- [ ] Make the #tag filter clickable-badge filtering #idea #ui
- [ ] Try keyboard shortcuts #idea
",
    "# Research Notes

Research conclusions from the subfolder.

## Conclusions

- [x] Rune layout model verified #infra #done
- [ ] Compare comrak vs pulldown-cmark performance #idea
",
];

fn demo_notes() -> Vec<NoteDoc> {
    TODO_NOTES.iter().enumerate()
        .map(|(i, md)| NoteDoc { path: NOTE_PATHS[i].to_string(), text: TextEdit::new(*md) })
        .collect()
}

/// Sample notes seeded into a fresh (empty) note home on desktop.
#[cfg_attr(not(desktop), allow(dead_code))]
const WELCOME_MD: &str = "# Welcome

This is noter's local note library; all files live in the notes directory.

- Edit directly; content auto-saves about 0.8 s after you stop typing
- Click any note in the tree on the left to open it
";

#[cfg_attr(not(desktop), allow(dead_code))]
const TASKS_MD: &str = "# Todo Examples

The tasks view aggregates the - [ ] todos from every note.

- [ ] Open Welcome on the left to see the preview #ui
- [ ] Turn this example into your own checklist #idea
- [x] Finish the first launch #done
";

struct State {
    /// `None` = workspace (three-pane), `Some(_)` = aggregated todo view.
    todo_view: bool,
    mode: Mode,
    selected: Option<String>,
    /// Spare edit state used when nothing is selected (keeps the lens total).
    scratch: TextEdit,
    notes: Vec<NoteDoc>,
    tree: Vec<TreeRow>,
    filter: TaskFilter,
    /// Trash section expanded? (wasm demo keeps it collapsed: no backend.)
    #[cfg_attr(not(desktop), allow(dead_code))]
    trash_open: bool,
    /// Cached soft-deleted paths while the trash section is expanded.
    #[cfg_attr(not(desktop), allow(dead_code))]
    trash_items: Vec<String>,
    /// Two-step confirm state for "Empty trash": first press arms it.
    #[cfg_attr(not(desktop), allow(dead_code))]
    trash_confirm_empty: bool,
    /// Note list column scope: `None` = all notes, `Some(dir)` = notes under
    /// that directory, `Some(".trash")` = the trash listing (desktop).
    list_dir: Option<String>,
    /// Note list sort key + direction (the same pill flips the direction).
    list_sort: ListSort,
    list_sort_desc: bool,
    /// Sidebar tree expansion per directory path (missing entry = expanded;
    /// default is everything expanded). Keyed by full directory path.
    tree_expanded: std::collections::HashMap<String, bool>,
    /// Sidebar tree model backing the rune-kit `Tree` widget; rebuilt from
    /// the same derivation as [`State::tree`] (see `rebuild_tree`).
    tree_model: rune_kit::TreeModel<TreeData>,
    /// "New note ▾" dropdown open? (new note / new root directory).
    new_menu_open: bool,
    /// Open right-click menu target, if any.
    ctx: Option<Ctx>,
    /// Open rename overlay (path + input), if any.
    rename: Option<RenameData>,
    /// Pending empty directories (paths) shown as ghost tree rows until
    /// their first note materializes them on disk; persisted in Settings.
    pending_dirs: Vec<String>,
    /// New-subdirectory overlay: parent directory + name input, if any.
    mkdir: Option<(String, TextEdit)>,
    /// Right-press "delete directory" two-step confirm armed?
    dir_del_arm: bool,
    /// Right-press "delete note" (card context menu) two-step confirm armed?
    card_del_arm: bool,
    /// Trash context menu "delete permanently" two-step confirm armed for
    /// this path? (Anchored re-open pattern, same as the other arms.)
    trash_del_arm: Option<String>,
    /// Tree row id currently hovered by an in-app directory drag (drives
    /// the drop-target ring; cleared on leave/drop).
    drag_over: Option<String>,
    /// Monotonic clock (`Tx::clock`) when `drag_over` was armed; the poll
    /// hook expands the row once `MOTION_HOVER_EXPAND_MS` (520 ms) elapsed.
    /// Cleared together with `drag_over` on leave/drop.
    drag_over_at: Option<f64>,
    /// Resolved dark-appearance flag, refreshed each frame from the same
    /// theme resolution the view uses. Drives native pop-up menu styling
    /// (menu requests can fire from event handlers where no `tk` is at hand).
    /// A `Cell` because the view builder only holds `&State`.
    dark: std::cell::Cell<bool>,
    /// Outline rail visible? (collapsible)
    outline_open: bool,
    /// Outline row the user last clicked (highlight only; see the outline
    /// pane's notes on rune's lack of an app-level scroll-to API).
    outline_sel: Option<usize>,
    /// Cached file mtimes (unix secs) per note path, refreshed on library
    /// changes; drives the "Updated" sort and the card timestamps.
    mtimes: Vec<(String, u64)>,
    /// Desktop: shared debounced-save core (`None` on wasm / demo fallback).
    #[cfg(desktop)]
    save: Option<Arc<Mutex<SaveCore>>>,
    /// Desktop: sync wiring (client + background threads + shared UI state).
    #[cfg(desktop)]
    sync: Option<Arc<SyncHandles>>,
    /// Desktop: connection panel visibility.
    #[cfg(desktop)]
    sync_panel: bool,
    #[cfg(desktop)]
    sync_server: TextEdit,
    #[cfg(desktop)]
    sync_email: TextEdit,
    #[cfg(desktop)]
    sync_pass: TextEdit,
    /// Settings page visibility (fills the main area).
    settings_open: bool,
    /// Settings page active section (EdgeEver's left tab navigation); the
    /// index indexes SETTINGS_TABS.
    settings_tab: usize,
    /// Ctrl+K path-search panel: visibility, query text and the highlighted
    /// result index into [`State::search_matches`].
    search_open: bool,
    search_edit: TextEdit,
    search_sel: usize,
    /// Live sidebar tree filter (the notebook search box): case-insensitive
    /// substring on the tree labels; an empty query shows everything.
    tree_filter: TextEdit,
    /// Live list column filter: case-insensitive substring on note titles.
    list_filter: TextEdit,
    /// Desktop AI chat panel (M1: desktop only; wasm keeps the demo).
    #[cfg(desktop)]
    ai: crate::ai::AiPanel,
    /// Desktop plugin registry (M2: wasmtime host, shared with the
    /// sync/save event hooks).
    #[cfg(desktop)]
    plugins: crate::plugins::SharedPlugins,
    /// Desktop: top-bar "Plugins" dropdown visibility.
    #[cfg(desktop)]
    plugins_menu_open: bool,
    /// Desktop: current toast text + the instant it was shown.
    #[cfg(desktop)]
    toast_text: Option<String>,
    #[cfg(desktop)]
    toast_at: Option<Instant>,
    /// Desktop: banners for remote changes touching open notes.
    #[cfg(desktop)]
    remote_banners: Vec<RemoteBanner>,
    /// Desktop: paths dismissed until the next manual sync.
    #[cfg(desktop)]
    remote_dismissed: Vec<String>,
    /// User preferences (json file on desktop, defaults on wasm).
    theme_packs: Vec<crate::theme::ThemePack>,
    settings: Settings,
    /// Phase 2: memoized editor decoration scan (see `wysiwyg::Cache`).
    wysiwyg_cache: std::cell::RefCell<wysiwyg::Cache>,
    /// AI section form fields (in-memory; persisted only on "Save").
    ai_base_edit: TextEdit,
    ai_model_edit: TextEdit,
    ai_key_edit: TextEdit,
    /// Pane-geometry persistence lives in `settings` (sidebar_width /
    /// list_width / sidebar_collapsed); see `crate::geometry`.
    #[cfg_attr(not(desktop), allow(dead_code))]
    #[cfg(not(desktop))]
    save: (),
}

// ---------------------------------------------------------------------------
// Desktop persistence: load + debounced write-back through DiskBackend.
// ---------------------------------------------------------------------------

#[cfg(desktop)]
const DEBOUNCE: Duration = Duration::from_millis(800);

/// Default sync server root pre-filled in the connection panel.
#[cfg(desktop)]
const DEFAULT_SERVER: &str = "http://127.0.0.1:18080";

/// One pending (not yet flushed) note write.
#[cfg(desktop)]
struct Pending {
    path: String,
    text: String,
    at: Instant,
}

/// Shared between the UI thread and the writer thread. The UI side snapshots
/// the focused editor whenever its [`TextEdit::content_revision`] moved (the
/// `on_edit` lens is a getter and may run before an edit lands, so the
/// revision diff — checked in the lens and again every view build — captures
/// the real trailing content ~800 ms after typing stops).
#[cfg(desktop)]
struct SaveCore {
    backend: Arc<noter_storage::DiskBackend>,
    rt: Arc<tokio::runtime::Runtime>,
    /// Last editor revision observed for the currently open note.
    last_rev: u64,
    pending: Option<Pending>,
    /// Sync HTTP client; clones share the bearer token. Fresh (no token)
    /// until the first successful login.
    client: SyncClient,
    /// Server root the current client was built for.
    base_url: String,
    /// True while a sync round is in flight: the writer thread pauses
    /// flushing so the executor scans a quiescent tree.
    sync_busy: bool,
    /// Debounce window for note write-backs (default [`DEBOUNCE`]; the
    /// settings page's autosave interval writes here live).
    debounce: Duration,
    /// Edit-session id for the lock protocol: sent with acquire/heartbeat/
    /// release and stamped onto push entries (the holder's push claims its
    /// lock). Generated once per app run.
    session_id: String,
}

#[cfg(desktop)]
impl SaveCore {
    /// Diff the editor revision and snapshot a pending write when it moved.
    /// Called from the `on_edit` lens and from every view build.
    fn observe(&mut self, path: Option<&str>, editor: &TextEdit) {
        let rev = editor.content_revision();
        if rev == self.last_rev {
            return;
        }
        self.last_rev = rev;
        let Some(path) = path else { return };
        self.pending = Some(Pending {
            path: path.to_string(),
            text: editor.text.clone(),
            at: Instant::now(),
        });
    }

    /// After switching notes (fresh `TextEdit`), re-baseline the revision so
    /// opening a note never schedules a redundant write of unchanged content.
    fn resync(&mut self, editor: &TextEdit) {
        self.last_rev = editor.content_revision();
    }
}

/// `NOTER_HOME` if set (non-empty), else `./notes` beside the executable.
#[cfg(desktop)]
fn noter_home() -> std::path::PathBuf {
    if let Ok(home) = std::env::var("NOTER_HOME") {
        if !home.trim().is_empty() {
            return std::path::PathBuf::from(home);
        }
    }
    let mut dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    dir.push("notes");
    dir
}

/// Spawn the writer thread: flush a pending note ~800 ms after its last edit.
#[cfg(desktop)]
fn spawn_writer(core: &Arc<Mutex<SaveCore>>) {
    let core = Arc::clone(core);
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(100));
        let Ok(mut guard) = core.lock() else { continue };
        // A sync round in flight suspends the flush: the pending write is
        // kept and lands as soon as the round finishes (its debounce has
        // already elapsed, so it flushes on the next tick after `sync_busy`
        // clears).
        let due = !guard.sync_busy
            && guard
                .pending
                .as_ref()
                .is_some_and(|p| p.at.elapsed() >= guard.debounce);
        if !due {
            continue;
        }
        let Some(p) = guard.pending.take() else { continue };
        let backend = Arc::clone(&guard.backend);
        let rt = Arc::clone(&guard.rt);
        drop(guard);
        if let Err(e) = rt.block_on(backend.write(&p.path, p.text.as_bytes())) {
            eprintln!("noter: write {} failed: {e}", p.path);
        }
    });
}

// ---------------------------------------------------------------------------
// Desktop sync: SyncClient + SyncExecutor wiring, SSE watcher, shared UI state.
// ---------------------------------------------------------------------------

/// UI-facing sync state, mirrored from the background threads through a
/// shared mutex and snapshotted on every view build.
///
/// Rendered state machine (see [`sync_chip`]):
/// - `syncing`            → "Syncing…"
/// - `error.is_some()`    → "Sync failed (click to retry)"
/// - `sse_live`           → "SSE live" (click to sync now)
/// - report present       → counts + completion time
/// - logged in, no report → "email (click to sync)"
/// - otherwise            → "Sync" (opens the connection panel)
#[cfg(desktop)]
#[derive(Clone, Default)]
struct SyncUi {
    /// Logged-in email; `None` until the first successful login.
    email: Option<String>,
    /// A sync round is currently running (manual or SSE-triggered).
    syncing: bool,
    /// The SSE watcher is connected (live remote-change sync active).
    sse_live: bool,
    /// Last sync failure message; sticky until the next successful round.
    error: Option<String>,
    /// Report of the last successful round.
    report: Option<SyncReport>,
    /// Unix timestamp of that round's completion (for the clock display).
    at_unix: Option<u64>,
    /// Local paths of files materialized as conflict copies.
    conflict_paths: Vec<String>,
    /// Pulled local paths from finished rounds, pending consumption by the
    /// UI thread's poll hook (drained into reloads / banners).
    pulled_paths: Vec<String>,
    /// Validation / transport message from the login attempt.
    login_error: Option<String>,
    /// Path this client currently holds an edit-session lock for.
    lock_held: Option<String>,
    /// Path locked by someone else (a warning banner is shown; local edits
    /// stay allowed, the server just rejects pushes for the path).
    lock_blocked: Option<String>,
    /// Holder email of the foreign lock on `lock_blocked`.
    lock_holder_email: Option<String>,
}

/// Handles shared between the UI closures and the sync/SSE background
/// threads. `rt` is a dedicated tokio runtime for all sync-side IO so it
/// never contends with the writer thread's debounce runtime.
#[cfg(desktop)]
struct SyncHandles {
    core: Arc<Mutex<SaveCore>>,
    ui: Arc<Mutex<SyncUi>>,
    rt: Arc<tokio::runtime::Runtime>,
    /// Note home root; a fresh [`noter_storage::DiskBackend`] is opened per
    /// sync round (the executor owns its backend for the round).
    root: std::path::PathBuf,
    /// Auto-sync gate (settings page "Auto sync" toggle): when false the SSE
    /// watcher stops triggering sync rounds (manual sync still works).
    auto_sync: Arc<AtomicBool>,
    /// Periodic auto-sync interval in seconds (0 = off), mirrored live from
    /// the settings page's interval picker by [`State::set_settings`]; the
    /// interval thread triggers one round whenever it elapses.
    interval_secs: Arc<AtomicU64>,
    /// Window waker (set once by the `AppSpec::setup` hook): the sync thread
    /// wakes the UI after a round so the poll hook applies pulled changes.
    waker: Mutex<Option<rune::Waker>>,
    /// Shared plugin registry: sync completion fires the plugin event hook.
    plugins: crate::plugins::SharedPlugins,
}

/// Clock string (UTC+8) for the sync completion time, avoiding a chrono dep.
#[cfg(desktop)]
fn fmt_clock(unix: u64) -> String {
    let (h, m, s) = ((unix / 3600 + 8) % 24, (unix / 60) % 60, unix % 60);
    format!("{h:02}:{m:02}:{s:02}")
}

/// wasm fallback: no system clock source wired for unix seconds this
/// milestone; desktop callers only (cards now show dates via fmt_date).
#[cfg(not(desktop))]
#[allow(dead_code)]
fn fmt_clock(_unix: u64) -> String {
    String::from("-")
}

/// Calendar date (UTC+8) in the EdgeEver card style `2026/12/14` — the card
/// header shows the date only, no time of day. Civil-from-days conversion
/// (Howard Hinnant's algorithm), avoiding a chrono dep.
#[cfg(desktop)]
fn fmt_date(unix: u64) -> String {
    let z = (unix + 8 * 3600) / 86400 + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y}/{m:02}/{d:02}")
}

/// wasm fallback: dates render as a dash (see [`fmt_clock`]).
#[cfg(not(desktop))]
fn fmt_date(_unix: u64) -> String {
    String::from("-")
}

/// Plain-text character count of a Markdown document (whitespace excluded):
/// walks the parsed tree and counts `Inline::Text` segments, code-block
/// bodies and table cells — approximation without a shared markdown→plain
/// text API in noter-markdown.
fn plain_char_count(text: &str) -> usize {
    fn count_inlines(inlines: &[Inline], n: &mut usize) {
        for i in inlines {
            if let Inline::Text { text, .. } = i {
                *n += text.chars().filter(|c| !c.is_whitespace()).count();
            }
        }
    }
    fn walk(blocks: &[Block], n: &mut usize) {
        for b in blocks {
            match b {
                Block::Heading { inlines, .. } | Block::Paragraph { inlines } => {
                    count_inlines(inlines, n)
                }
                Block::CodeBlock { code, .. } => {
                    *n += code.chars().filter(|c| !c.is_whitespace()).count();
                }
                Block::List { items, .. } => {
                    for it in items {
                        walk(&it.blocks, n);
                    }
                }
                Block::Table { rows, .. } => {
                    for row in rows {
                        for cell in &row.cells {
                            count_inlines(&cell.inlines, n);
                        }
                    }
                }
                Block::BlockQuote { blocks } => walk(blocks, n),
                Block::ThematicBreak => {}
            }
        }
    }
    let doc = noter_markdown::parse_document_tree(text);
    let mut n = 0;
    walk(&doc.blocks, &mut n);
    n
}

#[cfg(desktop)]
fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Run one sync round on the caller thread (spawn a std thread first).
///
/// Ordering with the debounced write-back: any pending edit is flushed to
/// disk *before* the executor scans the tree, and the writer thread pauses
/// while `sync_busy` is set, so the executor sees a quiescent local tree and
/// new edits typed during the round land afterwards (debounce already
/// elapsed). Re-entrancy: manual triggers and SSE `changed` events share the
/// `sync_busy` gate — a round already in flight swallows extra triggers.
#[cfg(desktop)]
fn run_sync(h: &SyncHandles) {
    let client = {
        let mut core = match h.core.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if core.sync_busy || core.client.token().is_none() {
            return;
        }
        // 1. Flush the pending write-back so sync sees the last edit.
        if let Some(p) = core.pending.take() {
            let backend = Arc::clone(&core.backend);
            if let Err(e) = h.rt.block_on(backend.write(&p.path, p.text.as_bytes())) {
                eprintln!("noter: pre-sync write {} failed: {e}", p.path);
            }
        }
        core.sync_busy = true;
        core.client.clone()
    };
    if let Ok(mut ui) = h.ui.lock() {
        ui.syncing = true;
        ui.login_error = None;
    }

    let root = h.root.clone();
    let result: Result<(SyncReport, Vec<String>), String> = h.rt.block_on(async {
        let backend = match noter_storage::DiskBackend::new(&root) {
            Ok(b) => b,
            Err(e) => return Err(format!("failed to open the local note directory: {e}")),
        };
        let mut exec = match SyncExecutor::attach(backend, client.clone()).await {
            Ok(e) => e,
            Err(e) => return Err(e.to_string()),
        };
        let report = exec.sync_once().await.map_err(|e| e.to_string())?;
        // Conflict copies materialized by the executor (*.conflict-N.*);
        // surfaced for the UI conflict list.
        let mut conflict_paths = Vec::new();
        if report.conflicts > 0 {
            if let Ok(backend) = noter_storage::DiskBackend::new(&root) {
                if let Ok(files) = backend.list().await {
                    conflict_paths =
                        files.into_iter().filter(|p| p.contains(".conflict-")).collect();
                }
            }
        }
        Ok((report, conflict_paths))
    });

    let sync_ok_round = result.is_ok();
    {
        let mut core = match h.core.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        core.sync_busy = false;
    }
    if let Ok(mut ui) = h.ui.lock() {
        ui.syncing = false;
        match result {
            Ok((report, conflict_paths)) => {
                ui.error = None;
                let mut report = report;
                // Queue the pulled paths for the UI thread's poll hook
                // (reload / banner decisions); dedupe against what a
                // previous undrained round already queued.
                for p in std::mem::take(&mut report.pulled_paths) {
                    if !ui.pulled_paths.contains(&p) {
                        ui.pulled_paths.push(p);
                    }
                }
                ui.report = Some(report);
                ui.at_unix = Some(unix_now());
                ui.conflict_paths = conflict_paths;
            }
            Err(e) => {
                // A 401 means the (possibly keyring-restored) token was
                // rejected: drop the stored session and return to the
                // logged-out state instead of looping on a dead token.
                if e.contains("api error 401") {
                    crate::secure_store::clear_sync();
                    if let Ok(mut core) = h.core.lock() {
                        if let Ok(fresh) = SyncClient::new(&core.base_url) {
                            let session = core.session_id.clone();
                            fresh.set_lock_session(Some(&session));
                            core.client = fresh;
                        }
                    }
                    *ui = SyncUi::default();
                } else {
                    ui.error = Some(e);
                }
            }
        }
    }
    // Successful round: notify subscribed plugins through the wasm host.
    if sync_ok_round {
        State::plugins_sync_event(h);
    }
    // Wake the UI so its poll hook applies the pulled paths this frame
    // (auto reload / banners) instead of waiting for the next interaction.
    if let Ok(w) = h.waker.lock() {
        if let Some(waker) = w.as_ref() {
            waker();
        }
    }
}

/// Sync interval picker value in seconds (0 = off).
#[cfg(desktop)]
fn interval_secs(v: u8) -> u64 {
    match v {
        1 => 30,
        2 => 60,
        3 => 300,
        _ => 0,
    }
}

/// Spawn the periodic auto-sync thread: fire one sync round every
/// `interval_secs` seconds (0 = off, checked live each tick). The round
/// itself no-ops while logged out or while another round runs, so this is
/// safe to leave running for the app's lifetime. wasm has no sync stack:
/// not wired there.
#[cfg(desktop)]
fn spawn_interval_sync(h: &Arc<SyncHandles>) {
    let h = Arc::clone(h);
    std::thread::spawn(move || {
        let mut elapsed = 0u64;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            // Best-effort shutdown: once the UI side dropped its handle
            // (same convention as the lock-heartbeat thread), stop.
            if Arc::strong_count(&h.core) <= 2 {
                return;
            }
            let secs = h.interval_secs.load(Ordering::Relaxed);
            if secs == 0 {
                elapsed = 0;
                continue;
            }
            elapsed += 1;
            if elapsed >= secs {
                elapsed = 0;
                run_sync(&h);
            }
        }
    });
}

/// Spawn the SSE watcher: connects to `/api/sync/sse` once a token exists,
/// triggers one sync round per `changed` event, and silently reconnects in a
/// simple loop (2 s pause between attempts, including after a dropped
/// connection). One thread for the app's lifetime; it no-ops while logged
/// out.
#[cfg(desktop)]
fn spawn_sse_watcher(h: &Arc<SyncHandles>) {
    let h = Arc::clone(h);
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(2));
        let client = match h.core.lock() {
            Ok(core) => core.client.clone(),
            Err(_) => continue,
        };
        if client.token().is_none() {
            continue;
        }
        // When auto-sync is off, SSE events no longer trigger sync rounds
        // (manual sync is unaffected).
        if !h.auto_sync.load(Ordering::Relaxed) {
            continue;
        }
        let stream = match h.rt.block_on(client.sse()) {
            Ok(s) => {
                if let Ok(mut ui) = h.ui.lock() {
                    ui.sse_live = true;
                }
                s
            }
            // No token (logged out) / transport error: retry after the pause.
            Err(_) => {
                if let Ok(mut ui) = h.ui.lock() {
                    ui.sse_live = false;
                }
                continue;
            }
        };
        let mut changed = false;
        h.rt.block_on(async {
            // Box::pin: the events stream is not Unpin, StreamExt::next
            // requires an Unpin receiver.
            let mut events = Box::pin(stream.events());
            while let Some(ev) = events.as_mut().next().await {
                match ev {
                    Ok(noter_sync_client::SyncEvent::Changed) => changed = true,
                    Ok(noter_sync_client::SyncEvent::LockChanged { change, path, holder_email }) => {
                        // Update the lock banner state right away; wake the
                        // UI below when anything became visible.
                        if let Ok(mut ui) = h.ui.lock() {
                            if apply_lock_event_to_ui(&mut ui, &change, &path, &holder_email) {
                                changed = true;
                            }
                        }
                    }
                    Err(_) => {} // transport hiccup: the outer loop reconnects
                }
            }
        });
        if changed {
            run_sync(&h);
        }
    });
}

// ---------------------------------------------------------------------------
// Edit-session locks (collab route D): acquire on open, heartbeat while the
// note stays open, release on switch/close/logout. Every failure degrades
// silently to lock-free mode (single-user setups are unaffected).
// ---------------------------------------------------------------------------

#[cfg(desktop)]
const LOCK_HEARTBEAT_SECS: u64 = 20;

#[cfg(desktop)]
static SESSION_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Pseudo-random edit-session id (time nanos XOR secs plus a per-run
/// counter; uniqueness within one app run is all the protocol needs).
#[cfg(desktop)]
fn random_session_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() ^ d.subsec_nanos() as u64)
        .unwrap_or(0);
    let n = SESSION_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("sess-{nanos:016x}{n:04x}")
}

/// Wake the UI thread so a poll hook applies the shared UI state this frame.
#[cfg(desktop)]
fn wake_ui(h: &SyncHandles) {
    if let Ok(w) = h.waker.lock() {
        if let Some(waker) = w.as_ref() {
            waker();
        }
    }
}

/// Snapshot (client, session id) from the save core; `None` when not logged
/// in or the core mutex is gone.
#[cfg(desktop)]
fn lock_context(h: &SyncHandles) -> Option<(noter_sync_client::SyncClient, String)> {
    let core = h.core.lock().ok()?;
    if core.client.token().is_none() {
        return None;
    }
    Some((core.client.clone(), core.session_id.clone()))
}

/// Switch the edit-session lock in the background: release `old` (if held),
/// then try to acquire `new`. A 409 (someone else holds it) surfaces as a
/// warning banner (`lock_blocked` + holder email) while local editing stays
/// allowed; every other failure degrades silently to lock-free mode.
#[cfg(desktop)]
fn lock_switch(h: &Arc<SyncHandles>, old: Option<String>, new: Option<String>) {
    if old.is_none() && new.is_none() {
        return;
    }
    let h = Arc::clone(h);
    std::thread::spawn(move || {
        let Some((client, session)) = lock_context(&h) else { return };
        if let Some(old) = old {
            let _ = h.rt.block_on(client.lock_release(&old, Some(&session)));
            if let Ok(mut ui) = h.ui.lock() {
                if ui.lock_held.as_deref() == Some(old.as_str()) {
                    ui.lock_held = None;
                }
            }
        }
        let Some(new) = new else { return };
        match h.rt.block_on(client.lock_acquire(&new, Some(&session))) {
            Ok(_) => {
                if let Ok(mut ui) = h.ui.lock() {
                    ui.lock_held = Some(new.clone());
                    if ui.lock_blocked.as_deref() == Some(new.as_str()) {
                        ui.lock_blocked = None;
                        ui.lock_holder_email = None;
                    }
                }
            }
            Err(e) if e.holder_email().is_some() => {
                let email = e.holder_email().unwrap_or("unknown").to_string();
                if let Ok(mut ui) = h.ui.lock() {
                    ui.lock_blocked = Some(new.clone());
                    ui.lock_holder_email = Some(email);
                }
            }
            // Lock API unavailable / transport error: lock-free mode.
            Err(_) => {}
        }
        wake_ui(&h);
    });
}

/// Release whatever lock this session still holds (logout / shutdown paths).
#[cfg(desktop)]
fn lock_release_held(h: &Arc<SyncHandles>) {
    let h = Arc::clone(h);
    std::thread::spawn(move || {
        let Some((client, session)) = lock_context(&h) else { return };
        let held = match h.ui.lock() {
            Ok(ui) => match ui.lock_held.clone() {
                Some(p) => p,
                None => return,
            },
            Err(_) => return,
        };
        let _ = h.rt.block_on(client.lock_release(&held, Some(&session)));
        if let Ok(mut ui) = h.ui.lock() {
            if ui.lock_held.as_deref() == Some(held.as_str()) {
                ui.lock_held = None;
            }
        }
    });
}

/// Heartbeat loop: refresh the held lock every [`LOCK_HEARTBEAT_SECS`]. A
/// 409 (our lock expired and someone else took it) switches the UI to the
/// blocked banner; any other failure is silently retried next cycle.
/// Best-effort shutdown release: once the UI side dropped its handle (only
/// this thread and the SSE watcher still hold `core`), release and stop.
#[cfg(desktop)]
fn spawn_lock_heartbeat(h: &Arc<SyncHandles>) {
    let h = Arc::clone(h);
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(LOCK_HEARTBEAT_SECS));
        if Arc::strong_count(&h.core) <= 2 {
            if let Some((client, session)) = lock_context(&h) {
                if let Some(held) = h.ui.lock().ok().and_then(|ui| ui.lock_held.clone()) {
                    let _ = h.rt.block_on(client.lock_release(&held, Some(&session)));
                }
            }
            return;
        }
        let Some((client, session)) = lock_context(&h) else { continue };
        let Some(path) = h.ui.lock().ok().and_then(|ui| ui.lock_held.clone()) else {
            continue;
        };
        match h.rt.block_on(client.lock_heartbeat(&path, Some(&session))) {
            Ok(_) => {}
            Err(e) if e.holder_email().is_some() => {
                // Our lock is gone and someone else holds the path.
                if let Ok(mut ui) = h.ui.lock() {
                    ui.lock_held = None;
                    ui.lock_blocked = Some(path.clone());
                    ui.lock_holder_email = Some(e.holder_email().unwrap_or("unknown").to_string());
                }
                wake_ui(&h);
            }
            Err(_) => {} // silent: retried on the next cycle
        }
    });
}

/// Apply one SSE `lock_changed` event to the shared UI state. Returns true
/// when visible state changed (the caller then wakes the UI).
///
/// - Event on the path WE hold: the server released it (our push claimed it)
///   or it expired and was taken: `released` clears the hold; anything else
///   means a takeover and raises the blocked banner.
/// - Event on another path: `released` clears a stale blocked banner;
///   `acquired`/`expired` by a DIFFERENT account raises the banner (our own
///   acquire broadcasts are recognized by the holder email matching the
///   logged-in email and ignored — lock_switch tracks our own holds).
#[cfg(desktop)]
fn apply_lock_event_to_ui(ui: &mut SyncUi, change: &str, path: &str, holder_email: &str) -> bool {
    if ui.lock_held.as_deref() == Some(path) {
        ui.lock_held = None;
        if change != "released" {
            ui.lock_blocked = Some(path.to_string());
            ui.lock_holder_email = Some(holder_email.to_string());
        }
        return true;
    }
    // Our own session's acquire broadcast: lock_switch owns the held state.
    if change == "acquired" && ui.email.as_deref() == Some(holder_email) {
        return false;
    }
    match change {
        "released" => {
            if ui.lock_blocked.as_deref() == Some(path) {
                ui.lock_blocked = None;
                ui.lock_holder_email = None;
                return true;
            }
            false
        }
        _ => {
            let already =
                ui.lock_blocked.as_deref() == Some(path)
                    && ui.lock_holder_email.as_deref() == Some(holder_email);
            if already {
                false
            } else {
                ui.lock_blocked = Some(path.to_string());
                ui.lock_holder_email = Some(holder_email.to_string());
                true
            }
        }
    }
}

/// Which action a press on the sync area asks for. The chip is a status
/// indicator: every press opens the Settings Sync tab (configuration,
/// login and manual sync live there now).
#[cfg(desktop)]
#[derive(Clone, Copy)]
enum SyncPress {
    OpenSyncTab,
}

// ---------------------------------------------------------------------------
// EdgeEver three-pane geometry (ui-spec §2): draggable column widths and the
// 56px icon rail. Pure functions are unit-tested below.
// ---------------------------------------------------------------------------

pub(crate) mod geometry {
    /// Sidebar default width (EdgeEver `DEFAULT_NOTEBOOK_SIDEBAR_WIDTH_PX`).
    pub(crate) const SIDEBAR_DEFAULT_W: f32 = 240.0;
    /// Sidebar minimum expanded width (`MIN_NOTEBOOK_SIDEBAR_WIDTH_PX`).
    pub(crate) const SIDEBAR_MIN_W: f32 = 180.0;
    /// Sidebar maximum width (`MAX_NOTEBOOK_SIDEBAR_WIDTH_PX`).
    pub(crate) const SIDEBAR_MAX_W: f32 = 420.0;
    /// Collapsed icon-rail width (EdgeEver `3.5rem` / 56px).
    pub(crate) const SIDEBAR_RAIL_W: f32 = 56.0;
    /// Dragging the sidebar handle to (or below) this width folds the pane
    /// into the icon rail (the "≤ ~56px collapse" behaviour).
    pub(crate) const SIDEBAR_COLLAPSE_AT: f32 = 72.0;
    /// Note list default width (`DEFAULT_MEMO_LIST_WIDTH_PX`).
    pub(crate) const LIST_DEFAULT_W: f32 = 360.0;
    /// Note list minimum width (`MIN_MEMO_LIST_WIDTH_PX`).
    pub(crate) const LIST_MIN_W: f32 = 300.0;
    /// Note list nominal maximum (`MAX_MEMO_LIST_WIDTH_PX`).
    pub(crate) const LIST_MAX_W: f32 = 800.0;
    /// The editor pane keeps at least this width (`MIN_EDITOR_WIDTH_PX`):
    /// when the window shrinks the list column collapses to its own
    /// minimum first, and the existing responsive fold thresholds take
    /// over only below that.
    pub(crate) const EDITOR_MIN_W: f32 = 640.0;

    /// Expanded sidebar width, clamped to the 180–420 range (non-finite
    /// values fall back to the default — persisted JSON could hold NaN).
    pub(crate) fn clamp_sidebar_w(w: f32) -> f32 {
        if !w.is_finite() {
            return SIDEBAR_DEFAULT_W;
        }
        w.clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W)
    }

    /// Note-list width clamped to 300–800 and to the window: the editor
    /// keeps at least [`EDITOR_MIN_W`], so the list maximum shrinks to
    /// `window − sidebar − editor_min` (never below its own minimum; the
    /// existing responsive folds hide panes before that point).
    pub(crate) fn clamp_list_w(w: f32, win_w: f32, sidebar_eff: f32) -> f32 {
        if !w.is_finite() {
            return LIST_DEFAULT_W;
        }
        let max = LIST_MAX_W.min((win_w - sidebar_eff - EDITOR_MIN_W).max(LIST_MIN_W));
        w.clamp(LIST_MIN_W, max)
    }

    /// Effective (drawn) sidebar width: the rail width when collapsed,
    /// otherwise the clamped stored width.
    pub(crate) fn sidebar_effective_w(collapsed: bool, stored: f32) -> f32 {
        if collapsed { SIDEBAR_RAIL_W } else { clamp_sidebar_w(stored) }
    }
}

// ---------------------------------------------------------------------------
// User settings: persisted to NOTER_HOME/.noter-settings.json on desktop;
// wasm keeps in-memory defaults (no fs).
// ---------------------------------------------------------------------------

/// User preferences. Field values are small enums encoded as integers:
/// theme 0/1/2 = follow system / light / dark; body & editor font 0/1/2 =
/// small / medium / large; lang 0/1 = zh / en (UI copy via `crate::i18n`);
/// tab_width 2/4/8; sync_interval 0/1/2/3 = off / 30 s / 1 min / 5 min.
#[derive(Clone)]
#[cfg_attr(desktop, derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(desktop, serde(default))]
struct Settings {
    theme: u8,
    /// Selected theme pack name (None = built-in Light/Dark/system theme);
    /// a chosen pack overrides the built-in token table.
    theme_pack: Option<String>,
    /// Accent preset id (`crate::theme::ACCENT_PRESETS`, e.g. "evergreen");
    /// None = the theme's built-in accent. Applied on top of the resolved
    /// token table (winning over theme packs) with `on_accent` re-derived
    /// by contrast; theme switching (light/dark) keeps the choice and each
    /// base resolves its own variant hex.
    accent: Option<String>,
    body_font: u8,
    lang: u8,
    editor_font: u8,
    /// Editor write-back debounce in ms (writer thread reads it live).
    autosave_ms: u64,
    tab_width: u8,
    /// Periodic auto-sync interval: 0 = off, 1 = 30 s, 2 = 1 min,
    /// 3 = 5 min (the desktop interval thread reads it via
    /// [`SyncHandles::interval_secs`]; wasm has no sync stack).
    sync_interval: u8,
    /// When false the SSE watcher stops triggering sync rounds.
    auto_sync: bool,
    /// Route C pseudo-WYSIWYG Markdown decorations in the editor.
    wysiwyg: bool,
    /// Pending empty directories shown as ghost rows in the tree; they
    /// disappear once their first note lands (or the user deletes them).
    #[cfg_attr(desktop, serde(default, skip_serializing_if = "Vec::is_empty"))]
    pending_dirs: Vec<String>,
    /// AI provider 0/1/2 = OpenAI-compatible / Anthropic / Ollama. Kept for
    /// `.noter-settings.json` compatibility only; no runtime consumer and no
    /// UI row (AI features use `ai_base_url` / `ai_model` / key instead).
    #[cfg_attr(not(desktop), allow(dead_code))]
    ai_provider: u8,
    ai_base_url: String,
    ai_model: String,
    /// API key. The store of record on desktop is the OS keyring; this
    /// field only mirrors it in memory for the AI panel, and
    /// `skip_serializing` keeps it out of the settings JSON. wasm keeps
    /// the in-memory demo value.
    #[cfg_attr(desktop, serde(skip_serializing))]
    ai_key: String,
    /// Sidebar column width in points (EdgeEver spec §2: default 240,
    /// draggable 180–420). Clamped on load and before use.
    sidebar_width: f32,
    /// Note-list column width in points (default 360, draggable 300–800,
    /// clamped so the editor keeps >= 640).
    list_width: f32,
    /// Note-list card density (EdgeEver spec §4): false = preview cards
    /// (132px, title + excerpt + date), true = compact rows (52px,
    /// single/dual line). Persisted so the choice survives restarts.
    list_compact: bool,
    /// Sidebar collapsed to the 56px icon rail?
    sidebar_collapsed: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            // First launch defaults to the built-in Light base (cool
            // neutral charcoal tokens per the EdgeEver spec); "Follow
            // system" (0) and Dark (2) stay selectable in the settings
            // page — a chosen value persists and wins.
            theme: 1,
            theme_pack: None,
            accent: None,
            body_font: 1,
            lang: 0,
            editor_font: 1,
            autosave_ms: 800,
            tab_width: 4,
            sync_interval: 3,
            auto_sync: true,
            wysiwyg: true,
            pending_dirs: Vec::new(),
            ai_provider: 0,
            ai_base_url: String::new(),
            ai_model: String::new(),
            ai_key: String::new(),
            sidebar_width: crate::geometry::SIDEBAR_DEFAULT_W,
            list_width: crate::geometry::LIST_DEFAULT_W,
            list_compact: false,
            sidebar_collapsed: false,
        }
    }
}

/// Settings file under the note home (`NOTER_HOME/.noter-settings.json`).
#[cfg(desktop)]
fn settings_path() -> std::path::PathBuf {
    let mut p = noter_home();
    p.push(".noter-settings.json");
    p
}

/// Load the settings file, falling back to defaults on any error (missing
/// file, malformed json, bad field values).
#[cfg(desktop)]
fn load_settings() -> Settings {
    let mut s: Settings = std::fs::read(settings_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    // Legacy plaintext key still present in the settings JSON: move it into
    // the OS keyring and rewrite the file without it (skip_serializing
    // drops the field on the next save).
    if !s.ai_key.is_empty() {
        crate::secure_store::save_ai_key(&s.ai_key);
        s.ai_key.clear();
        save_settings(&s);
    }
    // Seed the in-memory mirror from the keyring (empty when the keyring
    // is unavailable: the key then lives in memory only).
    if s.ai_key.is_empty() {
        s.ai_key = crate::secure_store::load_ai_key().unwrap_or_default();
    }
    // Pane geometry (spec §2): clamp persisted widths into the legal
    // ranges so old or hand-edited files cannot produce unusable panes.
    s.sidebar_width = crate::geometry::clamp_sidebar_w(s.sidebar_width);
    s.list_width = crate::geometry::clamp_list_w(s.list_width, f32::INFINITY, 0.0);
    s
}

/// Best-effort persist; a failed write never blocks the UI.
#[cfg(desktop)]
fn save_settings(s: &Settings) {
    // Unit tests construct `State` without a disk home and must not write
    // (or read back, via `init_desktop`) a shared settings file: that was
    // the source of a flaky `pending_dirs` assertion between parallel
    // tests. Persisting is a production-only side effect.
    if cfg!(test) {
        return;
    }
    if let Ok(json) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(settings_path(), json);
    }
}

/// Desktop startup: open the note home, seed two sample notes when it is
/// empty, load every `.md` file. `None` falls back to the demo library.
#[cfg(desktop)]
fn init_desktop() -> Option<State> {
    let backend = noter_storage::DiskBackend::new(noter_home()).ok()?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    let rt = Arc::new(rt);

    // Fresh (empty) note home: put two sample notes in so the library, the
    // editor and the todo view all have something real to show.
    let empty = rt
        .block_on(backend.list())
        .map(|files| files.is_empty())
        .unwrap_or(false);
    if empty {
        let _ = rt.block_on(backend.write("Welcome.md", WELCOME_MD.as_bytes()));
        let _ = rt.block_on(backend.write("Todo Examples.md", TASKS_MD.as_bytes()));
    }

    let paths = rt.block_on(backend.list()).ok()?;
    let md_paths: Vec<String> = paths.into_iter().filter(|p| p.ends_with(".md")).collect();
    let mut notes = Vec::new();
    for path in &md_paths {
        let bytes = rt.block_on(backend.read(path)).ok()?;
        let text = String::from_utf8(bytes).ok()?;
        notes.push(NoteDoc { path: path.clone(), text: TextEdit::new(text) });
    }
    if notes.is_empty() {
        return None;
    }

    // Cache the file mtimes for the note list column ("Updated" sort and
    // the card timestamps).
    let mut mtimes = Vec::new();
    for path in &md_paths {
        if let Ok(st) = rt.block_on(backend.stat(path)) {
            mtimes.push((path.clone(), st.mtime));
        }
    }

    let selected = notes.first().map(|n| n.path.clone());
    let settings = load_settings();
    let tree = build_tree(&md_paths, &settings.pending_dirs);
    let last_rev = notes
        .first()
        .map(|n| n.text.content_revision())
        .unwrap_or(0);
    let session_id = random_session_id();
    let save = Arc::new(Mutex::new(SaveCore {
        backend: Arc::new(backend),
        rt: Arc::clone(&rt),
        last_rev,
        pending: None,
        client: SyncClient::new(DEFAULT_SERVER).expect("default server url"),
        base_url: DEFAULT_SERVER.to_string(),
        sync_busy: false,
        debounce: DEBOUNCE,
        session_id: session_id.clone(),
    }));
    if let Ok(core) = save.lock() {
        core.client.set_lock_session(Some(&session_id));
    }
    spawn_writer(&save);

    // Sync side: dedicated runtime + shared UI state + SSE watcher thread.
    let sync_rt = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("sync runtime"),
    );
    if let Ok(mut core) = save.lock() {
        core.debounce = Duration::from_millis(settings.autosave_ms);
    }
    let mut restored_base: Option<String> = None;
    // Plugin registry: scan <home>/plugins/*/plugin.json and instantiate
    // each entry wasm in the wasmtime host (demo plugin is seeded on
    // first run). Shared with the sync hook.
    let plugins: crate::plugins::SharedPlugins = Arc::new(Mutex::new(
        crate::plugins::Plugins::load(&noter_home(), Some(Arc::clone(&save))),
    ));
    let handles = Arc::new(SyncHandles {
        core: Arc::clone(&save),
        ui: Arc::new(Mutex::new(SyncUi::default())),
        rt: sync_rt,
        root: noter_home(),
        auto_sync: Arc::new(AtomicBool::new(settings.auto_sync)),
        interval_secs: Arc::new(AtomicU64::new(interval_secs(settings.sync_interval))),
        waker: Mutex::new(None),
        plugins: Arc::clone(&plugins),
    });
    spawn_sse_watcher(&handles);
    spawn_interval_sync(&handles);
    spawn_lock_heartbeat(&handles);

    // Restore a previous sync session from the OS keyring, if one was
    // stored. Token validity is not probed here: the first API call made
    // with the restored token settles it, and a 401 clears the session
    // and returns to the logged-out state (see run_sync). Keyring
    // failures degrade to the plain logged-out start.
    if let Some(creds) = crate::secure_store::load_sync() {
        if let (Ok(mut core), Ok(client)) = (save.lock(), SyncClient::new(&creds.base_url)) {
            client.set_token(&creds.token);
            client.set_lock_session(Some(&core.session_id));
            core.client = client;
            core.base_url = String::from(&creds.base_url);
        }
        if let Ok(mut ui) = handles.ui.lock() {
            ui.email = Some(creds.email);
        }
        restored_base = Some(creds.base_url);
    }

    let mut state = State {
        ai: crate::ai::AiPanel::default(),
        plugins,
        plugins_menu_open: false,
        toast_text: None,
        toast_at: None,
        remote_banners: Vec::new(),
        remote_dismissed: Vec::new(),
        todo_view: false,
        mode: Mode::Split,
        selected,
        scratch: TextEdit::new(String::new()),
        notes,
        tree,
        tree_model: rune_kit::TreeModel::new(),
        pending_dirs: settings.pending_dirs.clone(),
        mkdir: None,
        dir_del_arm: false,
        card_del_arm: false,
        trash_del_arm: None,
        drag_over: None,
        drag_over_at: None,
        dark: std::cell::Cell::new(false),
        filter: TaskFilter::All,
        trash_open: false,
        trash_items: Vec::new(),
        trash_confirm_empty: false,
        save: Some(save),
        sync: Some(handles),
        sync_panel: false,
        sync_server: TextEdit::new(restored_base.unwrap_or_else(|| String::from(DEFAULT_SERVER))),
        sync_email: TextEdit::new(String::new()),
        sync_pass: TextEdit::new(String::new()),
        settings_open: false,
        settings_tab: 0,
        search_open: false,
        search_edit: TextEdit::new(String::new()),
        search_sel: 0,
        tree_filter: TextEdit::new(String::new()),
        list_filter: TextEdit::new(String::new()),
        ai_base_edit: TextEdit::new(settings.ai_base_url.clone()),
        ai_model_edit: TextEdit::new(settings.ai_model.clone()),
        ai_key_edit: TextEdit::new(String::new()),
        theme_packs: theme::load_theme_packs(&noter_home()),
        settings,
        wysiwyg_cache: std::cell::RefCell::new(wysiwyg::Cache::empty()),
        list_dir: None,
        list_sort: ListSort::Updated,
        list_sort_desc: true,
        tree_expanded: std::collections::HashMap::new(),
        new_menu_open: false,
        ctx: None,
        rename: None,
        outline_open: true,
        outline_sel: None,
        mtimes,
    };
    state.rebuild_tree();
    Some(state)
}

impl State {
    /// Copy table for the current UI language (`Settings.lang`).
    fn t(&self) -> &'static crate::i18n::Tr {
        crate::i18n::tr(self.settings.lang)
    }

    /// Build the initial state: real library on desktop, demo library on wasm
    /// or when the desktop backend is unusable.
    fn init() -> State {
        #[cfg(desktop)]
        if let Some(state) = init_desktop() {
            return state;
        }
        Self::demo_state()
    }

    /// The static demo library state. Also the fallback when the desktop
    /// disk home is unusable, and the isolated constructor for the
    /// state-level unit tests: no disk backend, no settings file, no
    /// keyring — each call yields a fresh, fully in-memory `State`, so
    /// tests running in parallel (or across runs) cannot leak `pending_dirs`
    /// or other persisted fields into each other.
    fn demo_state() -> State {
        let notes = demo_notes();
        let paths: Vec<String> = notes.iter().map(|n| n.path.clone()).collect();
        let selected = notes.first().map(|n| n.path.clone());
        let mut s = State {
            #[cfg(desktop)]
            ai: crate::ai::AiPanel::default(),
            #[cfg(desktop)]
            plugins: Arc::new(Mutex::new(crate::plugins::Plugins::empty())),
            #[cfg(desktop)]
            plugins_menu_open: false,
            #[cfg(desktop)]
            toast_text: None,
            #[cfg(desktop)]
            toast_at: None,
            #[cfg(desktop)]
            remote_banners: Vec::new(),
            #[cfg(desktop)]
            remote_dismissed: Vec::new(),
            todo_view: false,
            mode: Mode::Split,
            selected,
            scratch: TextEdit::new(String::new()),
            notes,
            tree: build_tree(&paths, &[]),
            tree_model: rune_kit::TreeModel::new(),
            pending_dirs: Vec::new(),
            mkdir: None,
            dir_del_arm: false,
            card_del_arm: false,
            trash_del_arm: None,
            drag_over: None,
            drag_over_at: None,
            dark: std::cell::Cell::new(false),
            filter: TaskFilter::All,
            trash_open: false,
            trash_items: Vec::new(),
            trash_confirm_empty: false,
            list_dir: None,
            list_sort: ListSort::Updated,
            list_sort_desc: true,
            tree_expanded: std::collections::HashMap::new(),
            new_menu_open: false,
            ctx: None,
            rename: None,
            outline_open: true,
            outline_sel: None,
            mtimes: Vec::new(),
            #[cfg(desktop)]
            save: None,
            // Demo fallback on desktop: sync stack not wired (no disk home).
            #[cfg(desktop)]
            sync: None,
            #[cfg(desktop)]
            sync_panel: false,
            #[cfg(desktop)]
            sync_server: TextEdit::new(String::new()),
            #[cfg(desktop)]
            sync_email: TextEdit::new(String::new()),
            #[cfg(desktop)]
            sync_pass: TextEdit::new(String::new()),
            #[cfg(not(desktop))]
            save: (),
            settings_open: false,
            settings_tab: 0,
            search_open: false,
            search_edit: TextEdit::new(String::new()),
            search_sel: 0,
            tree_filter: TextEdit::new(String::new()),
            list_filter: TextEdit::new(String::new()),
            theme_packs: Vec::new(),
            settings: Settings::default(),
            wysiwyg_cache: std::cell::RefCell::new(wysiwyg::Cache::empty()),
            ai_base_edit: TextEdit::new(String::new()),
            ai_model_edit: TextEdit::new(String::new()),
            ai_key_edit: TextEdit::new(String::new()),
        };
        // Build the sidebar TreeModel from the same rows (the literal above
        // only holds the placeholder; the model mirrors tree_expanded /
        // list_dir, both default here).
        s.rebuild_tree();
        s
    }

    /// The edit state of the selected note (or the scratch buffer).
    fn selected_edit(&self) -> &TextEdit {
        let sel = self.selected.as_deref();
        self.notes
            .iter()
            .find(|n| Some(n.path.as_str()) == sel)
            .map(|n| &n.text)
            .unwrap_or(&self.scratch)
    }

    /// `on_edit` lens: edit the selected note's text in place, so the todo
    /// view and preview always see the live content.
    fn editor_lens(&mut self) -> &mut TextEdit {
        let sel = self.selected.clone();
        match sel.and_then(|p| self.notes.iter_mut().find(|n| n.path == p)) {
            Some(note) => &mut note.text,
            None => &mut self.scratch,
        }
    }

    /// Snapshot the focused editor into the debounced save slot when its
    /// content revision moved. Runs from the `on_edit` lens and the view build.
    #[cfg(desktop)]
    fn snapshot_edits(&self) {
        let Some(save) = &self.save else { return };
        if let Ok(mut core) = save.lock() {
            core.observe(self.selected.as_deref(), self.selected_edit());
        }
    }

    /// New note: create `Untitled.md` (numbered when taken) under `dir`
    /// (`None` = library root), write it through the disk backend on
    /// desktop, open it, then pop the rename overlay so the user can name
    /// it right away. No-op failure never loses data.
    fn create_note_in(&mut self, dir: Option<String>) {
        let base = |n: u32, dir: &Option<String>| match dir {
            Some(d) if n == 1 => format!("{d}/Untitled.md"),
            Some(d) => format!("{d}/Untitled-{n}.md"),
            None if n == 1 => String::from("Untitled.md"),
            None => format!("Untitled-{n}.md"),
        };
        let mut n = 1;
        let mut path = base(n, &dir);
        while self.notes.iter().any(|x| x.path == path) {
            n += 1;
            path = base(n, &dir);
        }
        #[cfg(desktop)]
        if let Some(save) = &self.save {
            if let Ok(core) = save.lock() {
                if core
                    .rt
                    .block_on(core.backend.write(&path, "# Untitled\n".as_bytes()))
                    .is_err()
                {
                    return;
                }
            }
        }
        self.notes.push(NoteDoc {
            path: path.clone(),
            text: TextEdit::new(String::from("# Untitled\n")),
        });
        self.rebuild_tree();
        self.reload_mtimes();
        if dir.is_some() {
            self.list_dir = dir;
        }
        self.select_note(&path);
        self.begin_rename(path);
    }

    /// Directory scope the next Ctrl+N / "New note" press targets: the
    /// current note-list scope, unless that scope is the trash.
    fn current_dir(&self) -> Option<String> {
        match self.list_dir.as_deref() {
            Some(d) if d != ".trash" => Some(d.to_string()),
            _ => None,
        }
    }

    /// Big editor-header title: the first H1's plain text (falling back to
    /// the file-name stem), or "Untitled" when nothing is open.
    fn editor_title(&self) -> String {
        match self.selected.as_deref() {
            Some(p) => {
                let n = self.notes.iter().find(|n| n.path == p);
                match n {
                    Some(n) => note_title(&n.path, &n.text.text),
                    None => String::from(p),
                }
            }
            None => String::from("Untitled"),
        }
    }

    /// Editor-header last-updated date ("2026/12/14"); "-" when unknown
    /// (wasm demo notes).
    fn editor_updated(&self) -> String {
        match self.selected.as_deref() {
            Some(p) => {
                let time = self.mtime_of(p);
                if time > 0 { fmt_date(time) } else { String::from("-") }
            }
            None => String::from("-"),
        }
    }

    /// Rebuild the tree rows from the note cache + pending empty
    /// directories; prunes pending dirs a new note has materialized.
    /// Also rebuilds the rune-kit `TreeModel` that backs the sidebar
    /// `Tree` widget, restoring expansion (from `tree_expanded`), the
    /// selection (from `list_dir`) and the live filter (from `tree_filter`).
    fn rebuild_tree(&mut self) {
        let paths: Vec<String> = self.notes.iter().map(|n| n.path.clone()).collect();
        let before = self.pending_dirs.len();
        self.pending_dirs.retain(|d| {
            let prefix = format!("{d}/");
            !paths.iter().any(|p| p.starts_with(&prefix))
        });
        if self.pending_dirs.len() != before {
            self.settings.pending_dirs = self.pending_dirs.clone();
            #[cfg(desktop)]
            save_settings(&self.settings);
        }
        self.tree = build_tree(&paths, &self.pending_dirs);
        self.rebuild_tree_model();
    }

    /// Rebuild the `TreeModel` from [`State::tree`]. The model's own
    /// expanded/selection state resets on rebuild, so it is re-derived
    /// from the app state here: `tree_expanded` (missing entry = open),
    /// `list_dir` (the selected row) and the live `tree_filter`.
    fn rebuild_tree_model(&mut self) {
        let mut m = rune_kit::TreeModel::new().key("sidebar");
        let total = self.tree.first().map(|r| r.count).unwrap_or(0);
        m.insert(None, ALL_KEY, TreeData {
            label: String::new(),
            all: true,
            trash: false,
            ghost: false,
            count: total,
        });
        for r in &self.tree {
            if r.all || r.trash {
                continue;
            }
            let data = TreeData {
                label: r.label.clone(),
                all: false,
                trash: false,
                ghost: r.ghost,
                count: r.count,
            };
            // Parent path: everything before the last segment. Branch rows
            // (with a chevron) are directories that have children — ghost
            // parents with pending children too, so their subtree stays
            // reachable; leaf dirs keep the aligned chevron lane empty.
            let parent = r.key.rsplit_once('/').map(|(p, _)| p.to_string());
            if r.has_children {
                m.insert_branch(parent.as_deref(), r.key.clone(), data);
            } else {
                m.insert(parent.as_deref(), r.key.clone(), data);
            }
        }
        let trash_count = if cfg!(desktop) { self.trash_items.len() as u32 } else { 0 };
        m.insert(None, ".trash", TreeData {
            label: String::from(".trash"),
            all: false,
            trash: true,
            ghost: false,
            count: trash_count,
        });
        // Expansion: open everything, then re-close what the user closed
        // (the app default is expanded — the model default is closed).
        m.expand_all();
        let closed: Vec<String> = self
            .tree_expanded
            .iter()
            .filter(|(_, open)| !**open)
            .map(|(k, _)| k.clone())
            .collect();
        for k in &closed {
            m.set_expanded(k, false);
        }
        // Selection mirrors the list column scope.
        m.clear_selection();
        let sel = match self.list_dir.as_deref() {
            None => String::from(ALL_KEY),
            Some(d) => d.to_string(),
        };
        m.set_selected(&sel, true);
        self.tree_model = m;
        self.apply_tree_filter();
    }

    /// Apply the live sidebar filter to the tree model: rows whose label
    /// does not contain the query drop out (parents of matches stay so the
    /// subtree stays navigable — the model's own filter semantics); an
    /// empty query clears the filter.
    fn apply_tree_filter(&mut self) {
        let q = self.tree_filter.text.trim().to_lowercase();
        if q.is_empty() {
            self.tree_model.clear_filter();
        } else {
            self.tree_model
                .filter(move |d: &TreeData| d.label.to_lowercase().contains(&q));
        }
    }

    // -- pending (ghost) directories ----------------------------------------

    /// Create a pending subdirectory under `parent`. The disk backend only
    /// creates directories when writing files (and empty directories would
    /// not survive a library re-scan), so the empty directory lives in
    /// `pending_dirs` (persisted in Settings) and renders as a weak ghost
    /// row until its first note materializes it on disk.
    fn create_subdir(&mut self, parent: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() || name.contains('/') {
            return;
        }
        let child = if parent.is_empty() {
            String::from(name)
        } else {
            format!("{parent}/{name}")
        };
        let prefix = format!("{child}/");
        if self
            .pending_dirs
            .iter()
            .any(|d| *d == child || d.starts_with(&prefix))
        {
            return;
        }
        if self.notes.iter().any(|n| n.path.starts_with(&prefix)) {
            return;
        }
        self.pending_dirs.push(child);
        self.pending_dirs.sort();
        self.settings.pending_dirs = self.pending_dirs.clone();
        #[cfg(desktop)]
        save_settings(&self.settings);
        self.rebuild_tree();
    }

    /// Rename a pending directory (its own segment only). Real notes are
    /// never affected: pending directories do not contain any.
    fn rename_pending_dir(&mut self, old: &str, new_name: &str) {
        let new_name = new_name.trim();
        if new_name.is_empty() || new_name.contains('/') {
            return;
        }
        let new_dir = match parent_dir(old) {
            Some(d) => format!("{d}/{new_name}"),
            None => String::from(new_name),
        };
        let new_prefix = format!("{new_dir}/");
        if self
            .pending_dirs
            .iter()
            .any(|d| *d == new_dir || d.starts_with(&new_prefix))
        {
            return;
        }
        let old_prefix = format!("{old}/");
        for d in self.pending_dirs.iter_mut() {
            if *d == old {
                *d = new_dir.clone();
            } else if d.starts_with(&old_prefix) {
                *d = format!("{new_dir}/{}", &d[old_prefix.len()..]);
            }
        }
        self.pending_dirs.sort();
        self.settings.pending_dirs = self.pending_dirs.clone();
        #[cfg(desktop)]
        save_settings(&self.settings);
        self.rebuild_tree();
    }

    /// Drop a pending directory (and any pending children). No disk effect:
    /// nothing was ever written for it.
    fn delete_pending_dir(&mut self, dir: &str) {
        let prefix = format!("{dir}/");
        self.pending_dirs
            .retain(|d| *d != dir && !d.starts_with(&prefix));
        self.settings.pending_dirs = self.pending_dirs.clone();
        #[cfg(desktop)]
        save_settings(&self.settings);
        self.rebuild_tree();
    }

    /// Open the new-subdirectory overlay targeting `parent`.
    fn begin_new_dir(&mut self, parent: String) {
        // Make sure the new ghost child will be visible: expand the parent
        // chain (default-expanded keys are simply absent from the map).
        if !parent.is_empty() {
            let segs: Vec<&str> = parent.split('/').collect();
            for d in 1..=segs.len() {
                self.tree_expanded.insert(segs[..d].join("/"), true);
            }
        }
        self.mkdir = Some((parent, TextEdit::new(String::new())));
    }

    /// New-subdirectory overlay Enter: register the pending directory.
    fn mkdir_confirm(&mut self) {
        let Some((parent, edit)) = self.mkdir.take() else { return };
        let name = edit.text.trim().to_owned();
        if name.is_empty() {
            return;
        }
        self.create_subdir(&parent, &name);
    }

    /// Cached mtime of a note path (0 = unknown, e.g. wasm demo notes).
    fn mtime_of(&self, path: &str) -> u64 {
        self.mtimes
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, m)| *m)
            .unwrap_or(0)
    }

    /// Desktop: re-stat every cached note path so the list column's
    /// "Updated" sort and timestamps stay truthful. Small libraries only;
    /// called on library-changing events, never per frame.
    #[cfg(desktop)]
    fn reload_mtimes(&mut self) {
        let Some(save) = &self.save else { return };
        let Ok(core) = save.lock() else { return };
        let mut out = Vec::new();
        for path in &self.notes {
            if let Ok(st) = core.rt.block_on(core.backend.stat(&path.path)) {
                out.push((path.path.clone(), st.mtime));
            }
        }
        self.mtimes = out;
    }

    /// wasm has no disk backend: timestamps stay unknown.
    #[cfg(not(desktop))]
    fn reload_mtimes(&mut self) {}

    /// The note list column's rows: the paths in the current scope, sorted
    /// by the active key + direction. The trash scope lists the soft-deleted
    /// paths (desktop).
    fn list_paths(&self) -> Vec<String> {
        let mut paths = self.list_paths_unfiltered();
        // Live title filter from the list column search box (case-
        // insensitive substring on the display title).
        paths.retain(|p| self.list_note_visible(p));
        paths
    }

    /// [`State::list_paths`] without the live title filter (the raw
    /// scope + sort result). The count line uses this so the total is not
    /// hidden by an active query.
    fn list_paths_unfiltered(&self) -> Vec<String> {
        let mut paths: Vec<String> = match self.list_dir.as_deref() {
            Some(".trash") => self.trash_items.clone(),
            Some(dir) => self
                .notes
                .iter()
                .map(|n| n.path.clone())
                .filter(|p| parent_dir(p).as_deref() == Some(dir))
                .collect(),
            None => self.notes.iter().map(|n| n.path.clone()).collect(),
        };
        let (key, desc) = (self.list_sort, self.list_sort_desc);
        paths.sort_by(|a, b| {
            let ord = match key {
                ListSort::Title => {
                    let ta = self
                        .notes
                        .iter()
                        .find(|n| n.path == *a)
                        .map(|n| note_title(&n.path, &n.text.text))
                        .unwrap_or_else(|| a.clone())
                        .to_string();
                    let tb = self
                        .notes
                        .iter()
                        .find(|n| n.path == *b)
                        .map(|n| note_title(&n.path, &n.text.text))
                        .unwrap_or_else(|| b.clone())
                        .to_string();
                    ta.to_lowercase().cmp(&tb.to_lowercase())
                }
                ListSort::Updated => self.mtime_of(a).cmp(&self.mtime_of(b)),
            };
            if desc { ord.reverse() } else { ord }
        });
        paths
    }

    /// Open a note from the tree. Prefers the in-memory cache (no file I/O on
    /// the UI thread); falls back to a backend read for uncached paths.
    fn select_note(&mut self, path: &str) {
        #[cfg(desktop)]
        let old = self.selected.clone();
        #[cfg(desktop)]
        if !self.notes.iter().any(|n| n.path == path) {
            if let Some(save) = &self.save {
                if let Ok(core) = save.lock() {
                    let cached = core
                        .rt
                        .block_on(core.backend.read(path))
                        .ok()
                        .and_then(|bytes| String::from_utf8(bytes).ok());
                    if let Some(text) = cached {
                        self.notes.push(NoteDoc { path: path.to_string(), text: TextEdit::new(text) });
                    }
                }
            }
        }
        if self.notes.iter().any(|n| n.path == path) {
            #[cfg(desktop)]
            if let Some(note) = self.notes.iter().find(|n| n.path == path) {
                if let Some(save) = &self.save {
                    if let Ok(mut core) = save.lock() {
                        core.resync(&note.text);
                    }
                }
            }
            self.selected = Some(path.to_string());
        }
        // Edit-session lock lifecycle: switching notes releases the previous
        // hold and tries to acquire the new path (both in the background;
        // failures degrade to lock-free mode with a banner on conflict).
        #[cfg(desktop)]
        {
            let new = self.selected.clone();
            if new != old {
                if let Some(h) = &self.sync {
                    lock_switch(h, old, new);
                }
            }
        }
    }

    /// Toggle one task line in the todo view and schedule the write-back.
    fn toggle_task(&mut self, path: String, line: usize) {
        {
            let Some(note) = self.notes.iter_mut().find(|n| n.path == path) else {
                return;
            };
            let text = toggle_task_at_line(&note.text.text, line);
            note.text = TextEdit::new(text);
        }
        #[cfg(desktop)]
        if let Some(save) = &self.save {
            let text = self
                .notes
                .iter()
                .find(|n| n.path == path)
                .map(|n| n.text.text.clone());
            if let (Ok(mut core), Some(text)) = (save.lock(), text) {
                core.pending = Some(Pending {
                    path,
                    text,
                    at: Instant::now(),
                });
            }
        }
    }

    // -- sidebar hover / drag auto-expand (spec §3, EdgeEver 520 ms) ---------

    /// Expand a tree directory row if it is currently collapsed
    /// (`tree_expanded[id] == false`; a missing entry means expanded by
    /// default). Shared by the plain-hover 520 ms delay and the drag-hover
    /// poll path. Persistent, matching EdgeEver's `onOpenChange(id, true)`.
    fn hover_expand_row(&mut self, id: &str) {
        if self.tree_expanded.get(id) == Some(&false) {
            self.tree_expanded.insert(String::from(id), true);
            self.rebuild_tree();
        }
    }

    /// Clear the drag-hover arm: both fields and the pending wake.
    fn drag_hover_clear(&mut self, tx: &mut Tx) {
        self.drag_over = None;
        self.drag_over_at = None;
        tx.cancel_wake(HOVER_EXPAND_WAKE);
    }

    /// Ctrl+L: toggle the checkbox on the caret's line, but only when that
    /// line is a task item (see [`caret_task_line`]). Returns whether the
    /// shortcut was handled.
    fn toggle_task_at_caret(&mut self) -> bool {
        let Some(path) = self.selected.clone() else { return false };
        let Some(note) = self.notes.iter().find(|n| n.path == path) else { return false };
        let focus = note.text.carets().first().map(|c| c.focus).unwrap_or(0);
        let Some(line) = caret_task_line(&note.text.text, focus) else { return false };
        let _ = note; // end the shared borrow before the mutating toggle
        self.toggle_task(path, line);
        true
    }

    // -- desktop trash (M1 soft-delete UI, no-op on wasm) --------------------

    /// Reload the soft-deleted paths from the backend (only `.md` files are
    /// surfaced; other file types stay invisible this milestone).
    #[cfg(desktop)]
    fn trash_load(&mut self) {
        let Some(save) = &self.save else { return };
        let Ok(core) = save.lock() else { return };
        if let Ok(items) = core.rt.block_on(core.backend.list_trash()) {
            self.trash_items = items.into_iter().filter(|p| p.ends_with(".md")).collect();
        }
    }

    /// Toggle the `.trash` section; (re)load its contents when expanding.
    /// Expanding also points the note list column at the trash scope so its
    /// cards carry the Restore action.
    #[cfg(desktop)]
    fn trash_toggle(&mut self) {
        self.trash_open = !self.trash_open;
        self.trash_confirm_empty = false;
        if self.trash_open {
            self.trash_load();
            self.list_dir = Some(String::from(".trash"));
        } else if self.list_dir.as_deref() == Some(".trash") {
            self.list_dir = None;
        }
    }

    /// Soft-delete a note through the backend, then refresh tree, editor
    /// list and trash contents. The debounced pending write for this path
    /// is dropped so the writer thread cannot resurrect the file.
    #[cfg(desktop)]
    fn delete_note(&mut self, path: &str) {
        let Some(save) = &self.save else { return };
        let ok = match save.lock() {
            Ok(core) => core.rt.block_on(core.backend.delete(path)).is_ok(),
            Err(_) => false,
        };
        if !ok {
            eprintln!("noter: delete {path} failed");
            return;
        }
        self.notes.retain(|n| n.path != path);
        self.mtimes.retain(|(p, _)| p != path);
        if let Ok(mut core) = save.lock() {
            if core.pending.as_ref().is_some_and(|p| p.path == path) {
                core.pending = None;
            }
        }
        if self.selected.as_deref() == Some(path) {
            self.selected = None;
        }
        self.refresh_library();
        if self.trash_open {
            self.trash_load();
        }
        crate::plugins::lock_plugins(&self.plugins)
            .on_event(noter_plugin_api::EventSubscription::NoteChanged);
    }

    /// Restore a soft-deleted note to its original path, then refresh the
    /// tree and library so it can be opened again.
    #[cfg(desktop)]
    fn restore_note(&mut self, path: String) {
        let Some(save) = &self.save else { return };
        let ok = match save.lock() {
            Ok(core) => core.rt.block_on(core.backend.restore(&path)).is_ok(),
            Err(_) => false,
        };
        if !ok {
            eprintln!("noter: restore {path} failed");
            return;
        }
        self.refresh_library();
        self.trash_load();
        self.reload_mtimes();
        crate::plugins::lock_plugins(&self.plugins)
            .on_event(noter_plugin_api::EventSubscription::NoteChanged);
    }

    /// Permanently delete one soft-deleted note from the trash
    /// (per-path hard delete). Refreshes the trash listing.
    /// Disk backend removes every `.N` version; idb removes its record.
    #[cfg_attr(not(desktop), allow(unused_variables))]
    fn purge_note(&mut self, path: String) {
        #[cfg(desktop)]
        {
            let Some(save) = &self.save else { return };
            let ok = match save.lock() {
                Ok(core) => core.rt.block_on(core.backend.purge_path(&path)).is_ok(),
                Err(_) => false,
            };
            if !ok {
                eprintln!("noter: purge {path} failed");
            }
            if self.trash_open {
                self.trash_load();
            }
        }
    }

    /// Empty the whole trash (`DiskBackend::purge`). Two-step confirm: the
    /// first press only arms the button ("Confirm?"), the second executes.
    /// Per-item hard delete lives in the trash context menu (`purge_note`),
    /// which uses the backend's per-path variant.
    #[cfg(desktop)]
    fn empty_trash(&mut self) {
        if !self.trash_confirm_empty {
            self.trash_confirm_empty = true;
            return;
        }
        let Some(save) = &self.save else { return };
        let ok = match save.lock() {
            Ok(core) => core.rt.block_on(core.backend.purge()).is_ok(),
            Err(_) => false,
        };
        self.trash_confirm_empty = false;
        if !ok {
            eprintln!("noter: purge trash failed");
            return;
        }
        self.trash_load();
    }

    // -- context menu / rename / directory actions ---------------------------

    /// Open the rename overlay pre-filled with the note's file name.
    fn begin_rename(&mut self, path: String) {
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        self.rename = Some(RenameData {
            old: path,
            edit: TextEdit::new(name),
            is_dir: false,
        });
    }

    /// Open the rename overlay for a directory (edits its last segment).
    fn begin_rename_dir(&mut self, dir: String) {
        let name = dir.rsplit('/').next().unwrap_or(&dir).to_string();
        self.rename = Some(RenameData {
            old: dir,
            edit: TextEdit::new(name),
            is_dir: true,
        });
    }

    /// Rename overlay Enter: compute the target path (directory kept) and
    /// apply it. An empty or taken name silently cancels nothing — the
    /// overlay already closed; the note keeps its old name.
    fn rename_confirm(&mut self) {
        let Some(r) = self.rename.take() else { return };
        let name = r.edit.text.trim().trim_end_matches(".md").to_string();
        if name.is_empty() {
            return;
        }
        if r.is_dir {
            if self.pending_dirs.iter().any(|d| *d == r.old) {
                self.rename_pending_dir(&r.old, &name);
            } else {
                self.rename_dir(&r.old, &name);
            }
            return;
        }
        let new_path = match parent_dir(&r.old) {
            Some(d) => format!("{d}/{name}.md"),
            None => format!("{name}.md"),
        };
        if new_path == r.old {
            return;
        }
        if self.notes.iter().any(|n| n.path == new_path) {
            return;
        }
        self.apply_rename(&r.old, &new_path);
    }

    /// Apply a single-note rename. Desktop: write the new path with the
    /// cached content, then soft-delete the old one (the backend has no
    /// rename primitive; the sync engine sees a create + tombstone, which
    /// its three-way merge handles like any other pair of changes).
    /// wasm/demo: in-memory only.
    fn apply_rename(&mut self, old: &str, new: &str) {
        let text = self
            .notes
            .iter()
            .find(|n| n.path == old)
            .map(|n| n.text.text.clone());
        let Some(text) = text else { return };
        #[cfg(not(desktop))]
        {
            // No disk backend: the rename is purely in-memory below.
            let _ = text;
        }
        #[cfg(desktop)]
        {
            let mut ok = false;
            if let Some(save) = &self.save {
                if let Ok(core) = save.lock() {
                    let w = core
                        .rt
                        .block_on(core.backend.write(new, text.as_bytes()))
                        .is_ok();
                    let d = core.rt.block_on(core.backend.delete(old)).is_ok();
                    ok = w && d;
                }
            }
            if !ok && self.save.is_some() {
                // A real backend refused the write; keep the cache honest.
                eprintln!("noter: rename {old} -> {new} failed");
                return;
            }
            // No backend (in-memory state, tests): the rename is purely
            // in-memory below, same as the wasm path.
        }
        self.finish_rename(old, new);
    }

    /// In-memory side of a rename: cache path, selection, tree, pending
    /// write, mtime cache and the edit-session lock.
    fn finish_rename(&mut self, old: &str, new: &str) {
        if let Some(n) = self.notes.iter_mut().find(|n| n.path == old) {
            n.path = new.to_string();
        }
        #[cfg(desktop)]
        if let Some(save) = &self.save {
            if let Ok(mut core) = save.lock() {
                if core.pending.as_ref().is_some_and(|p| p.path == old) {
                    core.pending = None;
                }
                if self.selected.as_deref() == Some(old) {
                    if let Some(n) = self.notes.iter().find(|n| n.path == new) {
                        core.resync(&n.text);
                    }
                }
            }
        }
        if self.selected.as_deref() == Some(old) {
            self.selected = Some(new.to_string());
        }
        if self.list_dir.as_deref() == Some(old) {
            self.list_dir = Some(new.to_string());
        }
        for e in self.mtimes.iter_mut() {
            if e.0 == old {
                e.0 = new.to_string();
            }
        }
        self.rebuild_tree();
        #[cfg(desktop)]
        if self.selected.as_deref() == Some(new) {
            if let Some(h) = &self.sync {
                lock_switch(h, Some(old.to_string()), Some(new.to_string()));
            }
        }
        self.reload_mtimes();
    }

    /// Rename a directory: rename every note under its prefix (directories
    /// themselves are implicit in note paths).
    fn rename_dir(&mut self, dir: &str, new_name: &str) {
        let new_name = new_name.trim().to_string();
        if new_name.is_empty() {
            return;
        }
        let prefix = format!("{dir}/");
        let under: Vec<String> = self
            .notes
            .iter()
            .map(|n| n.path.clone())
            .filter(|p| p.starts_with(&prefix))
            .collect();
        if under.is_empty() {
            return;
        }
        let new_dir = match parent_dir(dir) {
            Some(d) => format!("{d}/{new_name}"),
            None => new_name.to_string(),
        };
        let new_prefix = format!("{new_dir}/");
        // Refuse when any target path is already taken.
        let targets: Vec<String> = under
            .iter()
            .map(|p| format!("{new_prefix}{}", &p[prefix.len()..]))
            .collect();
        if targets
            .iter()
            .any(|t| self.notes.iter().any(|n| &n.path == t))
        {
            return;
        }
        for (old, new) in under.iter().zip(targets.iter()) {
            self.apply_rename(old, new);
        }
        // Move pending ghost children along with the real directory.
        let old_prefix = format!("{dir}/");
        let moved: Vec<(String, String)> = self
            .pending_dirs
            .iter()
            .filter(|d| d.starts_with(&old_prefix))
            .map(|d| (d.clone(), format!("{{new_prefix}}{}", &d[old_prefix.len()..])))
            .collect();
        if !moved.is_empty() {
            for (old_p, new_p) in moved {
                if let Some(d) = self.pending_dirs.iter_mut().find(|d| **d == old_p) {
                    *d = new_p;
                }
            }
            self.pending_dirs.sort();
            self.settings.pending_dirs = self.pending_dirs.clone();
            #[cfg(desktop)]
            save_settings(&self.settings);
        }
    }

    /// Move a directory (with all notes and ghost children under its
    /// prefix) into `dst` — the tree drag & drop (EdgeEver notebook move).
    /// `dst` is "" for the "All notes" root (moves to the top level).
    /// No-op when the target name is already taken.
    fn move_dir_into(&mut self, src: &str, dst: &str) {
        if src.is_empty() || src == dst {
            return;
        }
        // Never move a directory into its own descendant (a cycle).
        if dst == src || dst.starts_with(&format!("{src}/")) {
            return;
        }
        let leaf = src.rsplit_once('/').map(|(_, l)| l).unwrap_or(src);
        let new_dir = if dst.is_empty() {
            String::from(leaf)
        } else {
            format!("{dst}/{leaf}")
        };
        if new_dir == src {
            return;
        }
        let prefix = format!("{src}/");
        let has_real = self.notes.iter().any(|n| n.path.starts_with(&prefix));
        let has_ghost = self.pending_dirs.iter().any(|d| d.starts_with(&prefix) || d.as_str() == src);
        if !has_real && !has_ghost {
            return;
        }
        let new_prefix = format!("{new_dir}/");
        // Refuse when any target path is already taken.
        let under: Vec<String> = self
            .notes
            .iter()
            .map(|n| n.path.clone())
            .filter(|p| p.starts_with(&prefix))
            .collect();
        let targets: Vec<String> = under
            .iter()
            .map(|p| format!("{new_prefix}{}", &p[prefix.len()..]))
            .collect();
        if targets
            .iter()
            .any(|t| self.notes.iter().any(|n| &n.path == t))
        {
            return;
        }
        for (old, new) in under.iter().zip(targets.iter()) {
            self.apply_rename(old, new);
        }
        // Move ghost children along (a ghost for `src` itself becomes the
        // ghost of the moved location).
        let moved: Vec<(String, String)> = self
            .pending_dirs
            .iter()
            .filter(|d| **d == src || d.starts_with(&prefix))
            .map(|d| {
                let rest = if d.as_str() == src { String::new() } else { String::from(&d[prefix.len()..]) };
                (d.clone(), format!("{new_prefix}{rest}"))
            })
            .collect();
        if !moved.is_empty() {
            for (old_p, new_p) in moved {
                if let Some(d) = self.pending_dirs.iter_mut().find(|d| d.as_str() == old_p.as_str()) {
                    *d = new_p;
                }
            }
            self.pending_dirs.sort();
            self.settings.pending_dirs = self.pending_dirs.clone();
            #[cfg(desktop)]
            save_settings(&self.settings);
        }
    }

    /// Move a single note into `dst_dir` ("" = library root). The target is
    /// the same file name under the new directory; a name collision is
    /// refused (no-op), matching `move_dir_into`'s behaviour. `apply_rename`
    /// does the disk + cache work (create + tombstone on desktop).
    fn move_note_into(&mut self, note_path: &str, dst_dir: &str) {
        let Some(new_path) = move_note_target(note_path, dst_dir) else { return };
        if self.notes.iter().any(|n| n.path == new_path) {
            return;
        }
        self.apply_rename(note_path, &new_path);
    }

    /// Delete a directory: soft-delete every note under its prefix.
    fn delete_dir(&mut self, dir: &str) {
        #[cfg(desktop)]
        {
            let prefix = format!("{dir}/");
            let under: Vec<String> = self
                .notes
                .iter()
                .map(|n| n.path.clone())
                .filter(|p| p.starts_with(&prefix))
                .collect();
            for p in under {
                self.delete_note(&p);
            }
            // Drop pending ghost children under the deleted prefix (the
            // notes are already in the trash; nothing keeps the folder).
            if self.pending_dirs.iter().any(|d| *d == dir || d.starts_with(&prefix)) {
                self.pending_dirs
                    .retain(|d| *d != dir && !d.starts_with(&prefix));
                self.settings.pending_dirs = self.pending_dirs.clone();
                save_settings(&self.settings);
            }
        }
        #[cfg(not(desktop))]
        {
            let _ = dir;
        }
    }

    /// Delete from a context menu (no-op on wasm, where the demo library has
    /// no disk backend).
    #[cfg_attr(not(desktop), allow(unused_variables))]
    fn ctx_delete_note(&mut self, path: String) {
        #[cfg(desktop)]
        self.delete_note(&path);
    }

    /// Restore from a context menu / trash card (no-op on wasm).
    #[cfg_attr(not(desktop), allow(unused_variables))]
    fn ctx_restore_note(&mut self, path: String) {
        #[cfg(desktop)]
        self.restore_note(path);
    }

    // -- window shortcuts ------------------------------------------------------

    /// Ctrl+E: cycle Edit / Split / Preview (leaving Tasks / Settings views),
    /// mirroring the top-bar mode buttons.
    fn cycle_mode(&mut self) {
        self.todo_view = false;
        self.settings_open = false;
        self.mode = self.mode.next();
    }

    // -- Ctrl+K path-search panel ------------------------------------------

    /// Library paths matching the panel query (case-insensitive substring;
    /// an empty query lists every note). Sources the note cache so paths
    /// pulled by sync but never opened still appear.
    fn search_matches(&self) -> Vec<String> {
        let q = self.search_edit.text.trim().to_lowercase();
        self.notes
            .iter()
            .map(|n| n.path.clone())
            .filter(|p| q.is_empty() || p.to_lowercase().contains(&q))
            .collect()
    }

    /// Sidebar `Tree` selection → the list column scope. The "All notes"
    /// root clears the scope; a directory selects it; the `.trash` entry
    /// switches to the trash scope (loading its contents; a second click
    /// on an already-open trash scope toggles the section closed, the old
    /// row-press behaviour).
    fn tree_scope_select(&mut self, id: &str) {
        if id == ALL_KEY {
            self.list_dir = None;
        } else if id == ".trash" {
            if self.list_dir.as_deref() == Some(".trash") {
                #[cfg(desktop)]
                self.trash_toggle();
                #[cfg(not(desktop))]
                {
                    self.list_dir = None;
                }
            } else {
                #[cfg(desktop)]
                {
                    self.trash_open = true;
                    self.trash_confirm_empty = false;
                    self.trash_load();
                }
                self.list_dir = Some(String::from(".trash"));
            }
        } else {
            self.list_dir = Some(id.to_string());
        }
    }

    /// Sidebar `Tree` right-press: the context menu. The trash node has no
    /// menu; the "All notes" root only offers creating a new (root-level)
    /// notebook; directory rows carry the full menu. Desktop opens the
    /// native pop-up menu anchored at the cursor; wasm keeps the centered
    /// modal fallback.

    fn tree_row_menu(&mut self, id: &str, p: PointerPress, tx: &mut Tx) {
        if id == ".trash" {
            return;
        }
        self.dir_del_arm = false;
        self.card_del_arm = false;
        self.trash_del_arm = None;
        let (target, _) = tree_ctx_target(self, id);
        #[cfg(desktop)]
        {
            let menu = ctx_popup_menu(self, &target);
            let at = (p.x, p.y);
            tx.popup_menu(menu, p, move |st: &mut State, picked, tx: &mut Tx| {
                run_ctx_pick(st, target, picked, tx, at);
            });
        }
        #[cfg(not(desktop))]
        {
            let _ = (p, tx);
            self.ctx = Some(target);
        }
    }

    /// Does any note in the current list scope survive the live title
    /// filter? Used by the list column: notes whose *display title*
    /// contains the query case-insensitively.
    fn list_note_visible(&self, path: &str) -> bool {
        let q = self.list_filter.text.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        let title = self
            .notes
            .iter()
            .find(|n| n.path == path)
            .map(|n| note_title(&n.path, &n.text.text))
            .unwrap_or_else(|| path.to_owned());
        title.to_lowercase().contains(&q)
    }

    /// Enter / row press in the search panel: open the highlighted match
    /// and close the panel. An empty result list keeps the panel open.
    fn open_search_selection(&mut self) {        let matches = self.search_matches();
        let Some(path) = matches.get(self.search_sel.min(matches.len().saturating_sub(1))).cloned()
        else {
            return;
        };
        self.search_open = false;
        self.select_note(&path);
        // Follow the EdgeEver convention: opening from search focuses the
        // note's directory in the list column.
        self.list_dir = parent_dir(&path);
    }

    /// Ctrl+S: flush the pending debounced write immediately, bypassing the
    /// debounce wait. The trailing edit is snapshotted first, then the
    /// pending write lands on a background thread (no file I/O on the UI
    /// thread). No-op on wasm (no disk backend) and in demo fallback mode.
    #[cfg(desktop)]
    fn flush_pending_save(&mut self) {
        // Apply any plugin writes first so a same-path pending editor write
        // does not immediately clobber the plugin's content.
        self.drain_plugin_writes();
        self.snapshot_edits();
        // Plugin event hook: user-triggered save.
        crate::plugins::lock_plugins(&self.plugins)
            .on_event(noter_plugin_api::EventSubscription::SaveRequested);
        // The event dispatch may itself write through notes.write: drop the
        // pending editor write for any path a plugin just wrote.
        self.drain_plugin_writes();
        let Some(save) = &self.save else { return };
        let Ok(mut core) = save.lock() else { return };
        let Some(p) = core.pending.take() else { return };
        // The manual flush lands on disk now: keep the list column's
        // "Updated" sort truthful without a full re-stat.
        if let Some(e) = self.mtimes.iter_mut().find(|(q, _)| *q == p.path) {
            e.1 = unix_now();
        }
        let backend = Arc::clone(&core.backend);
        let rt = Arc::clone(&core.rt);
        drop(core);
        std::thread::spawn(move || {
            if let Err(e) = rt.block_on(backend.write(&p.path, p.text.as_bytes())) {
                eprintln!("noter: manual write {} failed: {e}", p.path);
            }
        });
    }

    /// wasm has no disk backend: nothing pending to flush.
    #[cfg(not(desktop))]
    fn flush_pending_save(&mut self) {}

    // -- desktop plugin scaffolding (M2, wasmtime host) ---------------------

    /// Toast text still inside its 3 s display window, if any.
    #[cfg(desktop)]
    fn toast(&self) -> Option<String> {
        let at = self.toast_at?;
        if at.elapsed() < crate::plugins::TOAST_TTL {
            self.toast_text.clone()
        } else {
            None
        }
    }

    /// Execute a plugin command through its wasmtime guest and show the
    /// toast (real wasm execution lands with the wasmtime host).
    #[cfg(desktop)]
    fn run_plugin_command(&mut self, plugin: String, title: String, id: String) {
        let cmd = noter_plugin_api::CommandDef { id, title, hotkey_hint: None };
        let title = crate::plugins::lock_plugins(&self.plugins).run_command(&plugin, &cmd);
        let msg = self.t().plugin_cmd_done(&title);
        // A command may write notes through notes.write: apply them to the
        // editor cache before the next view build.
        self.drain_plugin_writes();
        self.toast_text = Some(msg);
        self.toast_at = Some(Instant::now());
        self.plugins_menu_open = false;
    }

    // -- pane geometry (EdgeEver spec §2) ------------------------------------

    /// Persist the settings file (best-effort, desktop only). Used by the
    /// pane-geometry drags: width changes write through on pointer-up like
    /// EdgeEver's `save_widths`, not on every move frame.
    fn persist_settings(&mut self) {
        #[cfg(desktop)]
        save_settings(&self.settings);
        #[cfg(not(desktop))]
        {
            // wasm keeps geometry in memory only (no fs).
        }
    }

    /// Toggle the sidebar between the icon rail and the expanded pane.
    fn toggle_sidebar_collapsed(&mut self) {
        self.settings.sidebar_collapsed = !self.settings.sidebar_collapsed;
        self.persist_settings();
    }

    /// One sidebar-handle drag step: widths at or below
    /// [`SIDEBAR_COLLAPSE_AT`] fold the pane into the rail; anything above
    /// re-expands (and clamps) it.
    fn drag_sidebar_width(&mut self, target: f32) {
        if target <= crate::geometry::SIDEBAR_COLLAPSE_AT {
            self.settings.sidebar_collapsed = true;
        } else {
            self.settings.sidebar_collapsed = false;
            self.settings.sidebar_width = crate::geometry::clamp_sidebar_w(target);
        }
    }

    // -- settings page -------------------------------------------------------

    /// Mutate the settings and apply the live side effects that read them
    /// (writer debounce + SSE auto-sync gate), then persist on desktop.
    fn set_settings(&mut self, f: impl FnOnce(&mut Settings)) {
        f(&mut self.settings);
        #[cfg(desktop)]
        {
            if let Some(save) = &self.save {
                if let Ok(mut core) = save.lock() {
                    core.debounce = Duration::from_millis(self.settings.autosave_ms);
                }
            }
            if let Some(h) = &self.sync {
                h.auto_sync.store(self.settings.auto_sync, Ordering::Relaxed);
                h.interval_secs.store(interval_secs(self.settings.sync_interval), Ordering::Relaxed);
            }
            save_settings(&self.settings);
        }
    }

    #[cfg(not(desktop))]
    fn server_display(&self) -> String {
        self.t().wasm_server_na.to_string()
    }

    /// Save the AI section: copy the form fields into the settings and
    /// persist on desktop. An empty key field keeps the stored key.
    fn save_ai_settings(&mut self) {
        self.settings.ai_base_url = self.ai_base_edit.text.trim().to_string();
        self.settings.ai_model = self.ai_model_edit.text.trim().to_string();
        let key = self.ai_key_edit.text.clone();
        if !key.is_empty() {
            // The keyring is the store of record on desktop; the settings
            // field only mirrors the key in memory (never written to
            // JSON). On wasm there is no keyring: memory only.
            self.settings.ai_key = String::from(&key);
            #[cfg(desktop)]
            crate::secure_store::save_ai_key(&key);
            // Never echo the key back into the input.
            self.ai_key_edit = TextEdit::new(String::new());
        }
        #[cfg(desktop)]
        save_settings(&self.settings);
    }

    // -- desktop sync (all cfg'd out on wasm) ------------------------------

    /// Fire the plugin event hook after a successful sync round.
    #[cfg(desktop)]
    fn plugins_sync_event(h: &SyncHandles) {
        crate::plugins::lock_plugins(&h.plugins)
            .on_event(noter_plugin_api::EventSubscription::SyncCompleted);
    }

    /// Snapshot of the shared sync UI state, if sync is wired up.
    #[cfg(desktop)]
    fn sync_ui_snapshot(&self) -> Option<SyncUi> {
        self.sync.as_ref().and_then(|h| h.ui.lock().ok().map(|g| g.clone()))
    }

    /// Dispatch a press from the sync chip.
    #[cfg(desktop)]
    fn sync_press(&mut self, _act: SyncPress) {
        // The chip navigates to the settings Sync section (the old
        // connection panel is superseded by it).
        self.sync_panel = false;
        self.settings_tab = crate::settings::TAB_SYNC;
        self.settings_open = true;
    }

    /// Kick one sync round on a background thread (no-op while one runs).
    #[cfg(desktop)]
    fn desktop_sync_now(&mut self) {
        // A manual sync re-arms the remote-change prompts dismissed earlier
        // this session.
        self.remote_dismissed.clear();
        let Some(h) = self.sync.clone() else { return };
        std::thread::spawn(move || run_sync(&h));
    }

    /// Login on a background thread: build a fresh client for the given
    /// server, POST /api/auth/login, and on success store the client (its
    /// clones share the token) in the core, then run a first sync round.
    /// On success the session (email + base URL + token) is stored in
    /// the OS keyring; a keyring failure keeps it in memory only.
    #[cfg(desktop)]
    fn desktop_login(&mut self) {
        let Some(h) = self.sync.clone() else { return };
        let server = {
            let raw = self.sync_server.text.trim().trim_end_matches('/').to_string();
            if raw.is_empty() { DEFAULT_SERVER.to_string() } else { raw }
        };
        let email = self.sync_email.text.trim().to_string();
        let pass = self.sync_pass.text.clone();
        if email.is_empty() || pass.is_empty() {
            if let Ok(mut ui) = h.ui.lock() {
                ui.login_error = Some(String::from(self.t().enter_email_and_password));
            }
            return;
        }
        let t = self.t();
        let login_failed_prefix = t.login_failed_prefix;
        let signing_in = t.signing_in;
        if let Ok(mut ui) = h.ui.lock() {
            ui.login_error = Some(String::from(signing_in));
        }
        std::thread::spawn(move || {
            let fail = |msg: String| {
                if let Ok(mut ui) = h.ui.lock() {
                    ui.login_error = Some(msg);
                }
            };
            let client = match SyncClient::new(&server) {
                Ok(c) => c,
                Err(e) => return fail(format!("{login_failed_prefix}{e}")),
            };
            if let Err(e) = h.rt.block_on(client.login(&email, &pass)) {
                return fail(format!("{login_failed_prefix}{e}"));
            }
            // Capture the token before the client moves into the core.
            // Some() is guaranteed after a successful login.
            let token = client.token().unwrap_or_default();
            let session = h
                .core
                .lock()
                .map(|core| core.session_id.clone())
                .unwrap_or_default();
            client.set_lock_session(Some(&session));
            {
                let mut core = match h.core.lock() {
                    Ok(c) => c,
                    Err(_) => return,
                };
                core.client = client;
                core.base_url = String::from(&server);
            }
            // Best-effort persist (email + base URL + token); a keyring
            // failure keeps the session in memory only.
            crate::secure_store::save_sync(&crate::secure_store::SyncCreds {
                email: String::from(&email),
                base_url: String::from(&server),
                token,
            });
            if let Ok(mut ui) = h.ui.lock() {
                ui.email = Some(email);
                ui.login_error = None;
                ui.error = None;
            }
            // First sync right after login (pulls the server library down).
            run_sync(&h);
        });
    }

    /// Logout: swap in a fresh tokenless client (the SSE watcher's next
    /// connect attempt then no-ops) and clear the shared UI state.
    #[cfg(desktop)]
    fn desktop_logout(&mut self) {
        // Forget the stored session (best-effort).
        crate::secure_store::clear_sync();
        let Some(h) = self.sync.clone() else { return };
        // Release any held edit-session lock before dropping the session
        // (background thread; failure just lets the lock expire).
        lock_release_held(&h);
        if let Ok(mut core) = h.core.lock() {
            // SyncClient::new only fails on a bad reqwest builder config,
            // which a previously working base_url rules out in practice; on
            // the (impossible) failure path we keep the old client.
            if let Ok(fresh) = SyncClient::new(&core.base_url) {
                let session = core.session_id.clone();
                fresh.set_lock_session(Some(&session));
                core.client = fresh;
            }
        }
        if let Ok(mut ui) = h.ui.lock() {
            *ui = SyncUi::default();
        }
        self.sync_panel = false;
    }

    /// Reload the library from disk after a sync: pick up pulled/conflict
    /// files and rebuild the tree. Open notes keep their in-memory edits
    /// (only new paths are read; existing entries are never clobbered).
    /// Fires the plugin `NoteChanged` event when new notes appeared.
    #[cfg(desktop)]
    fn refresh_library(&mut self) {
        let Some(h) = &self.sync else { return };
        let md: Vec<String> = {
            let core = match h.core.lock() {
                Ok(c) => c,
                Err(_) => return,
            };
            match core.rt.block_on(core.backend.list()) {
                Ok(paths) => paths.into_iter().filter(|p| p.ends_with(".md")).collect(),
                Err(_) => return,
            }
        };
        let mut added = false;
        for path in &md {
            if self.notes.iter().any(|n| &n.path == path) {
                continue;
            }
            added = true;
            let core = match h.core.lock() {
                Ok(c) => c,
                Err(_) => return,
            };
            if let Ok(bytes) = core.rt.block_on(core.backend.read(path)) {
                if let Ok(text) = String::from_utf8(bytes) {
                    self.notes.push(NoteDoc {
                        path: path.clone(),
                        text: TextEdit::new(text),
                    });
                }
            }
        }
        self.rebuild_tree();
        self.reload_mtimes();
        if added {
            crate::plugins::lock_plugins(&self.plugins)
                .on_event(noter_plugin_api::EventSubscription::NoteChanged);
        }
    }

    /// Apply plugin note writes to the UI note cache: replace the open
    /// editor's `TextEdit` for the written path (so the editor shows the
    /// plugin's content), drop any debounced pending write for it (the
    /// writer thread must not clobber the plugin write with stale editor
    /// content) and re-baseline the revision when the affected note is
    /// selected. Runs on the UI thread during the view build.
    #[cfg(desktop)]
    fn drain_plugin_writes(&mut self) {
        let writes = {
            let p = crate::plugins::lock_plugins(&self.plugins);
            p.take_plugin_writes()
        };
        if writes.is_empty() {
            return;
        }
        for (path, content) in writes {
            if let Some(note) = self.notes.iter_mut().find(|n| n.path == path) {
                note.text = TextEdit::new(content.clone());
                if let Some(save) = &self.save {
                    if let Ok(mut core) = save.lock() {
                        if core.pending.as_ref().is_some_and(|p| p.path == path) {
                            core.pending = None;
                        }
                        if self.selected.as_deref() == Some(path.as_str()) {
                            core.resync(&note.text);
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Remote change awareness: pulled paths -> auto reload / banners (desktop).
// ---------------------------------------------------------------------------

/// Decision for a pulled path whose note is currently cached in the UI.
#[cfg(desktop)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PullDecision {
    /// Editor already matches disk (or the file is not open): nothing to do.
    Keep,
    /// No unsaved edits: swap the editor content to the new disk version.
    Reload,
    /// Unsaved edits diverge from the new disk content: ask with a banner.
    Banner,
}

/// Pure decision core for [`poll_remote_changes`]: a pulled path matters only
/// when the cached editor text differs from the new disk content, and the
/// user's unsaved edits (a pending debounced write) turn the reload into a
/// prompt instead of a silent swap.
#[cfg(desktop)]
fn pull_decision(editor_text: &str, disk_text: &str, unsaved: bool) -> PullDecision {
    if editor_text == disk_text {
        PullDecision::Keep
    } else if unsaved {
        PullDecision::Banner
    } else {
        PullDecision::Reload
    }
}

/// Reverse [`next_conflict_path`] (sync-executor): map a materialized
/// conflict copy `<stem>.conflict-N.<ext>` back to its original path
/// `<stem>.<ext>`. `None` when the path is not a conflict copy.
#[cfg(desktop)]
fn conflict_base(path: &str) -> Option<String> {
    let at = path.find(".conflict-")?;
    let after = &path[at + ".conflict-".len()..];
    let dot = after.find('.')?;
    Some(format!("{}{}", &path[..at], &after[dot..]))
}

/// Poll hook (runs on the UI thread at the start of a frame, woken by the
/// sync threads through the window waker): drain the pulled-path queue the
/// last sync round left in [`SyncUi`], refresh the library/tree, then apply
/// each pulled path to the open notes:
/// - conflict copy of a cached note -> banner naming the copy;
/// - cached note without unsaved edits and differing from disk -> silent
///   reload (also covers the selected note: seamless update);
/// - cached note with a pending unsaved write -> banner with Reload/Dismiss;
/// - anything else (not cached) was already loaded by the library refresh.
/// Returns true when visible state changed so the frame commits.
#[cfg(desktop)]
fn poll_remote_changes(s: &mut State) -> bool {
    let Some(h) = s.sync.clone() else { return false };
    let pulled: Vec<String> = match h.ui.lock() {
        Ok(mut ui) => std::mem::take(&mut ui.pulled_paths),
        Err(_) => return false,
    };
    if pulled.is_empty() {
        return false;
    }
    // New and conflict files land in the library cache + tree silently.
    s.refresh_library();
    let mut changed = false;
    for path in pulled {
        if s.remote_dismissed.iter().any(|d| d == &path) {
            continue;
        }
        // A materialized conflict copy: banner on the original note.
        if let Some(base) = conflict_base(&path) {
            if s.notes.iter().any(|n| n.path == base)
                && !s.remote_banners.iter().any(|b| b.path == base)
            {
                s.remote_banners.push(RemoteBanner {
                    path: base,
                    conflict_copy: Some(path),
                });
                changed = true;
            }
            continue;
        }
        let Some(disk) = s.read_note_text(&path) else { continue };
        let Some(note) = s.notes.iter_mut().find(|n| n.path == path) else {
            continue;
        };
        let unsaved = s
            .save
            .as_ref()
            .and_then(|save| save.lock().ok())
            .map(|core| core.pending.as_ref().is_some_and(|p| p.path == path))
            .unwrap_or(false);
        match pull_decision(&note.text.text, &disk, unsaved) {
            PullDecision::Keep => {}
            PullDecision::Reload => {
                note.text = TextEdit::new(disk);
                changed = true;
            }
            PullDecision::Banner => {
                if !s.remote_banners.iter().any(|b| b.path == path) {
                    s.remote_banners.push(RemoteBanner { path, conflict_copy: None });
                    changed = true;
                }
            }
        }
    }
    // A reloaded selected note must re-baseline the save core (fresh
    // TextEdit revision) so opening state never schedules a stale write.
    if changed {
        s.rebaseline_reloaded();
    }
    changed
}

impl State {
    /// Read a note file from the disk backend (empty string on failure).
    #[cfg(desktop)]
    fn read_note_text(&self, path: &str) -> Option<String> {
        let save = self.save.as_ref()?;
        let core = save.lock().ok()?;
        let bytes = core.rt.block_on(core.backend.read(path)).ok()?;
        String::from_utf8(bytes).ok()
    }

    /// After reloads in a poll pass: drop any pending write for reloaded
    /// paths (the writer thread must not clobber the pulled content with
    /// stale editor text) and re-baseline the revision of a reloaded
    /// selected note.
    #[cfg(desktop)]
    fn rebaseline_reloaded(&mut self) {
        let Some(save) = &self.save else { return };
        let selected = self.selected.clone();
        let notes = &self.notes;
        if let Ok(mut core) = save.lock() {
            for note in notes {
                if core.pending.as_ref().is_some_and(|p| p.path == note.path) {
                    continue;
                }
                if selected.as_deref() == Some(note.path.as_str()) {
                    core.resync(&note.text);
                }
            }
        }
    }

    /// Banner "Reload": swap the note's editor content to the disk version
    /// (the remote copy already uploaded by the other side; unsaved edits
    /// were kept and are flushed by the normal save flow) and close it.
    #[cfg(desktop)]
    fn remote_reload(&mut self, path: &str) {
        let Some(disk) = self.read_note_text(path) else { return };
        if let Some(note) = self.notes.iter_mut().find(|n| n.path == path) {
            note.text = TextEdit::new(disk);
        }
        if let Some(save) = &self.save {
            if let Ok(mut core) = save.lock() {
                if core.pending.as_ref().is_some_and(|p| p.path == path) {
                    core.pending = None;
                }
                if self.selected.as_deref() == Some(path) {
                    if let Some(note) = self.notes.iter().find(|n| n.path == path) {
                        core.resync(&note.text);
                    }
                }
            }
        }
        self.remote_banners.retain(|b| b.path != path);
    }

    /// Banner "Dismiss": this session stops prompting for the path (until
    /// the next manual sync clears the set).
    #[cfg(desktop)]
    fn remote_dismiss(&mut self, path: String) {
        self.remote_dismissed.push(path.clone());
        self.remote_banners.retain(|b| b.path != path);
    }
}
/// with Markdown-style markers; code spans keep backticks.
/// Flatten `Inline` segments to a display string. Inline emphasis is rendered
/// with Markdown-style markers; code spans keep backticks.
fn inline_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for i in inlines {
        match i {
            Inline::Text { text, bold, italic, strikethrough, code } => {
                let (pre, post) = match (bold, italic, strikethrough) {
                    (true, true, _) => ("***", "***"),
                    (true, false, false) => ("**", "**"),
                    (false, true, false) => ("*", "*"),
                    (false, false, true) => ("~~", "~~"),
                    _ => ("", ""),
                };
                if *code {
                    out.push('`');
                }
                out.push_str(pre);
                out.push_str(text);
                out.push_str(post);
                if *code {
                    out.push('`');
                }
            }
            Inline::Link { inlines, .. } => out.push_str(&inline_text(inlines)),
            Inline::Image { alt, .. } => out.push_str(&format!("[image:{alt}]")),
        }
    }
    out
}

/// Flatten `Inline` segments to a display string plus per-range style spans
/// (EdgeEver `editor-code-mermaid.css`: inline `code` gets a mono family and
/// a muted tint; bold/italic/strikethrough keep their Markdown-marker text
/// but gain the matching glyph weight/decoration). Offsets are byte ranges
/// into the returned string, which `El::spans` paints over the static text.
fn inline_text_and_spans(inlines: &[Inline], tk: TokenTable) -> (String, Vec<Span>) {
    let mut out = String::new();
    let mut spans = Vec::new();
    fn walk(out: &mut String, spans: &mut Vec<Span>, tk: &TokenTable, inlines: &[Inline]) {
        for i in inlines {
            match i {
                Inline::Text { text, bold, italic, strikethrough, code } => {
                    let (pre, post) = match (bold, italic, strikethrough) {
                        (true, true, _) => ("***", "***"),
                        (true, false, false) => ("**", "**"),
                        (false, true, false) => ("*", "*"),
                        (false, false, true) => ("~~", "~~"),
                        _ => ("", ""),
                    };
                    let start = out.len();
                    if *code {
                        out.push('`');
                    }
                    out.push_str(pre);
                    out.push_str(text);
                    out.push_str(post);
                    if *code {
                        out.push('`');
                    }
                    let end = out.len();
                    // Inline code: mono family + muted tint over the whole
                    // `` `code` `` run (EdgeEver colors just the inner text;
                    // the backticks stay plain here).
                    if *code {
                        spans.push(Span::new(start, end).mono().color(tk.text_secondary));
                    }
                }
                Inline::Link { inlines, .. } => walk(out, spans, tk, inlines),
                Inline::Image { alt, .. } => out.push_str(&format!("[image:{alt}]")),
            }
        }
    }
    walk(&mut out, &mut spans, &tk, inlines);
    (out, spans)
}

/// Render a parsed `Document` (or any block slice) into preview children,
/// appending to `body` and returning it.
fn render_blocks(    body: rune::El,
    tk: TokenTable,
    blocks: &[Block],
    tab_width: u8,
) -> rune::El {
    let mut body = body;
    for b in blocks {
        body = render_block(body, tk, b, tab_width);
    }
    body
}

fn render_block(body: rune::El, tk: TokenTable, b: &Block, tab_width: u8) -> rune::El {
    match b {
        Block::Heading { level, inlines } => {
            let line = inline_text(inlines);
            // EdgeEver `editor-prose.css`: h1 1.875em/650, h2 1.5em/600,
            // h3 1.25em/600 over a ~15 pt body. Absolute pt sizes with the
            // pre-block top margin approximated by per-heading pb (the
            // preview column's gap carries the bottom spacing).
            let (size, weight) = match level {
                1 => (27.0, 650.0), // 1.875em over 14.4 pt body
                2 => (21.0, 600.0), // 1.5em
                _ => (17.5, 600.0), // 1.25em
            };
            let bottom = match level {
                1 => 13.0, // 0.9rem
                2 => 9.0,  // 0.65rem
                _ => 8.0,  // 0.55rem
            };
            body.child(text(line).font(TextStyle::new(size, weight))
                .color(tk.text).pb(bottom).wrap())
        }
        Block::Paragraph { inlines } => {
            let (line, spans) = inline_text_and_spans(inlines, tk);
            body.child(
                text(line)
                    // `TextStyle::lh` is an absolute point height (see
                    // `TextStyle::line_px`), not a multiplier: 14 pt text at
                    // 1.65x needs ~23 pt, not 1.65 pt (1.65 pt stacked every
                    // line). 1.65x is EdgeEver's `--editor-body-line-height`.
                    .font(TextStyle::new(14.0, 400.0).lh(23.0))
                    .spans(spans)
                    .color(tk.text)
                    .wrap(),
            )
        }
        Block::CodeBlock { language, code, .. } => {
            // EdgeEver `editor-code-mermaid.css` pre: rounded 8 px, 1 px
            // slate-300/60 hairline border, slate-50/75 surface (tk.muted),
            // padding 0.9rem 1rem ≈ 14/16 pt. Monospace family so the
            // tab-width preference (`El::mono_tab_columns`) governs tabs.
            let tab = std::num::NonZeroU8::new(tab_width.max(1))
                .expect("tab width is clamped to >= 1");
            let mut col = col().gap(4.0)
                .pl(16.0).pr(16.0).py(14.0)
                .radius(radius::SM)
                .fill(tk.muted).border(1.0, tk.border);
            if let Some(lang) = language {
                col = col.child(text(lang.clone()).font(type_::LABEL)
                    .color(tk.text_secondary));
            }
            col = col.child(text(code.clone()).font(TextStyle::new(13.0, 400.0).mono())
                .mono_tab_columns(tab)
                .color(tk.text)
                .wrap());
            body.child(col)
        }
        Block::List { ordered, start, items } => {
            let mut list = col().gap(6.0).pl(24.0);
            for (i, item) in items.iter().enumerate() {
                let (prefix, done) = match item.task {
                    Some(done) => {
                        // Task marker kept as text, but with a trailing space
                        // so the checkbox glyph reads as separate from the
                        // content (EdgeEver grid gap 0.55rem); checked text
                        // stays dimmed.
                        let mark = if done { "☑  " } else { "☐  " };
                        (String::from(mark), Some(done))
                    }
                    None => {
                        let mark = if *ordered {
                            format!("{}. ", *start + i as u64)
                        } else {
                            String::from("• ")
                        };
                        (mark, None)
                    }
                };
                let line = format!("{prefix}{}", inline_text(&list_item_text(item)));
                let mut entry = text(line.clone())
                    // Absolute line height: 14 pt * 1.65 ≈ 23 pt.
                    .font(TextStyle::new(14.0, 400.0).lh(23.0))
                    .wrap();
                match done {
                    // Checked tasks: muted + strikethrough (EdgeEver taskList
                    // `[data-checked="true"]`).
                    Some(true) => entry = entry.color(tk.text_secondary)
                        .strike(prefix.len(), line.len(), None),
                    Some(false) => entry = entry.color(tk.text),
                    None => entry = entry.color(tk.text_secondary),
                }
                list = list.child(entry);
            }
            body.child(list)
        }
        Block::BlockQuote { blocks } => {
            // EdgeEver `editor-code-mermaid.css` blockquote: a **filled card**
            // (radius 6 px = radius::SM, padding 0.75rem 1rem ≈ 12/16 pt, muted surface)
            // with **no left bar** — the earlier left-rule style is gone.
            let mut inner = col().gap(6.0);
            inner = render_blocks(inner, tk, blocks, tab_width);
            body.child(el().pl(16.0).pr(16.0).py(12.0)
                .radius(radius::SM)
                .fill(tk.muted)
                .child(inner))
        }
        Block::Table { rows, .. } => {
            // Mockup table: hairline outer border, muted header row with
            // bold text, hairline row separators. Cell alignment is ignored
            // (rune has no per-cell column alignment layout).
            let mut tbl = col().key("table").w_full().radius(radius::SM)
                .border(1.0, tk.border);
            let last = rows.len().saturating_sub(1);
            for (ri, row_data) in rows.iter().enumerate() {
                let mut r = row().key(format!("trow-{ri}")).w_full();
                if row_data.header {
                    r = r.fill(tk.muted);
                }
                for (ci, cell) in row_data.cells.iter().enumerate() {
                    r = r.child(
                        el().key(format!("tcell-{ri}-{ci}")).grow(1.0).min_w(0.0)
                            .px(12.0).py(6.0)
                            .child(text(inline_text(&cell.inlines))
                                .font(TextStyle::new(13.5,
                                    if row_data.header { 600.0 } else { 400.0 }))
                                .color(tk.text)
                                .wrap()),
                    );
                }
                if ri != last {
                    r = r.border_sides([0.0, 0.0, 1.0, 0.0], tk.border);
                }
                tbl = tbl.child(r);
            }
            body.child(tbl)
        }
        Block::ThematicBreak => {
            // EdgeEver hr: a 1 px hairline with vertical breathing room on
            // both sides (the earlier no-op rendering left `---` invisible).
            body.child(col().key("hr-wrap").pt(6.0).pb(6.0)
                .child(el().key("hr").h(1.0).w_full().fill(tk.border)))
        }
    }
}

/// Concatenate the plain text of a list item's first-level blocks.
fn list_item_text(item: &ListItem) -> Vec<Inline> {
    let mut out = Vec::new();
    for b in &item.blocks {
        if let Block::Paragraph { inlines } = b {
            out.extend(inlines.iter().cloned());
        }
    }
    out
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    // Catch the trailing edit on rebuilds too: the lens may run before the
    // runtime applies the change, and Split/Preview rebuild whenever the
    // editor text they render changes.
    #[cfg(desktop)]
    s.snapshot_edits();

    // Theme resolution: settings page theme preference — 1 force light,
    // 2 force dark, 0 follow system; the resolved Light/Dark base table is
    // then overridden by the selected theme pack (a pack wins over the
    // built-in preference), applying app-wide through the single TokenTable
    // every view consumes.
    let dark = match s.settings.theme {
        1 => false,
        2 => true,
        _ => cx.system_dark(),
    };
    // Menu requests can fire from event handlers that hold no tokens, so the
    // resolved appearance is mirrored onto the state for them (Cell: the view
    // only holds `&State`).
    s.dark.set(dark);
    // Accent resolution: the settings-page 主色调 preset (None = built-in
    // accent); the preset wins over theme packs, each base resolves its own
    // light/dark variant hex. Unknown persisted ids fall back to None.
    let accent = s.settings.accent.as_deref()
        .and_then(|id| theme::accent_preset_color(id, dark));
    let tk = theme::effective_tokens(dark, s.settings.theme_pack.as_deref(), &s.theme_packs, accent);
    let [top, right, bottom, left] = cx.safe_area();

    col().w_full().h_full().fill(tk.background)
        .pt(top).pr(right).pb(bottom).pl(left)
        .child(top_bar(s, tk))
        .children(plugins_overlay(s, tk).map(|o| el().key("plugins-host").w_full().pb(6.0).child(o)))
        .children(s.search_open.then(|| search_overlay(s, tk)))
        .children(remote_banners_overlay(s, tk).map(|o| el().key("banners-host").w_full().pb(6.0).child(o)))
        .children(lock_banner_overlay(s, tk).map(|o| el().key("lock-host").w_full().pb(6.0).child(o)))
        .children(if s.settings_open {
            // settings page fills the main area (sidebar tree kept).
            Some(el().key("settings").grow(1.0).h_full()
                .child(settings_pane(s, tk, dark)))
        } else if s.todo_view {
            // Todo aggregate view fills the main area (sidebar tree kept).
            Some(el().key("todos").grow(1.0).h_full().child(todo_pane(s, tk, dark)))
        } else {
            // Window-width driven collapse priority (small windows): the
            // outline folds first, then the preview pane hides, then the note
            // list narrows — the tree column is always present.
            let (win_w, _) = cx.window_size();
            // EdgeEver column geometry (spec §2): the sidebar is drag-resizable
            // (180–420, 56px rail when collapsed), the list 300–800 clamped so
            // the editor keeps >= 640; both via 6px drag handles.
            let sidebar_collapsed = s.settings.sidebar_collapsed;
            let sidebar_eff =
                crate::geometry::sidebar_effective_w(sidebar_collapsed, s.settings.sidebar_width);
            let list_w = crate::geometry::clamp_list_w(s.settings.list_width, win_w, sidebar_eff);
            let outline_open = win_w >= 1200.0 && s.outline_open;
            let show_preview = win_w >= 1040.0 && s.mode != Mode::Edit;
            Some(row().key("workspace").w_full().grow(1.0).min_h(0.0)
                .child(if sidebar_collapsed {
                    el().key("sidebar-rail").w(sidebar_eff).h_full()
                        .child(sidebar_rail(s, tk))
                } else {
                    el().key("sidebar").w(sidebar_eff).h_full()
                        .child(sidebar(s, tk))
                })
                .children(if !sidebar_collapsed {
                    Some(pane_resize_handle(
                        "sidebar-handle",
                        1.0,
                        |st: &mut State| {
                            if st.settings.sidebar_collapsed {
                                crate::geometry::SIDEBAR_RAIL_W
                            } else {
                                st.settings.sidebar_width
                            }
                        },
                        |st: &mut State, target: f32| st.drag_sidebar_width(target),
                        tk,
                    ))
                } else {
                    None
                })
                .child(el().key("note-list").w(list_w).h_full()
                    .child(notes_list_pane(s, tk)))
                .child(pane_resize_handle(
                    "list-handle",
                    -1.0,
                    |st: &mut State| st.settings.list_width,
                    move |st: &mut State, target: f32| {
                        st.settings.list_width =
                            crate::geometry::clamp_list_w(target, win_w, sidebar_eff);
                    },
                    tk,
                ))
                .children(if s.mode != Mode::Preview {
                    Some(el().key("editor").grow(1.0).min_w(0.0).h_full()
                        .child(editor_pane(s, tk)))
                } else {
                    None
                })
                .children(if show_preview {
                    Some(el().key("preview").grow(1.0).min_w(0.0).h_full()
                        .child(preview_pane(s, tk)))
                } else {
                    None
                })
                // The AI chat panel docks as a right-hand column; it never
                // replaces the tree column.
                .children(ai_column(s, tk))
                .child(outline_rail(s, tk, outline_open)))
        })
        .children(ctx_overlay(s, tk).map(|o| el().key("ctx-host").w_full().pb(6.0).child(o)))
        .children(new_menu_overlay(s, tk).map(|o| el().key("new-menu-host").w_full().pb(6.0).child(o)))
        // Mounted at the root column level, exactly like `search_overlay`
        // (the search host pattern): the overlays resolve `absolute(0,0)
        // .w_full().h_full()` against the window-sized root, so the dimmed
        // backdrop covers the whole window and the card centers on screen.
        // Wrapping them in a plain flow host (the old "rename-host" el)
        // still let the absolute child escape to the root — but left the
        // host itself as a zero-content flow row at the column's end, and
        // the card's `modal(true, ..)` light-dismiss intercepted input
        // while the card painted at the bottom of the window.
        .children(rename_overlay(s, tk))
        .children(mkdir_overlay(s, tk))
}

/// A 6px-wide column-resize hot zone between two panes (EdgeEver spec §2:
/// `w-1.5` handles with `cursor-col-resize` and a hover divider highlight).
///
/// `start` reads the width the drag begins from (stored in `Drag::data`);
/// `apply` writes the dragged width (start ± travel, per `dir`); writes
/// happen live on Move, and the settings file persists once on pointer-up
/// (`State::persist_settings`), like EdgeEver's `save_widths`.
fn pane_resize_handle(
    key: &'static str,
    dir: f32,
    start: impl Fn(&mut State) -> f32 + 'static,
    apply: impl Fn(&mut State, f32) + 'static,
    tk: TokenTable,
) -> El {
    el().key(key).w(6.0).h_full()
        .cursor(rune::Cursor::ResizeColumn)
        .fill(Color::TRANSPARENT)
        .hover(tk.selection)
        .hover_motion(hover_in(), hover_out())
        .on_drag(move |st: &mut State, d: &mut Drag, tx: &mut Tx| {
            tx.instant();
            match d.phase {
                Phase::Down => d.data = start(st),
                Phase::Move => apply(st, d.data + dir * d.dx),
                Phase::Up => st.persist_settings(),
            }
        })
}

/// Collapsed sidebar: the 56px icon rail (EdgeEver spec §2/§3). The tree and
/// the search box are hidden; the New-note action shrinks to the 32px
/// round brand-green FAB (still opening the type menu on desktop), and a
/// chevron button at the bottom re-expands the pane.
fn sidebar_rail(s: &State, tk: TokenTable) -> El {
    let t = s.t();
    #[cfg(desktop)]
    let dark_now = s.dark.get();
    let fab = el().key("rail-new-fab").w(32.0).h(32.0)
        .radius(16.0).center()
        .fill(tk.accent)
        .hover_brightness(1.08).hover_motion(hover_in(), hover_out())
        .press_scale(0.97).press_motion(hover_in(), hover_out())
        .on_press(move |st: &mut State, tx: &mut Tx| {
            #[cfg(desktop)]
            {
                let t = st.t();
                let menu = crate::theme_styled(
                    PopupMenu::new()
                        .item(PopupItem::new("new-note", t.new_note))
                        .item(PopupItem::new("new-root-dir", t.new_note_root_dir)),
                    dark_now,
                );
                tx.popup_menu(menu, "rail-new-fab", |st: &mut State, picked, _| {
                    match picked {
                        Some("new-note") => st.create_note_in(st.current_dir()),
                        Some("new-root-dir") => st.begin_new_dir(String::new()),
                        _ => {}
                    }
                });
            }
            #[cfg(not(desktop))]
            {
                let _ = tx;
                st.new_menu_open = !st.new_menu_open;
            }
        })
        .child(text("+").key("rail-new-fab-glyph").font(TextStyle::new(16.0, 700.0))
            .color(tk.on_accent));
    let expand = text("»").key("rail-expand").font(TextStyle::new(14.0, 600.0))
        .color(tk.text_secondary).px(10.0).py(8.0).radius(radius::SM)
        .hover(row_hover(tk)).hover_motion(hover_in(), hover_out())
        .on_press(|st: &mut State| st.toggle_sidebar_collapsed());
    col().key("sidebar-rail-col").w_full().h_full()
        .fill(tk.card).border_sides([0.0, 1.0, 0.0, 0.0], tk.border)
        .center_y().py(12.0).gap(12.0)
        .child(fab)
        .child(text(t.section_notebooks).key("rail-tree-glyph").font(type_::LABEL)
            .color(tk.text_secondary))
        .child(el().key("rail-spacer").grow(1.0))
        .child(expand)
}

/// Top bar: brand wordmark, mode switcher (segmented group), sync status
/// capsule, entry pills on the right — per design mockups/workspace.html.
fn top_bar(s: &State, tk: TokenTable) -> El {
    let t = s.t();
    // Brand: a small neutral charcoal "book" mark + the bold wordmark. Rune
    // has no SVG icon set; the mark approximates the mockup's book glyph
    // (EdgeEver brand rule: the wordmark is neutral, green stays on the
    // New-note button only).
    let book_mark = el().key("brand-mark").w(15.0).h(12.0)
        .corners([3.0, 6.0, 6.0, 3.0]).border(1.5, tk.text);
    let mode_label = |mode: Mode| match mode {
        Mode::Edit => t.edit,
        Mode::Split => t.split,
        Mode::Preview => t.preview_mode,
    };
    let mode_button = |mode: Mode, active: bool| {
        text(mode_label(mode)).key(mode_label(mode)).font(type_::LABEL)
            .color(if active { tk.on_primary } else { tk.text_secondary })
            .px(12.0).py(5.0)
            .fill(if active { tk.primary } else { Color::TRANSPARENT })
            .hover(if active { tk.primary } else { tk.muted })
            .hover_motion(hover_in(), hover_out())
            .on_press(move |st: &mut State| {
                st.mode = mode;
                st.todo_view = false;
                st.settings_open = false;
            })
    };
    // Bordered pill entries (the mockup's `.topbar-link`): Todo, Settings.
    // Active state is the neutral charcoal pill (EdgeEver: active nav rows
    // use the sidebar-selection surface + slate-950 text), not brand green.
    let pill = |label: &'static str, key: &'static str, active: bool, press: fn(&mut State)| {
        text(label).key(key).font(type_::LABEL)
            .color(if active { tk.text } else { tk.text_secondary })
            .px(12.0).py(5.0).radius(radius::SM)
            .fill(if active { tk.selection } else { Color::TRANSPARENT })
            .border(1.0, if active { tk.text_secondary } else { tk.border })
            .hover_border(tk.text_secondary)
            .hover_motion(hover_in(), hover_out())
            .on_press(press)
    };
    row().key("topbar").w_full().h(52.0).px(16.0).gap(16.0).center_y()
        .fill(tk.card)
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        // Sidebar collapse toggle (EdgeEver spec §2: expand/collapse also
        // via the top bar): a neutral icon button before the brand mark.
        .child(text("☰")
            .key("sidebar-toggle").font(TextStyle::new(15.0, 600.0))
            .color(tk.text_secondary).px(8.0).py(6.0).radius(radius::SM)
            .hover(row_hover(tk)).hover_motion(hover_in(), hover_out())
            .on_press(|st: &mut State| st.toggle_sidebar_collapsed()))
        .child(row().key("brand").gap(8.0).center_y()
            .child(book_mark)
            .child(text("noter").font(TextStyle::new(16.0, 700.0)).color(tk.text)))
        // Workspace-exclusive controls: the mode segment and the
        // Tasks/AI/Plugins entries only make sense over the workspace, so
        // they unmount while the Settings page is the exclusive view
        // (EdgeEver parity: its settings route shows no editor chrome).
        // The sidebar toggle and brand stay (the tree column is kept), and
        // the Settings pill doubles as the close/back control.
        .children((!s.settings_open).then(|| row().key("mode-group").gap(0.0)
            .radius(radius::SM).border(1.0, tk.border)
            .child(mode_button(Mode::Split, !s.todo_view && s.mode == Mode::Split))
            .child(mode_button(Mode::Edit, !s.todo_view && s.mode == Mode::Edit))
            .child(mode_button(Mode::Preview, !s.todo_view && s.mode == Mode::Preview))))
        // (The sync status chip moved into the sidebar head per the
        // EdgeEver reference layout.)
        .child(el().key("spacer").grow(1.0))
        .children((!s.settings_open).then(|| pill(t.tasks, "todos-entry", s.todo_view,
            |st: &mut State| { st.todo_view = true; st.settings_open = false; })))
        .children((!s.settings_open).then(|| ai_entry(s, tk)))
        .children((!s.settings_open).then(|| plugins_entry(s, tk)))
        .child(pill(t.settings_btn, "settings-entry", s.settings_open,
            |st: &mut State| st.settings_open = !st.settings_open))
}

/// Right end of the top bar: live sync status on desktop, static marker on
/// wasm. Design mockup's `.sync-status` capsule: a colored dot + label on the
/// muted surface. Desktop chip actions: open the panel / retry / manual sync
/// / refresh. The syncing dot pulses through rune-motion's opacity loop
/// (`LoopSpec::opacity`); Reduce Motion holds it at the calm full opacity.
#[cfg(desktop)]
fn sync_area(s: &State, tk: TokenTable) -> El {
    let t = s.t();
    let chip = |label: String, dot: Color, pulsing: bool, act: SyncPress| {
        let mut dot_el = el().key("sync-dot").w(8.0).h(8.0).radius(4.0).fill(dot);
        if pulsing {
            dot_el = dot_el.looping(LoopSpec::opacity(1.6, 0.0, 1.0, 0.35));
        }
        row().key("sync").center_y().gap(6.0)
            .px(12.0).py(5.0).radius(radius::SM)
            .fill(tk.muted).border(1.0, tk.border)
            .hover_border(tk.text_secondary)
            .hover_motion(hover_in(), hover_out())
            .on_press(move |st: &mut State| st.sync_press(act))
            .child(dot_el)
            .child(text(label).font(type_::LABEL).color(tk.text_secondary).truncate())
    };
    let Some(ui) = s.sync_ui_snapshot() else {
        return chip(t.local_library.to_string(), tk.text_secondary, false, SyncPress::OpenSyncTab);
    };
    if ui.syncing {
        chip(String::from(t.syncing), tk.text_secondary, true, SyncPress::OpenSyncTab)
    } else if ui.error.is_some() {
        chip(String::from(t.sync_failed_retry), tk.danger, false, SyncPress::OpenSyncTab)
    } else if ui.sse_live {
        // Live remote-change sync connected (design's "SSE live" state);
        // press for a manual round.
        chip(String::from(t.sse_live), tk.sync_ok, false, SyncPress::OpenSyncTab)
    } else if let (Some(rep), Some(at)) = (&ui.report, ui.at_unix) {
        let removed = rep.deleted_local + rep.deleted_remote;
        chip(
            t.sync_report(rep.pushed, rep.pulled, removed, rep.conflicts, &fmt_clock(at)),
            tk.sync_ok,
            false,
            SyncPress::OpenSyncTab,
        )
    } else if let Some(email) = &ui.email {
        chip(t.click_to_sync(email), tk.sync_ok, false, SyncPress::OpenSyncTab)
    } else {
        chip(String::from(t.sync_chip), tk.text_secondary, false, SyncPress::OpenSyncTab)
    }
}

/// wasm keeps the static status marker (green = synced).
#[cfg(not(desktop))]
fn sync_area(s: &State, tk: TokenTable) -> El {
    row().key("sync").center_y().gap(6.0)
        .px(12.0).py(5.0).radius(radius::SM)
        .fill(tk.muted).border(1.0, tk.border)
        .child(el().key("sync-dot").w(8.0).h(8.0).radius(4.0).fill(tk.sync_ok))
        .child(text(s.t().synced).font(type_::LABEL).color(tk.text_secondary))
}

/// Banner cards for remote changes touching open notes, stacked in a column
/// under the top bar (desktop only; wasm has no sync). Reload swaps the
/// note's content to the disk version; Dismiss silences the path until the
/// next manual sync.
#[cfg(desktop)]
fn remote_banners_overlay(s: &State, tk: TokenTable) -> Option<El> {
    if s.remote_banners.is_empty() {
        return None;
    }
    let t = s.t();
    let mut body = col().key("remote-banners").w_full().gap(8.0);
    for (i, b) in s.remote_banners.iter().enumerate() {
        let msg = match &b.conflict_copy {
            Some(copy) => t.banner_conflict(&b.path, copy),
            None => t.banner_reload(&b.path),
        };
        let reload_path = b.path.clone();
        let dismiss_path = b.path.clone();
        body = body.child(
            row().key(format!("remote-banner-{i}")).w_full().gap(8.0).center_y()
                .padding(8.0).radius(radius::SM).fill(tk.card)
                .child(text(msg).key(format!("remote-banner-msg-{i}"))
                    .font(type_::LABEL).color(tk.text).wrap())
                .child(el().key(format!("remote-banner-spacer-{i}")).grow(1.0))
                .child(text(t.reload).key(format!("remote-banner-reload-{i}"))
                    .font(type_::LABEL).color(tk.text).px(10.0).py(4.0)
                    .radius(radius::SM).fill(tk.selection)
                    .on_press(move |st: &mut State| st.remote_reload(&reload_path)))
                .child(text(t.dismiss).key(format!("remote-banner-dismiss-{i}"))
                    .font(type_::LABEL).color(tk.text_secondary).px(10.0).py(4.0)
                    .on_press(move |st: &mut State| st.remote_dismiss(dismiss_path.clone()))),
        );
    }
    Some(body)
}

#[cfg(not(desktop))]
fn remote_banners_overlay(_s: &State, _tk: TokenTable) -> Option<El> {
    None
}

/// Warning banner when an edit-session lock on the open note is held by
/// someone else: local editing stays allowed, the server just rejects
/// pushes for the path (desktop only; wasm has no sync).
#[cfg(desktop)]
fn lock_banner_overlay(s: &State, tk: TokenTable) -> Option<El> {
    let t = s.t();
    let ui = s.sync_ui_snapshot()?;
    let blocked = ui.lock_blocked.clone()?;
    let holder = ui
        .lock_holder_email
        .clone()
        .unwrap_or_else(|| String::from(t.another_session));
    Some(
        row().key("lock-banner").w_full().gap(8.0).center_y()
            .padding(8.0).radius(radius::SM).fill(tk.card)
            .child(
                text(t.lock_banner(&blocked, &holder))
                .key("lock-banner-msg")
                .font(type_::LABEL)
                .color(tk.danger)
                .wrap(),
            ),
    )
}

#[cfg(not(desktop))]
fn lock_banner_overlay(_s: &State, _tk: TokenTable) -> Option<El> {
    None
}

use settings::{group_card, preference_row, preference_row_with_icon_color};

/// Settings page (EdgeEver `SettingsPane` parity, rebuilt to its design
/// language): a header (icon + page title), a left icon-tab navigation
/// (`aside.w-52`: 12 px label rows, selected row on the neutral selection
/// surface) and a right content area with the active tab's group cards.
/// Sections not present in noter (connectors, templates, speech, sharing…)
/// are omitted; sync/data fold into General ([`settings::TABS`]).
#[allow(clippy::too_many_lines)]
fn settings_pane(s: &State, tk: TokenTable, dark: bool) -> El {
    let t = s.t();
    let active = s.settings_tab.min(settings::TABS.len() - 1);

    // Left navigation (EdgeEver `aside.w-52`): icon + label rows, the
    // selected row on the neutral selection surface with primary text.
    let mut nav = col().key("settings-nav").w(168.0).gap(2.0);
    for item in settings::TABS {
        let selected = item.key == active;
        let icon = (item.icon)();
        nav = nav.child(
            row().key(format!("settings-tab-{}", item.key)).w_full().gap(10.0)
                .center_y().px(10.0).py(7.0).radius(radius::SM)
                .fill(if selected { tk.selection } else { Color::TRANSPARENT })
                .hover(if selected { tk.selection } else { row_hover(tk) })
                .hover_motion(hover_in(), hover_out())
                .on_press(move |st: &mut State| {
                    st.settings_tab = item.key;
                    st.set_settings(|_| {})
                })
                .child(el::icon(icon, 14.0).color(if selected { tk.text } else { tk.text_secondary }))
                .child(text((item.label)(t)).key(format!("settings-tab-label-{}", item.key))
                    .font(type_::LABEL)
                    .color(if selected { tk.text } else { tk.text_secondary })),
        );
    }

    // Right content: only the active tab's section(s) mount.
    let content = match active {
        settings::tab::GENERAL => settings_tab_general(s, tk, dark),
        settings::tab::EDITING => settings_tab_editing(s, tk, dark),
        settings::tab::ACCOUNT => settings_tab_account(s, tk, dark),
        settings::tab::AI => settings_tab_ai(s, tk, dark),
        settings::tab::PLUGINS => settings_tab_plugins(s, tk, dark),
        settings::tab::SHORTCUTS => settings_tab_shortcuts(s, tk, dark),
        _ => settings_tab_about(s, tk, dark),
    };

    // Header (EdgeEver header): icon + page title + close affordance.
    let header = row().key("settings-head").w_full().gap(10.0).center_y()
        .child(el::icon(icons::user::get(), 16.0).color(tk.text))
        .child(text(t.settings_title).key("settings-title")
            .font(settings::PAGE_TITLE).color(tk.text))
        .child(el().key("settings-head-spacer").grow(1.0))
        .child(text(t.close).key("settings-close").font(type_::LABEL)
            .color(tk.text_secondary).px(10.0).py(4.0).radius(radius::SM)
            .hover(row_hover(tk)).hover_motion(hover_in(), hover_out())
            .on_press(|st: &mut State| st.settings_open = false));

    col().key("settings-pane").w_full().h_full().padding(8.0).gap(8.0)
        .radius(radius::SM).fill(tk.background)
        .child(header)
        .child(row().key("settings-columns").w_full().grow(1.0).min_h(0.0).gap(settings::GROUP_GAP)
            .child(nav)
            .child(el().key("settings-scroll").w_full().grow(1.0).min_h(0.0).shrink()
                .child(content.scroll(ScrollSpec { stick_bottom: false }).shrink().min_h(0.0))))
}

// ---------------------------------------------------------------------------
// EdgeEver preference-row builders (design language ported from
// `.verify-edgeever` PreferenceCard.tsx / settings-ui.ts): rows of icon +
// title + optional description + right control inside group cards with
// hairline dividers; real Switches, popup-driven selects, unified inputs.
// ---------------------------------------------------------------------------

/// One labeled static value row: muted info icon + label + the value on
/// the right in the secondary text color (EdgeEver info row).
fn info_row(key: &'static str, icon: IconSource, label: &'static str, value: String, tk: &TokenTable) -> El {
    preference_row(key, icon, String::from(label), None,
        text(value).key(format!("{key}-value"))
            .font(settings::ITEM_TITLE).color(tk.text_secondary).wrap().shrink(),
        tk)
}

/// One labeled text input row (EdgeEver Select-trigger width: the 320 px
/// right column, `sm:w-80`), unified input styling.
fn input_row(key: &'static str, icon: IconSource, label: &'static str, edit: &TextEdit,
    lens: fn(&mut State) -> &mut TextEdit, tk: &TokenTable) -> El {
    preference_row(key, icon, String::from(label), None,
        text_input(edit, type_::BODY).key(format!("{key}-input"))
            .w(320.0).h(36.0).px(10.0)
            .radius(radius::SM)
            .fill(tk.control_track).border(1.0, tk.border)
            .color(tk.text).on_edit(lens),
        tk)
}

/// An EdgeEver Select row: title on the left, a 320 px trigger on the
/// right showing the current value + caret. Desktop: pressing opens the
/// native popup menu (`Tx::popup_menu`, themed by `theme_styled`); wasm
/// has no shell popup, so the trigger cycles through the options.
fn select_row(key: &'static str, icon: IconSource, label: &'static str,
    options: Vec<String>, cur: usize, pick: fn(&mut State, usize), tk: &TokenTable, dark: bool) -> El {
    preference_row(key, icon, String::from(label), None,
        select_trigger(key, options, cur, pick, tk, dark), tk)
}

/// Just the select's trigger control (the 320px pill): for rows whose
/// title/description are built by an outer `preference_row` (language and
/// theme-pack rows carry a description; nesting a full `select_row` inside
/// another row collapsed the text column to one glyph per line).
fn select_trigger(key: &'static str, options: Vec<String>, cur: usize,
    pick: fn(&mut State, usize), tk: &TokenTable, dark: bool) -> El {
    let value = options.get(cur).cloned().unwrap_or_default();
    let trigger = row().key(format!("{key}-trigger")).w(320.0).h(36.0).px(10.0).gap(6.0)
        .center_y()
        .radius(radius::SM)
        .fill(tk.card).border(1.0, tk.border)
        .hover_border(tk.text_secondary).hover_motion(hover_in(), hover_out())
        .press_scale(0.98).press_motion(hover_in(), hover_out())
        .child(text(value).key(format!("{key}-value")).font(type_::LABEL)
            .color(tk.text).wrap().shrink())
        .child(el().key(format!("{key}-spacer")).grow(1.0))
        .child(el::icon(IconSource::from(&rune_kit::glyphs::CHEVRON_DOWN), 12.0)
            .color(tk.text_secondary));
    let trigger = {
        #[cfg(desktop)]
        {
            if popup_menu_supported() {
                trigger.on_press(move |_st: &mut State, tx: &mut Tx| {
                    let mut menu = theme_styled(PopupMenu::new(), dark);
                    for (i, o) in options.iter().enumerate() {
                        menu = menu.item(PopupItem::new(format!("{key}-opt-{i}"), o.to_string())
                            .checked(i == cur));
                    }
                    tx.popup_menu(menu, format!("{key}-trigger"), move |st: &mut State, picked, _| {
                        if let Some(p) = picked {
                            if let Some(idx) = p.rsplit_once("-opt-").and_then(|(_, b)| b.parse::<usize>().ok()) {
                                pick(st, idx);
                            }
                        }
                    });
                })
            } else {
                // Native popups unsupported (Linux): cycle like wasm.
                cycle_trigger(trigger, options, cur, pick)
            }
        }
        #[cfg(not(desktop))]
        {
            let _ = dark;
            cycle_trigger(trigger, options, cur, pick)
        }
    };
    trigger
}

/// Cycle fallback for platforms without native popup menus: each press
/// moves to the next option (the trigger keeps showing the current value).
fn cycle_trigger(trigger: El, options: Vec<String>, cur: usize, pick: fn(&mut State, usize)) -> El {
    trigger.on_press(move |st: &mut State| {
        let next = if options.is_empty() { 0 } else { (cur + 1) % options.len() };
        pick(st, next);
    })
}

/// A real Switch in the web appearance (rune-kit `Switch::web`), tinted to
/// the neutral `primary` token, never the brand accent. The kit draws
/// hover/press stretch and the thumb slide animation.
fn switch_control(key: &'static str, on: bool, dark: bool, primary: Color,
    toggle: impl Fn(&mut Settings) + 'static) -> El {
    let k = rune_kit::Kit::neutral(dark);
    rune_kit::Switch::new(on)
        .key(key)
        .web()
        .track_on_color(primary)
        .on_toggle(move |st: &mut State| st.set_settings(&toggle))
        .build(&k)
}

/// An action "button" styled as EdgeEver's outline Button: bordered pill
/// with a hover wash; `danger` renders the red destructive style (sign
/// out, empty trash).
fn action_link(key: &'static str, label: &'static str, danger: bool, tk: &TokenTable, act: fn(&mut State)) -> El {
    text(String::from(label)).key(key)
        .font(type_::LABEL)
        .color(if danger { tk.danger } else { tk.text })
        .px(12.0).py(5.0)
        .radius(radius::SM)
        .border(1.0, if danger { tk.danger } else { tk.border })
        .hover(tk.hover)
        .hover_motion(hover_in(), hover_out())
        .on_press(act)
}

/// The accent swatch row control (built-in pill + one swatch per preset).
fn accent_swatch_control(s: &State, tk: &TokenTable, dark: bool) -> El {
    let g = &s.settings;
    let mut swatches = row().key("set-accent-pills").gap(6.0).center_y()
        .child(text(s.t().builtin).key("set-accent-default").font(type_::LABEL)
            .color(if g.accent.is_none() { tk.text } else { tk.text_secondary })
            .px(8.0).py(3.0).radius(radius::SM)
            .fill(if g.accent.is_none() { tk.selection } else { Color::TRANSPARENT })
            .hover(row_hover(*tk))
            .hover_motion(hover_in(), hover_out())
            .on_press(|st: &mut State| st.set_settings(|gg| gg.accent = None)));
    for p in theme::ACCENT_PRESETS {
        let id = p.id;
        let active = g.accent.as_deref() == Some(id);
        let swatch = theme::accent_preset_color(id, dark).unwrap_or(tk.accent);
        swatches = swatches.child(
            el().key(format!("set-accent-{id}")).w(22.0).h(22.0)
                .radius(radius::SM).fill(swatch)
                .border(if active { 2.0 } else { 1.0 },
                    if active { tk.text } else { tk.border })
                .hover_border(tk.text)
                .hover_motion(hover_in(), hover_out())
                .on_press(move |st: &mut State| {
                    st.set_settings(|gg| gg.accent = Some(String::from(id)))
                }));
    }
    swatches
}

// -- tab contents -----------------------------------------------------------

/// General tab: Interface group (theme / accent / fonts / language / packs)
/// and the Data & sync group (sync status, last-sync time, connection,
/// auto-sync, interval, conflict policy, data directory) — EdgeEver's
/// general + data tabs folded per noter's data model.
#[allow(clippy::too_many_lines)]
fn settings_tab_general(s: &State, tk: TokenTable, dark: bool) -> El {
    let t = s.t();
    let g = &s.settings;

    // -- Interface group ----------------------------------------------------
    let mut iface: Vec<El> = Vec::new();

    // Theme: Select row with the three-way choice.
    iface.push(select_row("set-theme", icons::sun::get(), t.theme,
        vec![String::from(t.follow_system), String::from(t.light), String::from(t.dark)],
        g.theme as usize,
        |st, i| st.set_settings(|g| g.theme = i as u8),
        &tk, dark));

    // Accent presets: swatch row on its own preference row. The row icon is
    // tinted with the *currently applied* accent (preset or built-in), so
    // picking a preset gives visible feedback right on this row — the rest
    // of the accent chrome (New-note button, rail FAB) lives in the sidebar,
    // which the settings page covers.
    let applied_accent = g.accent.as_deref()
        .and_then(|id| theme::accent_preset_color(id, dark))
        .unwrap_or(tk.accent);
    iface.push(preference_row_with_icon_color("set-accent", icons::palette::get(),
        applied_accent, String::from(t.accent_color), None,
        accent_swatch_control(s, &tk, dark), &tk));

    // Body font size.
    iface.push(select_row("set-body-font", icons::type_icon::get(), t.body_font,
        vec![String::from(t.small), String::from(t.medium), String::from(t.large)],
        g.body_font as usize,
        |st, i| st.set_settings(|g| g.body_font = i as u8),
        &tk, dark));

    // Language (self-describing native names, both languages).
    iface.push(preference_row("set-lang", icons::globe::get(),
        String::from(t.lang_label), Some(String::from(t.note_lang_font)),
        select_trigger("set-lang",
            vec![String::from("中文"), String::from("English")],
            g.lang as usize,
            |st, i| st.set_settings(|g| g.lang = i as u8),
            &tk, dark),
        &tk));

    // Theme packs (desktop): built-in + discovered packs; the contrast-gate
    // failures render as danger lines under the card.
    let pack_options = std::iter::once(String::from(t.builtin))
        .chain(s.theme_packs.iter().map(|p| p.name.clone()))
        .collect::<Vec<_>>();
    let cur_pack = match g.theme_pack.as_ref() {
        None => 0usize,
        Some(name) => s.theme_packs.iter().position(|p| p.name == *name).map(|i| i + 1).unwrap_or(0),
    };
    iface.push(preference_row("set-pack", icons::layers::get(),
        String::from(t.theme_pack), Some(String::from(t.note_theme_packs)),
        select_trigger("set-pack", pack_options, cur_pack,
        |st, i| {
            let name = if i == 0 { None } else { st.theme_packs.get(i - 1).map(|p| p.name.clone()) };
            st.set_settings(move |g| g.theme_pack = name);
        },
        &tk, dark), &tk));

    let mut general = group_card("set-iface", String::from(t.group_interface), iface, &tk);

    // -- Data & sync group ----------------------------------------------------
    let mut data: Vec<El> = Vec::new();

    #[cfg(desktop)]
    {
        let ui = s.sync_ui_snapshot().unwrap_or_default();

        // Sync status (from the chip state machine) + a pulse while syncing.
        let status = if ui.syncing {
            String::from(t.syncing)
        } else if let Some(err) = &ui.error {
            t.last_sync_failed(err)
        } else if ui.sse_live {
            String::from(t.sse_live)
        } else if let Some(email) = &ui.email {
            t.click_to_sync(email)
        } else if s.sync.is_some() {
            String::from(t.sync_chip)
        } else {
            String::from(t.local_library_mode)
        };
        data.push(preference_row("set-sync-status", icons::cloud::get(),
            String::from(t.sync_status), None,
            row().key("set-sync-status-side").gap(8.0).center_y()
                .child(text(status).key("set-sync-status-value")
                    .font(settings::ITEM_TITLE).color(tk.text_secondary).wrap().shrink())
                .children(if ui.syncing {
                    vec![el().key("set-sync-status-dot").w(8.0).h(8.0).radius(4.0)
                        .fill(tk.text_secondary)
                        .looping(LoopSpec::opacity(1.6, 0.0, 1.0, 0.35))]
                } else { Vec::new() }),
            &tk));

        // Last successful round's completion time.
        let last = ui.at_unix
            .map(fmt_date)
            .unwrap_or_else(|| String::from(t.never_synced));
        data.push(preference_row("set-sync-last", IconSource::from(&rune_kit::glyphs::CLOCK),
            String::from(t.last_sync_time), Some(String::from(t.sync_sec)),
            text(last).key("set-sync-last-value")
                .font(settings::ITEM_TITLE).color(tk.text_secondary),
            &tk));

        // Manual sync action when wired.
        if s.sync.is_some() {
            data.push(preference_row("set-sync-now", icons::refresh::get(),
                String::from(t.sync_now), None,
                action_link("set-sync-now-btn", t.sync_now, false, &tk,
                    |st: &mut State| st.desktop_sync_now()),
                &tk));
        }

        // Conflict copies found by past rounds, under the policy explainer.
        if !ui.conflict_paths.is_empty() {
            data.push(preference_row("set-sync-conflict-title",
                IconSource::from(&rune_kit::glyphs::FILE),
                String::from(t.conflict_files_title), None, el(), &tk));
            for (i, p) in ui.conflict_paths.iter().enumerate() {
                data.push(info_row("set-sync-conflict", IconSource::from(&rune_kit::glyphs::FILE),
                    t.conflict_files_title, p.clone(), &tk));
                let _ = i;
            }
        }

        // Connection: server + login form or the signed-in account.
        data.push(input_row("set-sync-server", icons::cloud::get(), t.server_address,
            &s.sync_server, |st| &mut st.sync_server, &tk));
        if let Some(email) = &ui.email {
            data.push(preference_row("set-sync-account", icons::user::get(),
                String::from(t.current_account), None,
                text(email.to_string()).key("set-sync-account-value")
                    .font(settings::ITEM_TITLE).color(tk.text_secondary),
                &tk));
            // Danger zone: red destructive sign-out row.
            data.push(preference_row("set-logout", icons::logout::get(),
                String::from(t.sign_out), None,
                action_link("set-logout-btn", t.sign_out, true, &tk,
                    |st: &mut State| st.desktop_logout()),
                &tk));
        } else {
            data.push(input_row("set-sync-email", icons::user::get(), t.email,
                &s.sync_email, |st| &mut st.sync_email, &tk));
            data.push(input_row("set-sync-pass", icons::key::get(), t.password,
                &s.sync_pass, |st| &mut st.sync_pass, &tk));
            data.push(preference_row("set-sync-login", icons::user::get(),
                String::from(t.sign_in), None,
                action_link("set-sync-login-btn", t.sign_in, false, &tk,
                    |st: &mut State| st.desktop_login()),
                &tk));
        }
        if let Some(err) = &ui.login_error {
            data.push(info_row("set-sync-login-err", IconSource::from(&rune_kit::glyphs::WARNING),
                t.sign_in, err.clone(), &tk));
        }
        // Server hint under the connection rows (EdgeEver muted note).
        data.push(preference_row("set-server-hint", IconSource::from(&rune_kit::glyphs::INFO),
            String::from(t.server_hint), None, el(), &tk));
    }

    // Conflict-policy explainer row (the sync engine keeps both copies).
    data.push(preference_row("set-conflict", IconSource::from(&rune_kit::glyphs::WARNING),
        String::from(t.conflict_policy), Some(String::from(t.conflict_policy_desc)),
        el(), &tk));

    // Auto-sync: a real Switch with a description.
    data.push(preference_row("set-auto-sync", icons::refresh::get(),
        String::from(t.auto_sync), Some(String::from(t.auto_sync_desc)),
        switch_control("set-auto-sync-sw", g.auto_sync, dark, tk.primary, |g| g.auto_sync = !g.auto_sync),
        &tk));

    // Sync interval.
    data.push(select_row("set-sync-interval", IconSource::from(&rune_kit::glyphs::CLOCK),
        t.sync_interval,
        vec![String::from(t.off), String::from("30 s"), String::from("1 min"), String::from("5 min")],
        g.sync_interval.min(3) as usize,
        |st, i| st.set_settings(|g| g.sync_interval = i as u8),
        &tk, dark));

    // Data directory: the path + an open-in-file-manager action (desktop).
    #[cfg(desktop)]
    {
        let home = noter_home();
        data.push(preference_row("set-sync-home", icons::folder::get(),
            String::from(t.data_directory), Some(String::from(t.data_dir_desc)),
            row().key("set-sync-home-side").gap(8.0).center_y()
                .child(text(home.display().to_string()).key("set-sync-home-path")
                    .font(type_::MONO_CAPTION).color(tk.text_secondary).wrap().shrink())
                .child(text(String::from(t.open_folder)).key("set-sync-home-open")
                    .font(type_::LABEL).color(tk.text)
                    .px(12.0).py(5.0).radius(radius::SM)
                    .border(1.0, tk.border).hover(tk.hover)
                    .hover_motion(hover_in(), hover_out())
                    .href(format!("file://{}", home.display()))),
            &tk));
    }
    #[cfg(not(desktop))]
    {
        data.push(info_row("set-sync-server", icons::cloud::get(), t.server_address,
            s.server_display(), &tk));
        data.push(info_row("set-sync-home", icons::folder::get(), t.data_directory,
            String::from(t.desktop_only), &tk));
    }

    general = general.child(group_card("set-data", String::from(t.group_data), data, &tk));
    general
}

/// Editing tab: editor group as one preference card (font size, autosave,
/// tab width, markdown decorations switch).
fn settings_tab_editing(s: &State, tk: TokenTable, dark: bool) -> El {
    let t = s.t();
    let g = &s.settings;
    let mut rows: Vec<El> = Vec::new();

    rows.push(select_row("set-editor-font", icons::type_icon::get(), t.font_size,
        vec![String::from(t.small), String::from(t.medium), String::from(t.large)],
        g.editor_font as usize,
        |st, i| st.set_settings(|g| g.editor_font = i as u8),
        &tk, dark));

    rows.push(select_row("set-autosave", IconSource::from(&rune_kit::glyphs::CLOCK),
        t.autosave_interval,
        vec![String::from("300 ms"), String::from("800 ms"), String::from("2000 ms")],
        match g.autosave_ms { 300 => 0, 2000 => 2, _ => 1 },
        |st, i| st.set_settings(|g| g.autosave_ms = [300, 800, 2000][i]),
        &tk, dark));

    rows.push(select_row("set-tab", icons::indent::get(), t.tab_width,
        vec![String::from("2"), String::from("4"), String::from("8")],
        match g.tab_width { 2 => 0, 8 => 2, _ => 1 },
        |st, i| st.set_settings(|g| g.tab_width = [2u8, 4, 8][i]),
        &tk, dark));

    // Markdown decorations: a real Switch with a description.
    rows.push(preference_row("set-wysiwyg", icons::wand::get(),
        String::from(t.markdown_deco), Some(String::from(t.note_editor)),
        switch_control("set-wysiwyg-sw", g.wysiwyg, dark, tk.primary, |g| g.wysiwyg = !g.wysiwyg),
        &tk));

    group_card("set-editor", String::from(t.group_editor), rows, &tk)
}

/// Account tab: avatar placeholder (initial monogram) + email display +
/// sign-out danger row (EdgeEver AccountInfoCard in noter's data model).
fn settings_tab_account(s: &State, tk: TokenTable, _dark: bool) -> El {
    let t = s.t();
    #[cfg(desktop)]
    let (email, signed_in) = match s.sync_ui_snapshot() {
        Some(ui) => match ui.email {
            Some(e) => (e, true),
            None => (String::from(t.not_signed_in), false),
        },
        None => (String::from(t.local_library_mode), false),
    };
    #[cfg(not(desktop))]
    let (email, signed_in) = (String::from(t.wasm_no_sync_account), false);

    let mut rows: Vec<El> = Vec::new();

    // Avatar placeholder: the email's initial in a neutral circle, next to
    // the address itself.
    let display_email = if email.is_empty() { String::from(t.email_hidden) } else { email.clone() };
    // Empty email → the "N" monogram placeholder (avatar_placeholder).
    let initial = if email.is_empty() {
        t.avatar_placeholder.chars().next().unwrap_or('N')
    } else {
        display_email.chars().next().unwrap_or('N').to_ascii_uppercase()
    };
    rows.push(preference_row("set-account", icons::user::get(),
        display_email.to_string(), None,
        el().key("set-account-avatar").w(36.0).h(36.0).radius(18.0)
            .fill(tk.selection).border(1.0, tk.border).center()
            .child(text(String::from(initial)).key("set-account-initial")
                .font(type_::TITLE).color(tk.text_secondary)),
        &tk));

    rows.push(info_row("set-account-status", icons::cloud::get(), t.sync_status,
        if signed_in { String::from(t.sse_live) } else { String::from(t.local_library_mode) },
        &tk));

    #[cfg(desktop)]
    if signed_in {
        rows.push(preference_row("set-logout", icons::logout::get(),
            String::from(t.sign_out), None,
            action_link("set-logout-btn", t.sign_out, true, &tk,
                |st: &mut State| st.desktop_logout()),
            &tk));
    }

    group_card("set-account-card", String::from(t.group_account), rows, &tk)
}

/// AI tab: base URL / model / key as unified preference rows,
/// saved to the local settings file (no plaintext echo of the key).
/// (`ai_provider` is kept in Settings for config-file compatibility but has
/// no runtime consumer, so it has no UI row.)
fn settings_tab_ai(s: &State, tk: TokenTable, _dark: bool) -> El {
    let t = s.t();
    let g = &s.settings;
    let mut rows: Vec<El> = Vec::new();

    rows.push(input_row("set-ai-base", icons::sparkle::get(), t.base_url,
        &s.ai_base_edit, |st| &mut st.ai_base_edit, &tk));
    rows.push(input_row("set-ai-model", icons::wand::get(), t.model,
        &s.ai_model_edit, |st| &mut st.ai_model_edit, &tk));
    rows.push(input_row("set-ai-key", icons::key::get(), t.api_key,
        &s.ai_key_edit, |st| &mut st.ai_key_edit, &tk));
    rows.push(info_row("set-ai-key-state", icons::key::get(), t.key_status,
        if g.ai_key.is_empty() { String::from(t.not_set) } else { String::from(t.set) },
        &tk));

    rows.push(preference_row("set-ai-save", icons::check::get(),
        String::from(t.save_ai), Some(String::from(t.note_ai)),
        action_link("set-ai-save-btn", t.save_ai, false, &tk,
            |st: &mut State| st.save_ai_settings()),
        &tk));

    group_card("set-ai-card", String::from(t.group_ai), rows, &tk)
}

/// Plugins tab (desktop): one row per discovered plugin with a real Switch
/// enable control and the permission badges as the row description; wasm
/// shows the explanatory note only.
#[cfg(desktop)]
fn settings_tab_plugins(s: &State, tk: TokenTable, dark: bool) -> El {
    let t = s.t();
    let p = crate::plugins::lock_plugins(&s.plugins);
    let mut rows: Vec<El> = Vec::new();

    if p.entries.is_empty() {
        rows.push(preference_row("set-plugins-empty", IconSource::from(&rune_kit::glyphs::INFO),
            String::from(t.no_plugins), None, el(), &tk));
    }
    for (i, e) in p.entries.iter().enumerate() {
        let name = e.manifest.name.clone();
        let enabled = e.enabled;
        let badges = e.permission_labels().iter()
            .map(|l| if l == "none" { String::from(t.perm_none) } else { l.clone() })
            .collect::<Vec<_>>()
            .join(", ");
        let k = rune_kit::Kit::neutral(dark);
        let sw = rune_kit::Switch::new(enabled)
            .key(format!("set-plugin-{i}-sw"))
            .web()
            .track_on_color(tk.primary)
            .on_toggle(move |st: &mut State| {
                crate::plugins::lock_plugins(&st.plugins).set_enabled(&name, !enabled);
            })
            .build(&k);
        rows.push(preference_row("set-plugin", IconSource::from(&rune_kit::glyphs::FILE_CODE),
            format!("{} v{}", e.manifest.name, e.manifest.version), Some(badges), sw, &tk));
    }
    for (i, err) in p.load_errors.iter().enumerate() {
        rows.push(info_row("set-plugin-err", IconSource::from(&rune_kit::glyphs::WARNING),
            t.plugins_sec, err.clone(), &tk));
        let _ = i;
    }
    rows.push(preference_row("set-plugins-note", IconSource::from(&rune_kit::glyphs::INFO),
        String::from(t.note_plugins), None, el(), &tk));

    group_card("set-plugins", String::from(t.group_plugins), rows, &tk)
}

/// Plugins tab on wasm.
#[cfg(not(desktop))]
fn settings_tab_plugins(s: &State, tk: TokenTable, _dark: bool) -> El {
    let t = s.t();
    group_card("set-plugins", String::from(t.group_plugins), vec![
        preference_row("set-plugins-note", IconSource::from(&rune_kit::glyphs::INFO),
            String::from(t.plugins_wasm_note), None, el(), &tk),
    ], &tk)
}

/// Shortcuts tab: a note about rebinding plans, then one static info row
/// per shortcut (the action as the row label, the key combo as the value) —
/// display only, no interactive affordance.
fn settings_tab_shortcuts(s: &State, tk: TokenTable, _dark: bool) -> El {
    let t = s.t();
    let mut rows: Vec<El> = Vec::new();
    rows.push(info_row("set-keys-rebind", IconSource::from(&rune_kit::glyphs::INFO),
        t.shortcuts_rebind_label, String::from(t.shortcuts_rebind_value), &tk));
    rows.push(info_row("set-keys-note", IconSource::from(&rune_kit::glyphs::INFO),
        t.shortcuts_note_label, String::from(t.shortcuts_note_value), &tk));
    for def in SHORTCUTS {
        let action = match def.label {
            "Ctrl+S" => t.key_save,
            "Ctrl+N" => t.key_new_note,
            "Ctrl+Shift+N" => t.key_new_dir,
            "Ctrl+F" => t.key_focus_search,
            "Ctrl+E" => t.key_cycle,
            "Ctrl+T" => t.key_tasks,
            "Ctrl+," => t.key_settings_page,
            "Ctrl+L" => t.key_toggle_task,
            "Ctrl+B" => t.key_bold,
            "Ctrl+I" => t.key_italic,
            "Ctrl+\\" => t.key_sidebar,
            _ => t.key_search,
        };
        rows.push(info_row("set-key", IconSource::from(&rune_kit::glyphs::KEYBOARD),
            action,
            format!("{} · {}", def.label, if def.bound { t.bound } else { t.unbound }),
            &tk));
    }
    group_card("set-keys", String::from(t.shortcuts_sec), rows, &tk)
}

/// System tab (EdgeEver "system" → noter "About"): version / description /
/// source rows.
fn settings_tab_about(s: &State, tk: TokenTable, _dark: bool) -> El {
    let t = s.t();
    let mut rows: Vec<El> = Vec::new();
    rows.push(info_row("set-about-ver", IconSource::from(&rune_kit::glyphs::INFO),
        t.version, env!("CARGO_PKG_VERSION").to_string(), &tk));
    rows.push(info_row("set-about-desc", IconSource::from(&rune_kit::glyphs::INFO),
        t.description, String::from(t.about_desc), &tk));
    rows.push(preference_row("set-about-url", icons::globe::get(),
        String::from(t.source), None,
        text(String::from("https://github.com/springeye/noter"))
            .key("set-about-url-value")
            .font(settings::ITEM_TITLE).color(tk.text_secondary).wrap().shrink()
            .href("https://github.com/springeye/noter"),
        &tk));
    group_card("set-about", String::from(t.about), rows, &tk)
}


/// Aggregated todo view (mockup todos.html): page header + segmented filter
/// group + per-file group cards with muted headers, hover rows and striken
/// done items, each row carrying its source line number.
#[allow(clippy::too_many_arguments)]
fn todo_pane(s: &State, tk: TokenTable, dark: bool) -> El {
    let t = s.t();
    let count_done = |notes: &[NoteDoc]| {
        notes.iter().map(|n| extract_tasks(&n.text.text)).flatten()
            .filter(|task| task.checked).count()
    };
    let count_all = |notes: &[NoteDoc]| {
        notes.iter().map(|n| extract_tasks(&n.text.text)).flatten().count()
    };
    let (done_total, all_total) = (count_done(&s.notes), count_all(&s.notes));

    // Segmented filter group: stone fill on the active segment.
    let mut filter_group = row().key("filter-group").gap(0.0)
        .radius(radius::SM).border(1.0, tk.border);
    for (f, label) in [
        (TaskFilter::All, t.filter_all),
        (TaskFilter::Open, t.filter_open),
        (TaskFilter::Done, t.filter_done),
    ] {
        let active = s.filter == f;
        filter_group = filter_group.child(
            text(label).key(label).font(type_::LABEL)
                .color(if active { tk.on_primary } else { tk.text_secondary })
                .px(16.0).py(8.0)
                .fill(if active { tk.primary } else { Color::TRANSPARENT })
                .hover(if active { tk.primary } else { tk.muted })
                .hover_motion(hover_in(), hover_out())
                .on_press(move |st: &mut State| st.filter = f),
        );
    }

    let mut body = col().key("todo-body").w_full().gap(16.0);
    let mut shown = 0usize;
    for note in &s.notes {
        let tasks = extract_tasks(&note.text.text);
        let visible: Vec<_> = tasks.iter()
            .filter(|task| match s.filter {
                TaskFilter::All => true,
                TaskFilter::Open => !task.checked,
                TaskFilter::Done => task.checked,
            })
            .collect();
        if visible.is_empty() {
            continue;
        }
        shown += visible.len();
        let done_in_note = tasks.iter().filter(|task| task.checked).count();
        let path = note.path.clone();
        // Group card: muted header (mono path + open/total pill), then rows.
        let mut group = col().key(format!("group-{path}")).w_full();
        group = group.child(
            row().key(format!("group-head-{path}")).w_full().px(16.0).py(8.0)
                .gap(8.0).center_y()
                .fill(tk.muted)
                .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
                .child(text(note.path.clone()).key(format!("group-title-{path}"))
                    .font(TextStyle::new(13.0, 400.0).mono())
                    .color(tk.text_secondary))
                .child(el().key(format!("group-spacer-{path}")).grow(1.0))
                .child(text(format!("{done_in_note} / {}", tasks.len()))
                    .key(format!("group-badge-{path}"))
                    .font(type_::LABEL).color(tk.text_secondary)
                    .px(10.0).py(2.0)
                    .radius(999.0).fill(tk.card).border(1.0, tk.border)),
        );
        let last_row = visible.len().saturating_sub(1);
        for (ri, task) in visible.iter().enumerate() {
            let line = task.line;
            let task_path = path.clone();
            let row_text = task.text.clone();
            // Only the checkbox toggles the task; the rest of the row
            // takes no press (no accidental toggles while selecting text).
            let mut task_row = row().key(format!("task-{path}-{line}")).w_full()
                .px(16.0).py(10.0).gap(8.0)
                .hover(row_hover(tk))
                .hover_motion(hover_in(), hover_out())
                .border_sides(if ri == last_row { [0.0; 4] } else { [0.0, 0.0, 1.0, 0.0] },
                    tk.border)
                .child({
                    // Real checkbox widget (rune-kit-core), tinted to the
                    // neutral palette: checked = charcoal fill + white mark
                    // (EdgeEver selection checkbox: `bg-slate-700
                    // text-white`), unchecked = card fill with the token
                    // border — not brand green, which stays single-use on
                    // the New-note button. Toggling rewrites `- [ ]` <->
                    // `- [x]` in the Markdown source through the same
                    // programmatic-edit path as Ctrl+L (autosave/snapshot
                    // hooks included).
                    let mut k = rune_kit::Kit::neutral(dark);
                    k.metrics.checkbox = Some(rune_kit::CheckboxColors {
                        fill: tk.primary,
                        border: tk.primary,
                        mark: tk.on_primary,
                        unchecked_fill: Some(tk.card),
                        unchecked_border: Some(tk.border),
                        size: 15.0,
                        radius: 3.0,
                        border_width: 1.0,
                    });
                    rune_kit::Checkbox::new(task.checked)
                        .on_toggle(move |st: &mut State| st.toggle_task(task_path.clone(), line))
                        .build(&k)
                })
                .child(text(row_text.clone()).key(format!("task-text-{path}-{line}"))
                    .font(type_::BODY)
                    .color(if task.checked { tk.text_secondary } else { tk.text })
                    .wrap()
                    .strike(0, if task.checked { row_text.len() } else { 0 }, None));
            if !task.tags.is_empty() {
                task_row = task_row.child(text(task.tags.iter()
                        .map(|tag| format!("#{tag}")).collect::<Vec<_>>().join(" "))
                    .key(format!("task-tags-{path}-{line}"))
                    .font(type_::SECTION).color(tk.text_secondary).wrap());
            }
            // Source line number, right-aligned (mockup `.todo-src`).
            task_row = task_row.child(el().key(format!("task-spacer-{path}-{line}")).grow(1.0))
                .child(text(format!("L{line}")).key(format!("task-src-{path}-{line}"))
                    .font(type_::SECTION).color(tk.text_secondary));
            group = group.child(task_row);
        }
        body = body.child(el().key(format!("group-card-{path}")).w_full()
            .radius(radius::SM).fill(tk.card).border(1.0, tk.border)
            .child(group));
    }

    if shown == 0 {
        body = body.child(text(match s.filter {
            TaskFilter::All => t.empty_all,
            TaskFilter::Open => t.empty_open,
            TaskFilter::Done => t.empty_done,
        }).key("todo-empty").font(type_::BODY).color(tk.text_secondary));
    }

    col().key("todo-pane").w_full().h_full().fill(tk.background)
        .child(col().key("todo-page").w_full().grow(1.0).min_h(0.0)
            .max_w(860.0)
            .padding(24.0).gap(16.0)
            .child(col().key("todo-head").w_full().gap(4.0)
                .child(text(t.tasks).key("todo-title")
                    .font(TextStyle::new(22.0, 700.0)).color(tk.text))
                .child(text(t.todo_subtitle).key("todo-subtitle")
                    .font(type_::LABEL).color(tk.text_secondary)))
            .child(row().key("filter-bar").w_full().gap(8.0).center_y()
                .child(filter_group)
                .child(text(format!("{done_total}/{all_total}"))
                    .key("todo-total-badge").font(type_::LABEL)
                    .color(tk.text_secondary)))
            .child(el().key("todo-scroll").w_full().grow(1.0).min_h(0.0)
                .child(body.scroll(ScrollSpec { stick_bottom: false }).shrink().min_h(0.0))))
}

/// Left pane: the notebook tree (EdgeEver convention) — an "All notes"
/// root, one row per directory (ghost rows for pending empty ones) and the
/// `.trash` entry. Notes never appear here: the middle column lists them.
/// Head, per the EdgeEver reference: sync status row, full-width brand-green
/// "New note ▾" button (dropdown: new note / new root directory), then the
/// search box (opens the Ctrl+K panel); the tree section carries a muted
/// "Notebooks" group title. The `.trash` node keeps the whole-trash
/// "Empty" button behind a two-step confirm (desktop).
fn sidebar(s: &State, tk: TokenTable) -> El {
    let t = s.t();
    // Sync status row: the same dot + label chip the top bar used, driven by
    // the same SyncUi state machine (moved here per the EdgeEver layout).
    let sync_row = row().key("sidebar-sync").w_full().px(16.0).py(8.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .child(sync_area(s, tk));
    // Full-width brand-green "New note" primary with a caret zone; pressing it
    // opens an anchored pop-up menu under the button (desktop: the native
    // `Tx::popup_menu` anchored to this element's `new-note-btn` key; wasm
    // keeps the centered modal fallback, since popup menus are a
    // macOS/Windows shell capability — see `popup_menu_supported()`).
    #[cfg(desktop)]
    let dark_now = s.dark.get();
    // Brand accent (paper-workshop amber): the single accent control. The
    // old EdgeEver green gradient is gone; a solid token fill keeps the
    // primary-button semantics (rune's `gradient(top, bottom)` would need a
    // second non-token color for the bright end).
    let accent_fill = tk.accent;
    let new_btn = row().key("new-note-btn").w_full().h(40.0).px(12.0).gap(6.0)
        .center_y().radius(radius::SM).fill(accent_fill)
        .hover_brightness(1.08).hover_motion(hover_in(), hover_out())
        .press_scale(0.97).press_motion(hover_in(), hover_out())
        .on_press(move |st: &mut State, tx: &mut Tx| {
            #[cfg(desktop)]
            {
                let t = st.t();
                let menu = crate::theme_styled(
                    PopupMenu::new()
                        .item(PopupItem::new("new-note", t.new_note))
                        .item(PopupItem::new("new-root-dir", t.new_note_root_dir)),
                    dark_now,
                );
                tx.popup_menu(menu, "new-note-btn", |st: &mut State, picked, _| {
                    match picked {
                        Some("new-note") => st.create_note_in(st.current_dir()),
                        Some("new-root-dir") => st.begin_new_dir(String::new()),
                        _ => {}
                    }
                });
            }
            #[cfg(not(desktop))]
            {
                let _ = tx;
                st.new_menu_open = !st.new_menu_open;
            }
        })
        .child(text(t.new_note).key("new-note").font(TextStyle::new(13.0, 600.0))
            // on_accent token: derived for ≥4.5:1 against the accent fill.
            .color(tk.on_accent))
        .child(el().key("new-note-spacer").grow(1.0))
        .child(text("▾").key("new-note-caret").font(type_::LABEL)
            .color(tk.on_accent));
    // Search box: a real text input styled as the mockup's sunken rounded
    // field — no outline stroke, just a subtle luminance sink into the
    // surface (`muted` token; amber-noise review item #5, the
    // representative borderless input) — click focuses it, typing filters
    // the tree live (the Ctrl+K panel stays available through the keyboard
    // shortcut).
    let search_box = row().key("search-box").w_full().h(32.0).px(12.0).center_y()
        .gap(6.0).radius(radius::SM).fill(tk.muted)
        .hover_border(tk.border)
        .hover_motion(hover_in(), hover_out())
        .child(text("⌕").key("search-glyph").font(type_::BODY)
            .color(tk.text_secondary))
        .child(text_input(&s.tree_filter, type_::BODY).key("search-tree-input")
            .label(t.tree_filter_input_label)
            .grow(1.0).min_w(0.0)
            .fill(Color::TRANSPARENT).color(tk.text)
            .placeholder(t.filter_notebooks_placeholder, tk.text_secondary)
            .on_edit(|st: &mut State| {
                // The Tree widget filters through its own model: applying
                // the live query here keeps the visible rows in sync.
                st.apply_tree_filter();
                &mut st.tree_filter
            }));
    let head = col().key("sidebar-head").w_full().gap(0.0)
        .child(sync_row)
        // EdgeEver: compact head — the search box sits right under the
        // "New note" button (px 16, py 12, gap 8).
        .child(col().key("sidebar-actions").w_full().px(16.0).py(12.0).gap(8.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
            .child(new_btn)
            .child(search_box));
    // The notebook rows render through the rune-kit `Tree` widget
    // (virtualised, keyboard-navigable, with chevrons + indent guides):
    // the tree derivation stays `build_tree` (`State::tree`), the model
    // mirrors it in `rebuild_tree_model`.
    let dark = s.dark.get();
    // A kit tinted to the noter palette: the Tree reads only a few palette
    // slots (row hover/selected fill, label, chevron and guide colours),
    // redirected to the app's resolved tokens.
    let mut k = rune_kit::Kit::neutral(dark);
    k.c.bg_base = tk.background;
    k.c.text_base = tk.text;
    k.c.text_muted = tk.text_secondary;
    k.c.icon_muted = tk.text_secondary;
    k.c.border_muted = tk.border;
    // Neutral kit accent: the tree's accent slot drives only its chevron /
    // focus ring tints; brand green stays single-use on the New-note button,
    // so the tree gets the neutral charcoal instead (EdgeEver batch A).
    k.c.text_accent = tk.primary;
    k.c.hover = row_hover(tk);
    let style = rune_kit::TreeStyle::from_kit(&k)
        .label(TextStyle::new(12.0, 500.0), tk.text, tk.text)
        .chevron_colors(tk.text_secondary, tk.text_secondary)
        .hover(row_hover(tk))
        .gap(4.0)
        .radius(6.0);
    let mut style = style;
    // EdgeEver spec §3: 36px rows, 14px indent per level.
    style.row_height = 36.0;
    style.indent = 14.0;
    style.padding = 8.0;
    style.selected = tk.selection;
    style.guide = tk.border;

    // Row content: folder glyph + name + trailing note count; ghost rows
    // dim the label and carry the localized "empty" hint; the root and the
    // trash node use their distinct labels.
    let tree = rune_kit::Tree::new(
        |st: &State| &st.tree_model,
        |st: &mut State| &mut st.tree_model,
        |d: &TreeData| d.label.as_str(),
    )
    .style(style)
    .name(t.section_notebooks)
    .row(move |d: &TreeData, r: &rune_kit::TreeRow| {
        let mut item = rune_kit::TreeItem::new(if d.all {
            // The virtual root's label lives in the i18n table (`build_tree`
            // is i18n-free); the table itself is `&'static`.
            String::from(t.list_all_notes)
        } else {
            d.label.clone()
        });
        if !d.all {
            if d.trash {
                item = item.label_color(tk.text_secondary);
            } else {
                item = item
                    .icon(if r.expanded == Some(true) {
                        &rune_kit::glyphs::FOLDER_OPEN
                    } else {
                        &rune_kit::glyphs::FOLDER
                    });
                if d.ghost {
                    item = item.label_color(tk.text_secondary);
                }
            }
        }
        if d.count > 0 && !d.ghost {
            // Spec 3: the note count sits at the row's end as muted small
            // numerals; on a selected row it darkens to the base text colour.
            // Drawn as trailing content (not the kit badge) so the selected
            // colour change is possible: the kit badge colour is fixed.
            item = item.trailing(
                text(format!("{count}", count = d.count))
                    .key("count")
                    .font(type_::LABEL)
                    .color(if r.selected { tk.text } else { tk.text_secondary })
                    .a11y_hidden(),
            );
        }
        item
    })
    // State-dependent row suffixes (the `row` closure cannot read state):
    // the ghost "empty" hint and the trash two-step "Empty trash" action,
    // plus the hover-revealed row menu button and drop-target decorations.
    .row_el(move |st: &State, d: &TreeData, r: &rune_kit::TreeRow, row: El| {
        let mut row = row;
        if d.ghost {
            row = row.child(text(st.t().dir_empty).key("ghost-empty")
                .font(type_::LABEL).color(tk.text_secondary).ml(6.0));
            return row;
        }
        if d.trash {
            #[cfg(desktop)]
            if st.trash_open {
                let (label, color) = if st.trash_confirm_empty {
                    (st.t().confirm_q, tk.danger)
                } else {
                    (st.t().empty_trash_btn, tk.text_secondary)
                };
                return row.child(text(label).key("trash-empty").font(type_::LABEL)
                    .color(color).px(6.0)
                    .on_press(|st: &mut State| st.empty_trash()));
            }
            #[cfg(not(desktop))]
            {
                let _ = t;
            }
            return row;
        }
        // Drop-target decoration (spec 3: ring + wash while a drag hovers
        // the row; noter keeps name sorting, so the before/after indicator
        // line has no semantics — "move into" is the only drop mode).
        if st.drag_over.as_deref() == Some(r.id) {
            row = row.border(2.0, tk.live).fill(tk.hover);
        }
        // Hover auto-expand (spec §3/§6, EdgeEver's 520 ms): a pointer rest
        // of 520 ms on a collapsed directory row expands it (persistent,
        // same `tree_expanded` map as a manual toggle). `El::hover_delays`
        // defers `on_hover_change`'s `true` until the pointer has rested
        // inside — the framework owns the timer, so no app-side clock and
        // moving to another row simply fires the old row's `false` first.
        if st.tree_model.has_children(r.id) {
            let expand_id = String::from(r.id);
            row = row
                .hover_delays(
                    std::time::Duration::from_millis(MOTION_HOVER_EXPAND_MS),
                    std::time::Duration::ZERO,
                )
                .on_hover_change(move |st: &mut State, inside: bool, _tx: &mut Tx| {
                    if inside {
                        st.hover_expand_row(&expand_id);
                    }
                });
        }
        // The row itself is the drop target: accept only directory drags that
        // are not the row's own subtree, highlight while hovered, and rewrite
        // the dragged prefix under this directory on drop.
        let row_id = String::from(r.id);
        row = row
            .accepts_payload({
                let row_id = row_id.clone();
                move |st: &State, payload: &rune::DragPayload| {
                    // Note-card drags: any directory or the root accepts the
                    // note (a self-drop is impossible — a card's path is not
                    // a tree row id).
                    if payload.downcast_ref::<NoteDrag>().is_some() {
                        return matches!(tree_ctx_target(st, &row_id).0, Ctx::Dir(_) | Ctx::Root);
                    }
                    let Some(drag) = payload.downcast_ref::<TreeDrag>() else { return false };
                    let target = tree_ctx_target(st, &row_id).0;
                    match target {
                        Ctx::Dir(d) => d != drag.path
                            && !drag.path.starts_with(&format!("{}/", d)),
                        Ctx::Root => drag.path.contains('/'),
                        _ => false,
                    }
                }
            })
            .on_payload_hover({
                let row_id = row_id.clone();
                move |st: &mut State, hover: &rune::PayloadHover, tx: &mut Tx| {
                    if hover.entered() {
                        st.drag_over = Some(row_id.clone());
                        st.drag_over_at = Some(tx.clock());
                        // Arm the 520 ms auto-expand (spec §3); re-entering
                        // another row replaces this key's deadline.
                        tx.wake_after_key(
                            HOVER_EXPAND_WAKE,
                            std::time::Duration::from_millis(MOTION_HOVER_EXPAND_MS),
                        );
                    } else if hover.left() {
                        st.drag_hover_clear(tx);
                    }
                }
            })
            .on_payload_drop(move |st: &mut State, payload: &rune::DragPayload, _, tx: &mut Tx| {
                st.drag_hover_clear(tx);
                if let Some(drag) = payload.downcast_ref::<NoteDrag>() {
                    let target = tree_ctx_target(st, &row_id).0;
                    let dst = match &target {
                        Ctx::Root => String::new(),
                        Ctx::Dir(d) => d.clone(),
                        _ => return,
                    };
                    st.move_note_into(&drag.path, &dst);
                    return;
                }
                if let Some(drag) = payload.downcast_ref::<TreeDrag>() {
                    let target = tree_ctx_target(st, &row_id).0;
                    let dst = match &target {
                        Ctx::Root => String::new(),
                        Ctx::Dir(d) => d.clone(),
                        _ => return,
                    };
                    st.move_dir_into(&drag.path, &dst);
                }
            });
        // Hover-revealed ⋯ button (spec 3, EdgeEver `hidden group-hover:flex`):
        // the row is a hover group; the button sits at full opacity only while
        // the pointer is anywhere on the row. Pressing it opens the same menu
        // as the right press — anchored to the button element on desktop and
        // the shared modal fallback on wasm. Presses stay on the button and
        // never select or toggle the row.
        let (target, id) = tree_ctx_target(st, r.id);
        let more = text("\u{22EF}").key(format!("row-more-{}", r.id))
            .font(TextStyle::new(14.0, 600.0)).color(tk.text_secondary)
            .px(6.0).radius(radius::SM)
            .help(st.t().tree_row_more)
            .group_opacity(0.0, 1.0)
            .hover(tk.control_track).hover_motion(hover_in(), hover_out())
            .on_press(move |st: &mut State, tx: &mut Tx| {
                st.dir_del_arm = false;
                st.card_del_arm = false;
                let target = target.clone();
                #[cfg(not(desktop))]
                let _ = id;
                #[cfg(desktop)]
                {
                    let key = format!("row-more-{id}");
                    let menu = ctx_popup_menu(st, &target);
                    tx.popup_menu(
                        menu,
                        key,
                        move |st: &mut State, picked, tx: &mut Tx| {
                            run_ctx_pick(st, target, picked, tx, (0.0, 0.0));
                        },
                    );
                }
                #[cfg(not(desktop))]
                {
                    let _ = tx;
                    st.ctx = Some(target);
                }
            });
        row.child(more)
    })
    // Selection = the list column scope (the model's own selection is kept
    // in sync by the widget; `list_dir` is the app's source of truth).
    .on_select(|st: &mut State, id: &str, _tx: &mut Tx| {
        st.tree_scope_select(id);
    })
    // Expansion persistence: `tree_expanded` (missing entry = open).
    .on_toggle(|st: &mut State, id: &str, open: bool, _tx: &mut Tx| {
        st.tree_expanded.insert(String::from(id), open);
    })
    // Right-press context menu, same targets as before (the root only
    // offers creating a root-level notebook).
    .on_menu(|st: &mut State, id: &str, p: PointerPress, tx: &mut Tx| {
        st.tree_row_menu(id, p, tx);
    })
    // Tree drag & drop (spec 3, EdgeEver notebook move): directories drag
    // onto other directories (or the "All notes" root) and the drop rewrites
    // every note path under the dragged prefix. Ghost rows are inert.
    .on_drag_payload(|st: &State, id: &str| {
        let target = tree_ctx_target(st, id).0;
        match target {
            Ctx::Dir(d) => Some(rune::DragPayload::new(TreeDrag { path: d })),
            _ => None,
        }
    });
    // Muted group title above the directory rows (EdgeEver spec), with a
    // small "+" affordance on the right for creating a root directory —
    // the discoverable entry the dropdown alone was missing.
    let section_head = row().key("tree-section-head").w_full().center_y()
        .child(text(t.section_notebooks).key("tree-section-title")
            .font(TextStyle::new(11.0, 600.0)).color(tk.text_secondary)
            .px(8.0).py(2.0))
        .child(el().key("tree-section-sp").grow(1.0))
        .child(text("+").key("tree-add-notebook")
            .font(TextStyle::new(14.0, 600.0)).color(tk.text_secondary)
            .px(8.0).radius(radius::SM)
            .hover(row_hover(tk)).hover_motion(hover_in(), hover_out())
            .on_press(|st: &mut State| st.begin_new_dir(String::new())));
    // Soft-deleted notes surface as cards in the list column's trash scope
    // (restore lives on the card context menu) — the tree itself never
    // lists notes.
    // (Plugin panels deliberately do not render in the tree column: the
    // demo plugin's "Outline" sidebar panel and its envelope log used to
    // appear as foreign rows under the tree. Plugin info lives in the
    // settings page's Plugins section instead.)
    col().key("sidebar").w_full().h_full().fill(tk.card)
        .border_sides([0.0, 1.0, 0.0, 0.0], tk.border)
        .child(head)
        .child(col().key("tree-body").w_full().grow(1.0).min_h(0.0).px(8.0).py(4.0)
            .child(section_head)
            .child(el().key("tree-scroll").w_full().grow(1.0).min_h(0.0)
                .child(tree.build(s, &k).w_full().h_full().min_h(0.0))))
}

/// Middle column (EdgeEver convention): the note cards of the current scope
/// — title, first-paragraph summary and the file's last-modified time — with
/// a sort toggle in the header. A press opens the note; a right press opens
/// the card context menu. The `.trash` scope lists soft-deleted paths.
///
/// Density (spec §4): preview cards (`min 132px`, title + 2-line excerpt +
/// date meta) or compact rows (52px, one/two lines), toggled from the header
/// pill and persisted in Settings (`list_compact`).
fn notes_list_pane(s: &State, tk: TokenTable) -> El {
    let t = s.t();
    let scope_label = match s.list_dir.as_deref() {
        Some(".trash") => String::from(".trash"),
        Some(d) => d.to_string(),
        None => String::from(t.list_all_notes),
    };
    let paths = s.list_paths();
    // Search pill (spec §4): 36px tall, full-pill radius (a literal — rune's
    // `radius` tokens top out at LG 12), background = the spec's
    // `color-mix(sidebar 62%, memo-list)`, converged to the paper tokens:
    // `card` token for the resting pill,
    // `background` for the focused tint, transparent border until
    // hovered/focused → divider.
    //
    // rune has no per-element focus callback on a plain text_input; the
    // focused tint trades the exact 78% mix for a darker border.
    let search_fill = tk.card;
    let search_box = row().key("list-search").h(36.0).px(12.0).gap(8.0).center_y()
        .grow(1.0).min_w(0.0)
        // Pill radius: literal (rune tokens have no full-pill value).
        .radius(18.0).fill(search_fill).border(1.0, tk.border)
        .hover_border(tk.text_secondary)
        .hover_motion(hover_in(), hover_out())
        .child(text("⌕").key("list-search-glyph").font(type_::BODY)
            .color(tk.text_secondary))
        .child(text_input(&s.list_filter, type_::BODY).key("list-search-input")
            .label(t.list_filter_input_label)
            .grow(1.0).min_w(0.0)
            .fill(Color::TRANSPARENT).color(tk.text)
            .placeholder(t.filter_notes_placeholder, tk.text_secondary)
            .on_edit(|st: &mut State| &mut st.list_filter));
    let mut header = col().key("list-head").w_full().px(16.0).py(12.0).gap(6.0)
        .fill(tk.card)
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .child(
            row().key("list-head-title").w_full().gap(8.0).center_y()
                .child(text(scope_label).key("list-scope")
                    .font(TextStyle::new(14.0, 600.0)).color(tk.text)
                    .truncate().min_w(0.0))
                // Subtitle line: context label · "N notes" (spec §4) — the
                // count rides under the title; the search pill sits right.
                .child(el().key("list-head-sp").grow(1.0).min_w(0.0))
                .child(search_box),
        );
    let mut second = row().key("list-head-count").w_full().gap(6.0).center_y()
        .child(text(t.notes_count(paths.len())).key("list-count")
            .font(TextStyle::new(12.0, 400.0)).color(tk.text_secondary));
    second = second.child(el().key("list-head-spacer").grow(1.0));
    // Density toggle (spec §4 View submenu → a header pill here): compact ↔
    // preview, persisted through `set_settings` so it survives restarts.
    second = second.child(
        text(if s.settings.list_compact { t.density_preview } else { t.density_compact })
            .key("list-density")
            .font(type_::LABEL).color(tk.text_secondary)
            .px(8.0).py(3.0).radius(radius::SM)
            .hover(row_hover(tk))
            .hover_motion(hover_in(), hover_out())
            .on_press(|st: &mut State| {
                let next = !st.settings.list_compact;
                st.set_settings(|g| g.list_compact = next);
            }),
    );
    for (key, sort, label) in [
        ("list-sort-title", ListSort::Title, t.sort_title),
        ("list-sort-updated", ListSort::Updated, t.sort_updated),
    ] {
        let active = s.list_sort == sort;
        let arrow = if active && s.list_sort_desc { " ↓" } else if active { " ↑" } else { "" };
        second = second.child(
            text(format!("{label}{arrow}")).key(key).font(type_::LABEL)
                // Active sort: bold primary-tone text, no pill fill (amber
                // noise reduction — the accent wash stays reserved for the
                // selected note card).
                .font(TextStyle::new(12.0, if active { 650.0 } else { 500.0 }))
                .color(if active { tk.text } else { tk.text_secondary })
                .px(8.0).py(3.0).radius(radius::SM)
                .hover(row_hover(tk))
                .hover_motion(hover_in(), hover_out())
                .on_press(move |st: &mut State| {
                    if st.list_sort == sort {
                        st.list_sort_desc = !st.list_sort_desc;
                    } else {
                        st.list_sort = sort;
                    }
                }),
        );
    }
    header = header.child(second);
    // EdgeEver cards run edge-to-edge: no inter-card gap, a thin column
    // gutter only; the selected card is a full-width bar highlight.
    let mut cards = col().key("list-cards").w_full().gap(0.0).padding(4.0);
    let compact = s.settings.list_compact;
    let in_trash_scope = s.list_dir.as_deref() == Some(".trash");
    if paths.is_empty() {
        // Empty state (spec §4): dashed-border card, bold title, muted
        // description, centred, with the solid "New note" CTA button.
        cards = cards.child(
            col().key("list-empty").w_full().px(16.0).py(36.0).gap(6.0)
                .radius(radius::SM).fill(tk.card)
                .border_dash(4.0, 4.0).border(1.0, tk.border)
                .items_center()
                .child(text(t.list_empty_title).key("list-empty-title")
                    .font(TextStyle::new(14.0, 600.0)).color(tk.text))
                .child(text(t.list_empty_desc).key("list-empty-desc")
                    .font(type_::BODY).color(tk.text_secondary).max_w(260.0))
                // The spec's solid "New note" CTA: the same single-use
                // accent token as the sidebar's primary button.
                .child(text(t.new_note).key("list-empty-cta")
                    .font(TextStyle::new(13.0, 600.0))
                    .color(tk.on_accent)
                    .px(16.0).py(8.0).mt(8.0).radius(radius::SM)
                    .fill(tk.accent)
                    .hover_brightness(1.08).hover_motion(hover_in(), hover_out())
                    .press_scale(0.97).press_motion(hover_in(), hover_out())
                    .on_press(|st: &mut State| st.create_note_in(st.current_dir()))),
        );
    }
    for (i, p) in paths.iter().enumerate() {
        let note = s.notes.iter().find(|n| n.path == *p);
        let title = match note {
            Some(n) => note_title(&n.path, &n.text.text),
            None => p.clone(),
        };
        let summary = note.map(|n| note_summary(&n.text.text)).unwrap_or_default();
        let time = s.mtime_of(p);
        // EdgeEver card spec: the date only ("2026/12/14"), no clock time.
        let time_str = if time > 0 { fmt_date(time) } else { String::from("-") };
        let selected = s.selected.as_deref() == Some(p.as_str());
        let open_path = p.clone();
        let ctx_path = p.clone();
        let has_summary = !summary.is_empty();
        let card_base = |title_style: TextStyle, two_line: bool| {
            let mut c = if compact {
                // Compact row (spec §4): 52px min, px-4 py-3 equivalents.
                col().key(format!("card-{i}-{p}")).w_full().min_h(52.0)
                    .px(16.0).py(6.0)
            } else if !has_summary {
                // Preview density adapts to content (paper-workshop review):
                // a note with no excerpt renders as a compact title+date
                // row instead of reserving the full 132px preview block —
                // the selection wash shrinks with it.
                col().key(format!("card-{i}-{p}")).w_full().min_h(52.0)
                    .px(16.0).py(8.0)
            } else {
                // Preview card (spec §4): 132px min, px-4 py-3.5 equivalents.
                col().key(format!("card-{i}-{p}")).w_full().min_h(132.0)
                    .px(16.0).py(14.0).gap(6.0)
            };
            c = c.radius(radius::SM)
                .hover(row_hover(tk))
                .hover_motion(hover_in(), hover_out())
                .fill(if selected { tk.selection } else { Color::TRANSPARENT })
                .on_press(move |st: &mut State| {
                    st.select_note(&open_path);
                    st.outline_sel = None;
                });
            // Paper selection cue: a 3px amber bar on the left edge of the
            // selected card. rune's `border_sides([top, right, bottom, left],
            // colour)` takes one colour for the ring and a width per side
            // (.verify/rune/crates/rune-el/src/el/visuals/paint.rs), so the
            // left border draws the bar while the soft selection wash stays
            // as the fill.
            if selected {
                c = c.border_sides([0.0, 0.0, 0.0, 3.0], tk.accent);
            }
            c = c
                .child(
                    row().key(format!("card-head-{i}-{p}")).w_full().gap(6.0).center_y()
                        .child(text(title).key(format!("card-title-{i}-{p}"))
                            .font(title_style).color(tk.text)
                            .min_w(0.0).grow(1.0).truncate())
                        .child(text(time_str.clone()).key(format!("card-time-{i}-{p}"))
                            .font(type_::SECTION).color(tk.text_secondary)),
                );
            // Preview cards show a 2-line-clamped excerpt with a min height
            // (spec: `line-clamp-2 min-h-10`); compact rows an optional
            // single truncated line (only when the summary exists).
            let summary = summary.clone();
            if compact {
                if !summary.is_empty() && two_line {
                    c = c.child(text(summary).key(format!("card-summary-{i}-{p}"))
                        .font(type_::SECTION).color(tk.text_secondary)
                        .min_w(0.0).truncate());
                }
            } else if has_summary {
                c = c.child(text(summary).key(format!("card-summary-{i}-{p}"))
                    .font(type_::BODY).color(tk.text_secondary)
                    .min_h(40.0).min_w(0.0).wrap().max_lines(2));
            }
            c
        };
        let mut card = if compact {
            card_base(TextStyle::new(13.5, 600.0), true)
        } else {
            card_base(TextStyle::new(14.0, 600.0), false)
        };
        if in_trash_scope {
            // Trash cards carry an inline Restore affordance next to the
            // context menu (per-item permanent delete is not offered —
            // DiskBackend only exposes the whole-trash purge).
            let restore_path = p.clone();
            card = card.child(text(t.restore).key(format!("card-restore-{i}-{p}"))
                .font(type_::LABEL).color(tk.text)
                .on_press(move |st: &mut State| st.ctx_restore_note(restore_path.clone())));
        }
        card = card.on_secondary_press(move |st: &mut State, pp: PointerPress, tx: &mut Tx| {
            // A fresh right press always opens an un-armed menu (arming
            // happens only through the delete item itself).
            st.card_del_arm = false;
            let target = if in_trash_scope {
                Ctx::TrashItem(ctx_path.clone())
            } else {
                Ctx::Card(ctx_path.clone())
            };
            #[cfg(desktop)]
            {
                let menu = ctx_popup_menu(st, &target);
                let at = (pp.x, pp.y);
                tx.popup_menu(menu, pp, move |st: &mut State, picked, tx: &mut Tx| {
                    run_ctx_pick(st, target, picked, tx, at);
                });
            }
            #[cfg(not(desktop))]
            {
                let _ = (pp, tx);
                st.ctx = Some(target);
            }
        });
        if !in_trash_scope {
            // Drag & drop move (EdgeEver notebook-move analog): a card drags
            // a `NoteDrag` payload; the tree's directory/root rows accept it
            // and the drop calls `move_note_into`. Mirrors the `TreeDrag`
            // path above, sharing its hover highlight.
            let drag_path = p.clone();
            card = card
                .on_drag_payload(move |_st: &State| {
                    Some(rune::DragPayload::new(NoteDrag { path: drag_path.clone() }))
                });
        }
        cards = cards.child(card);
    }
    col().key("note-list-pane").w_full().h_full().fill(tk.card)
        .border_sides([0.0, 1.0, 0.0, 0.0], tk.border)
        .child(header)
        .child(el().key("list-scroll").w_full().grow(1.0).min_h(0.0)
            .child(cards.scroll(ScrollSpec { stick_bottom: false }).shrink().min_h(0.0)))
}

/// Right-edge outline rail for the open note: H1-H3 headings in document
/// order, click highlights the row. Rune's app-facing API has no scroll-to
/// (scroll_to exists only on the embed/headless host), so a click cannot
/// scroll the editor/preview — the highlighted row marks the position
/// instead (reported limitation). The rail collapses to a thin strip.
fn outline_rail(s: &State, tk: TokenTable, allow_open: bool) -> El {
    let toggle = move |st: &mut State| {
        st.outline_open = !st.outline_open;
        st.outline_sel = None;
    };
    if !allow_open || !s.outline_open {
        return el().key("outline-closed").w(28.0).h_full()
            .fill(tk.card).border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
            .justify_center()
            .child(text("☰").key("outline-open-btn").font(type_::LABEL)
                .color(tk.text_secondary).px(4.0)
                .on_press(toggle));
    }
    let doc: Document = noter_markdown::parse_document_tree(&s.selected_edit().text);
    let headings = headings_of(&doc.blocks);
    let mut rows = col().key("outline-rows").w_full().gap(2.0).padding(6.0);
    if headings.is_empty() {
        rows = rows.child(text(s.t().empty_document).key("outline-empty")
            .font(type_::SECTION).color(tk.text_secondary));
    }
    for (i, (lvl, txt)) in headings.iter().enumerate() {
        let selected = s.outline_sel == Some(i);
        let mut r = row().key(format!("outline-{i}")).w_full()
            .pl(4.0 + (*lvl as f32 - 1.0) * 12.0).pr(4.0).py(3.0)
            .radius(radius::SM).hover(row_hover(tk))
            .hover_motion(hover_in(), hover_out())
            .fill(if selected { tk.selection } else { Color::TRANSPARENT })
            .on_press(move |st: &mut State| st.outline_sel = Some(i))
            .child(text(txt.clone()).key(format!("outline-txt-{i}"))
                .font(TextStyle::new(12.0, if selected { 600.0 } else { 400.0 }))
                .color(if selected { tk.text } else { tk.text_secondary })
                .min_w(0.0).truncate());
        r = r.child(el().key(format!("outline-sp-{i}")).grow(1.0))
            .child(text(format!("H{lvl}")).key(format!("outline-lvl-{i}"))
                .font(type_::SECTION).color(tk.text_secondary));
        rows = rows.child(r);
    }
    col().key("outline-pane").w(190.0).h_full().fill(tk.card)
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .child(
            row().key("outline-head").w_full().px(12.0).py(8.0).gap(6.0).center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
                .child(text(s.t().outline).key("outline-title")
                    .font(TextStyle::new(12.0, 600.0)).color(tk.text_secondary))
                .child(el().key("outline-head-sp").grow(1.0))
                .child(text("»").key("outline-close-btn").font(type_::LABEL)
                    .color(tk.text_secondary).px(4.0)
                    .on_press(toggle)),
        )
        .child(el().key("outline-scroll").w_full().grow(1.0).min_h(0.0)
            .child(rows.scroll(ScrollSpec { stick_bottom: false }).shrink().min_h(0.0)))
}

/// Right-click menu for tree rows, note cards and trash items. Desktop:
/// a native pop-up menu anchored at the cursor (`Tx::popup_menu` with a
/// `PointerPress` anchor — the same items and semantics the old centered
/// modal card carried, including the two-step delete confirm, which re-opens
/// the menu armed). wasm: still rendered as a centered modal card (native
/// pop-up menus are a macOS/Windows shell capability; see
/// `popup_menu_supported()`).
#[cfg(desktop)]
fn ctx_popup_menu(s: &State, target: &Ctx) -> PopupMenu {
    let t = s.t();
    // EdgeEver order (spec §3): create → rename → copy id → … → delete, with
    // delete below a separator and marked destructive. EdgeEver's Import
    // Markdown / Appearance / Hide-from-All-notes / Share entries have no
    // noter semantics (a plain Markdown file tree has no per-notebook
    // appearance, sharing or visibility) and are left out rather than
    // stubbed.
    let mut menu = PopupMenu::new();
    match target {
        Ctx::Root => {
            menu = menu.item(PopupItem::new("ctx-newdir", t.new_dir_title));
        }
        Ctx::Dir(d) => {
            menu = menu
                .item(PopupItem::new("ctx-new", t.ctx_new_note_here))
                .item(PopupItem::new("ctx-newdir", t.ctx_new_subdir))
                .item(PopupItem::new("ctx-rename", t.ctx_rename))
                .item(PopupItem::new("ctx-copyid", format!("{}/", d)))
                .separator()
                .item(PopupItem::new("ctx-delete", delete_label(s))
                    .destructive(true));
        }
        Ctx::GhostDir(_) => {
            menu = menu
                .item(PopupItem::new("ctx-new", t.ctx_new_note_here))
                .item(PopupItem::new("ctx-newdir", t.ctx_new_subdir))
                .item(PopupItem::new("ctx-rename", t.ctx_rename))
                .separator()
                .item(PopupItem::new("ctx-delete", t.ctx_delete).destructive(true));
        }
        Ctx::Card(path) => {
            // Spec §4 order (EdgeEver memo context): open → rename → copy
            // path → separator → delete (destructive, two-step armed like
            // the dir menu). EdgeEver-only entries with no noter data
            // semantics (Share, Export PDF, pin — no pin field in a plain
            // Markdown file) are left out rather than stubbed.
            menu = menu
                .item(PopupItem::new("ctx-open", t.ctx_open))
                .item(PopupItem::new("ctx-rename", t.ctx_rename))
                .item(PopupItem::new("ctx-copypath", t.ctx_copy_path))
                .submenu(t.ctx_move, move_targets_menu(s, path))
                .separator()
                .item(PopupItem::new("ctx-delete", card_delete_label(s))
                    .destructive(true));
        }
        Ctx::TrashItem(p) => {
            menu = menu.item(PopupItem::new("ctx-restore", t.restore));
            menu = menu
                .item(PopupItem::new("ctx-purge", trash_purge_label(s, p))
                    .destructive(true));
        }
        // The wasm-only picker never appears in a desktop native menu.
        Ctx::MovePicker(_) => {}
    }
    crate::theme_styled(menu, s.dark.get())
}

/// The directory delete entry's title: the armed two-step confirmation
/// repeats the question (noter semantics kept from before the batch).
#[cfg(desktop)]
fn delete_label(s: &State) -> String {
    if s.dir_del_arm {
        String::from(s.t().confirm_q)
    } else {
        String::from(s.t().ctx_delete)
    }
}

/// The note-card delete entry's title: two-step confirm like the directory
/// menu (EdgeEver spec §4 destructive pattern; `card_del_arm` re-opens the
/// menu armed). Uses the free function form so the popup builder closures
/// (which cannot borrow `s` mutably) can call it.
#[cfg(desktop)]
fn card_delete_label(s: &State) -> String {
    if s.card_del_arm {
        String::from(s.t().confirm_q)
    } else {
        String::from(s.t().ctx_delete)
    }
}

/// The trash-item "delete permanently" entry's title: armed two-step confirm
/// repeats the question (same anchored re-open pattern as the card delete).
#[cfg(desktop)]
fn trash_purge_label(s: &State, path: &str) -> String {
    if s.trash_del_arm.as_deref() == Some(path) {
        String::from(s.t().confirm_q)
    } else {
        String::from(s.t().delete_permanently)
    }
}

/// The "Move to notebook…" submenu: one item per directory (plus "Move to
/// root"). Item ids are `ctx-move-root` and `ctx-move:<dir>`, so
/// `run_ctx_pick` can dispatch without extra state.
#[cfg(desktop)]
fn move_targets_menu(s: &State, note_path: &str) -> PopupMenu {
    let t = s.t();
    let mut menu = PopupMenu::new().item(PopupItem::new("ctx-move-root", t.ctx_move_root));
    let current = parent_dir(note_path);
    for d in enumerate_dirs(s) {
        if Some(&d) == current.as_ref() {
            continue;
        }
        menu = menu.item(PopupItem::new(format!("ctx-move:{d}"), d));
    }
    menu
}

/// Every directory in the library: parent prefixes of real note paths plus
/// pending ghost dirs, sorted (same enumeration `build_tree` uses). Used by
/// both the desktop submenu and the wasm picker.
fn enumerate_dirs(s: &State) -> Vec<String> {
    let mut dirs: Vec<String> = Vec::new();
    for n in &s.notes {
        let segs: Vec<&str> = n.path.split('/').collect();
        for d in 1..segs.len() {
            let dir = segs[..d].join("/");
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    for p in &s.pending_dirs {
        if !dirs.contains(p) {
            dirs.push(p.clone());
        }
    }
    dirs.sort();
    dirs
}

/// Popup-menu style wired to the app's theme tokens, so a rune presenter that
/// honors `PopupMenuStyle` (the web renderer) draws the menu on the app
/// palette instead of its built-in light default. Desktop native menus
/// (macOS NSMenu / Windows TrackPopupMenuEx) ignore it and follow the
/// window's dark scheme (rune-shell/src/popup_menu/{macos,win32}.rs), and
/// noter's wasm fallback is the themed modal card — so this is a no-op for
/// both current presenters, kept so future styled presenters inherit the
/// palette. Field mapping: background=muted surface, text=text,
/// muted=text_secondary, separator/border=border, highlight=row hover wash.
#[cfg(desktop)]
fn theme_styled(menu: PopupMenu, dark: bool) -> PopupMenu {
    let tk = crate::theme::builtin_tokens(dark);
    menu.style(PopupMenuStyle::new()
        .background(tk.card)
        .text(tk.text)
        .muted(tk.text_secondary)
        .separator(tk.border)
        .highlight(tk.hover))
}

/// Dispatch a picked context-menu item. `at` is the anchor point, kept so the
/// armed two-step delete confirm can re-open the menu in place.
#[cfg(desktop)]
fn run_ctx_pick(st: &mut State, target: Ctx, picked: Option<&str>, tx: &mut Tx, at: (f32, f32)) {
    let Some(id) = picked else { return };
    match (&target, id) {
        (Ctx::Root, "ctx-newdir") => st.begin_new_dir(String::new()),
        (Ctx::Dir(d), "ctx-new") => st.create_note_in(Some(d.clone())),
        (Ctx::Dir(d), "ctx-newdir") => st.begin_new_dir(d.clone()),
        (Ctx::Dir(d), "ctx-rename") => st.begin_rename_dir(d.clone()),
        (Ctx::Dir(d), "ctx-copyid") => tx.copy(format!("{d}/")),
        (Ctx::Dir(d), "ctx-delete") => {
            if st.dir_del_arm {
                st.dir_del_arm = false;
                st.delete_dir(d);
                if st.pending_dirs.iter().any(|p| *p == *d) {
                    st.delete_pending_dir(d);
                }
            } else {
                // First pick: re-open the menu armed (same anchor).
                st.dir_del_arm = true;
                let d = d.clone();
                let menu = ctx_popup_menu(st, &Ctx::Dir(d.clone()));
                tx.popup_menu(menu, at, move |st: &mut State, picked, tx: &mut Tx| {
                    run_ctx_pick(st, Ctx::Dir(d), picked, tx, at);
                });
            }
        }
        (Ctx::GhostDir(d), "ctx-new") => st.create_note_in(Some(d.clone())),
        (Ctx::GhostDir(d), "ctx-newdir") => st.begin_new_dir(d.clone()),
        (Ctx::GhostDir(d), "ctx-rename") => st.begin_rename_dir(d.clone()),
        (Ctx::GhostDir(d), "ctx-delete") => st.delete_pending_dir(d),
        (Ctx::Card(p), "ctx-open") => {
            st.select_note(p);
            st.outline_sel = None;
        }
        (Ctx::Card(p), "ctx-rename") => st.begin_rename(p.clone()),
        (Ctx::Card(p), "ctx-copypath") => tx.copy(p.clone()),
        (Ctx::Card(p), "ctx-move-root") => st.move_note_into(p, ""),
        (Ctx::Card(p), id) if id.starts_with("ctx-move:") => {
            st.move_note_into(p, &id["ctx-move:".len()..]);
        }
        (Ctx::Card(p), "ctx-delete") => {
            if st.card_del_arm {
                st.card_del_arm = false;
                st.ctx_delete_note(p.clone());
            } else {
                // First pick: re-open the menu armed (same anchor).
                st.card_del_arm = true;
                let p = p.clone();
                let menu = ctx_popup_menu(st, &Ctx::Card(p.clone()));
                tx.popup_menu(menu, at, move |st: &mut State, picked, tx: &mut Tx| {
                    run_ctx_pick(st, Ctx::Card(p), picked, tx, at);
                });
            }
        }
        (Ctx::TrashItem(p), "ctx-restore") => st.ctx_restore_note(p.clone()),
        (Ctx::TrashItem(p), "ctx-purge") => {
            if st.trash_del_arm.as_deref() == Some(p.as_str()) {
                st.trash_del_arm = None;
                st.purge_note(p.clone());
            } else {
                // First pick: re-open the menu armed (same anchor).
                st.trash_del_arm = Some(p.clone());
                let p = p.clone();
                let menu = ctx_popup_menu(st, &Ctx::TrashItem(p.clone()));
                tx.popup_menu(menu, at, move |st: &mut State, picked, tx: &mut Tx| {
                    run_ctx_pick(st, Ctx::TrashItem(p), picked, tx, at);
                });
            }
        }
        _ => {}
    }
}

fn ctx_item(
    label: String,
    key: &'static str,
    tk: TokenTable,
    act: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    text(label).key(key).w_full().px(8.0).py(5.0)
        .radius(radius::SM).font(type_::BODY).color(tk.text)
        .hover(tk.control_track)
        .hover_motion(hover_in(), hover_out())
        .on_press(move |st: &mut State, tx: &mut Tx| {
            st.ctx = None;
            act(st, tx);
        })
}

fn ctx_overlay(s: &State, tk: TokenTable) -> Option<El> {
    let t = s.t();
    let target = s.ctx.clone()?;
    let mut menu = col().key("ctx-menu").w(190.0).padding(6.0).gap(2.0)
        .radius(radius::SM).fill(tk.card)
        // Paper softening: no full outline — the dark scrim keeps the card
        // legible; a bottom hairline anchors the menu.
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .transition(Transition::scale(0.98))
        .transition_motion(enter_in(), exit_out())
        .modal(false, |st: &mut State| st.ctx = None);
    match &target {
        Ctx::Root => {
            menu = menu.child(text(t.list_all_notes).key("ctx-target")
                    .font(type_::SECTION).color(tk.text_secondary).px(8.0).py(3.0))
                .child(ctx_item(String::from(t.new_dir_title), "ctx-newdir", tk, {
                    move |st: &mut State, _| st.begin_new_dir(String::new())
                }));
        }
        Ctx::Dir(d) => {
            // Same order as the desktop popup (spec 3: create > rename >
            // copy path > ... > delete).
            menu = menu
                .child(text(format!("{d}/")).key("ctx-target").font(type_::SECTION)
                    .color(tk.text_secondary).px(8.0).py(3.0))
                .child(ctx_item(String::from(t.ctx_new_note_here), "ctx-new", tk, {
                    let d = d.clone();
                    move |st: &mut State, _| st.create_note_in(Some(d.clone()))
                }))
                .child(ctx_item(String::from(t.ctx_new_subdir), "ctx-newdir", tk, {
                    let d = d.clone();
                    move |st: &mut State, _| st.begin_new_dir(d.clone())
                }))
                .child(ctx_item(String::from(t.ctx_rename), "ctx-rename", tk, {
                    let d = d.clone();
                    move |st: &mut State, _| st.begin_rename_dir(d.clone())
                }))
                .child(ctx_item(String::from(t.ctx_copy_id), "ctx-copyid", tk, {
                    let d = d.clone();
                    move |_, tx: &mut Tx| tx.copy(format!("{d}/"))
                }))
                .child(ctx_item(
                    if s.dir_del_arm {
                        String::from(t.confirm_q)
                    } else {
                        String::from(t.ctx_delete)
                    },
                    "ctx-delete",
                    tk,
                    {
                        let d = d.clone();
                        move |st: &mut State, _| {
                            if st.dir_del_arm {
                                // Confirmed: every note under the prefix goes
                                // to the trash; pending ghost children drop.
                                st.dir_del_arm = false;
                                st.delete_dir(&d);
                                if st.pending_dirs.iter().any(|p| *p == d) {
                                    st.delete_pending_dir(&d);
                                }
                            } else {
                                // First press: re-open the menu armed.
                                st.dir_del_arm = true;
                                st.ctx = Some(Ctx::Dir(d.clone()));
                            }
                        }
                    },
                ));
        }
        Ctx::GhostDir(d) => {
            menu = menu
                .child(text(format!("{d}/")).key("ctx-target").font(type_::SECTION)
                    .color(tk.text_secondary).px(8.0).py(3.0))
                .child(ctx_item(String::from(t.ctx_new_note_here), "ctx-new", tk, {
                    let d = d.clone();
                    move |st: &mut State, _| st.create_note_in(Some(d.clone()))
                }))
                .child(ctx_item(String::from(t.ctx_new_subdir), "ctx-newdir", tk, {
                    let d = d.clone();
                    move |st: &mut State, _| st.begin_new_dir(d.clone())
                }))
                .child(ctx_item(String::from(t.ctx_rename), "ctx-rename", tk, {
                    let d = d.clone();
                    move |st: &mut State, _| st.begin_rename_dir(d.clone())
                }))
                .child(ctx_item(String::from(t.ctx_delete), "ctx-delete", tk, {
                    let d = d.clone();
                    move |st: &mut State, _| st.delete_pending_dir(&d)
                }));
        }
        Ctx::Card(p) => {
            menu = menu
                .child(ctx_item(String::from(t.ctx_open), "ctx-open", tk, {
                    let p = p.clone();
                    move |st: &mut State, _| {
                        st.select_note(&p);
                        st.outline_sel = None;
                    }
                }))
                .child(ctx_item(String::from(t.ctx_rename), "ctx-rename", tk, {
                    let p = p.clone();
                    move |st: &mut State, _| st.begin_rename(p.clone())
                }))
                .child(ctx_item(String::from(t.ctx_copy_path), "ctx-copypath", tk, {
                    let p = p.clone();
                    move |_, tx: &mut Tx| tx.copy(p.clone())
                }))
                .child(ctx_item(String::from(t.ctx_move), "ctx-move", tk, {
                    let p = p.clone();
                    move |st: &mut State, _| st.ctx = Some(Ctx::MovePicker(p.clone()))
                }))
                .child(ctx_item(
                    if s.card_del_arm {
                        String::from(t.confirm_q)
                    } else {
                        String::from(t.ctx_delete)
                    },
                    "ctx-delete",
                    tk,
                    {
                        let p = p.clone();
                        move |st: &mut State, _| {
                            if st.card_del_arm {
                                st.card_del_arm = false;
                                st.ctx_delete_note(p.clone());
                            } else {
                                // First press: re-open the menu armed.
                                st.card_del_arm = true;
                                st.ctx = Some(Ctx::Card(p.clone()));
                            }
                        }
                    },
                ));
        }
        Ctx::MovePicker(p) => {
            // Centered card listing every target directory (plus root); the
            // wasm analog of the desktop popup's submenu.
            let p = p.clone();
            menu = menu
                .child(text(String::from(t.ctx_move)).key("ctx-target").font(type_::SECTION)
                    .color(tk.text_secondary).px(8.0).py(3.0))
                .child(ctx_item(String::from(t.ctx_move_root), "ctx-move-root", tk, {
                    let p = p.clone();
                    move |st: &mut State, _| st.move_note_into(&p, "")
                }));
            let current = parent_dir(&p);
            for d in enumerate_dirs(s) {
                if Some(&d) == current.as_ref() {
                    continue;
                }
                menu = menu.child(ctx_item(d.clone(), "ctx-move-dir", tk, {
                    let p = p.clone();
                    let d = d.clone();
                    move |st: &mut State, _| st.move_note_into(&p, &d)
                }));
            }
        }
        Ctx::TrashItem(p) => {
            menu = menu
                .child(text(p.clone()).key("ctx-target").font(type_::SECTION)
                    .color(tk.text_secondary).px(8.0).py(3.0))
                .child(ctx_item(String::from(t.restore), "ctx-restore", tk, {
                    let p = p.clone();
                    move |st: &mut State, _| st.ctx_restore_note(p.clone())
                }))
                .child(ctx_item(
                    if s.trash_del_arm.as_deref() == Some(p.as_str()) {
                        String::from(t.confirm_q)
                    } else {
                        String::from(t.delete_permanently)
                    },
                    "ctx-purge",
                    tk,
                    {
                        let p = p.clone();
                        move |st: &mut State, _| {
                            if st.trash_del_arm.as_deref() == Some(p.as_str()) {
                                st.trash_del_arm = None;
                                st.purge_note(p.clone());
                            } else {
                                // First press: re-open the menu armed.
                                st.trash_del_arm = Some(p.clone());
                                st.ctx = Some(Ctx::TrashItem(p.clone()));
                            }
                        }
                    },
                ));
        }
    }
    Some(
        row().key("ctx-overlay").w_full().justify_center()
            .child(el().key("ctx-card-host").w(190.0).child(menu)),
    )
}

/// Rename overlay: a small modal card with the pre-filled name field. Enter
/// confirms and Esc cancels — both routed through `handle_shortcut`'s
/// capture-phase branch; a click outside just cancels.
/// "New note ▾" dropdown from the sidebar's big primary button: new note
/// (in the current list scope) or a new root directory. This centered modal
/// card is the wasm fallback only; on desktop the button opens the native
/// pop-up menu anchored to the button itself (see `sidebar`).
fn new_menu_overlay(s: &State, tk: TokenTable) -> Option<El> {
    s.new_menu_open.then_some(())?;
    let t = s.t();
    let menu = col().key("new-menu").w(190.0).padding(6.0).gap(2.0)
        .radius(radius::SM).fill(tk.card)
        // Paper softening: bottom hairline instead of a full outline.
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .transition(Transition::scale(0.98))
        .transition_motion(enter_in(), exit_out())
        .modal(false, |st: &mut State| st.new_menu_open = false)
        .child(text(t.new_note).key("new-menu-note").w_full().px(8.0).py(5.0)
            .radius(radius::SM).font(type_::BODY).color(tk.text)
            .hover(tk.control_track)
            .hover_motion(hover_in(), hover_out())
            .on_press(|st: &mut State| {
                st.new_menu_open = false;
                st.create_note_in(st.current_dir());
            }))
        .child(text(t.new_note_root_dir).key("new-menu-root-dir").w_full()
            .px(8.0).py(5.0)
            .radius(radius::SM).font(type_::BODY).color(tk.text)
            .hover(tk.control_track)
            .hover_motion(hover_in(), hover_out())
            .on_press(|st: &mut State| {
                st.new_menu_open = false;
                st.begin_new_dir(String::new());
            }));
    Some(menu)
}

fn rename_overlay(s: &State, tk: TokenTable) -> Option<El> {
    let r = s.rename.as_ref()?;
    let t = s.t();
    let target = if r.is_dir {
        format!("{}/", r.old)
    } else {
        r.old.clone()
    };
    Some(
        row().key("rename-overlay").absolute(0.0, 0.0).w_full().h_full()
            .fill(Color::BLACK.alpha(0.35))
            .center()
            .child(
                el().key("rename-card").w_full().max_w(420.0).padding(16.0).gap(8.0)
                    .radius(radius::SM).fill(tk.card)
                    // Paper softening: no full outline on dialog cards.
                    .transition(Transition::scale(0.98))
                    .transition_motion(enter_in(), exit_out())
                    .modal(false, |st: &mut State| st.rename = None)
                    .child(text(t.rename_title).key("rename-title")
                        .font(type_::SECTION).color(tk.text_secondary))
                    .child(text_input(&r.edit, type_::BODY)
                        .key("rename-input").autofocus()
                        .label(t.rename_input_label)
                        .w_full().h(32.0).px(10.0).radius(radius::SM)
                        .fill(tk.control_track).color(tk.text)
                        .on_edit(|st: &mut State| match st.rename.as_mut() {
                            Some(r) => &mut r.edit,
                            None => &mut st.scratch,
                        }))
                    .child(text(t.rename_hint).key("rename-hint")
                        .font(type_::SECTION).color(tk.text_secondary))
                    .child(text(target).key("rename-target")
                        .font(type_::SECTION).color(tk.text_secondary)),
            ),
    )
}

/// New-subdirectory overlay: a small modal card with the pre-filled parent
/// path and a name field. Enter confirms and Esc cancels — both routed
/// through `handle_shortcut`'s capture-phase branch; a click outside just
/// cancels.
fn mkdir_overlay(s: &State, tk: TokenTable) -> Option<El> {
    let (parent, edit) = s.mkdir.as_ref()?;
    let t = s.t();
    let target = if parent.is_empty() {
        String::from("/")
    } else {
        format!("{parent}/")
    };
    Some(
        row().key("mkdir-overlay").absolute(0.0, 0.0).w_full().h_full()
            .fill(Color::BLACK.alpha(0.35))
            .center()
            .child(
                el().key("mkdir-card").w_full().max_w(420.0).padding(16.0).gap(8.0)
                    .transition(Transition::scale(0.98))
                    .transition_motion(enter_in(), exit_out())
                    .radius(radius::SM).fill(tk.card)
                    // Paper softening: no full outline on dialog cards.
                    .modal(false, |st: &mut State| st.mkdir = None)
                    .child(text(t.new_dir_title).key("mkdir-title")
                        .font(type_::SECTION).color(tk.text_secondary))
                    .child(text_input(edit, type_::BODY)
                        .key("mkdir-input").autofocus()
                        .label(t.mkdir_input_label)
                        .w_full().h(32.0).px(10.0).radius(radius::SM)
                        .fill(tk.control_track).color(tk.text)
                        .on_edit(|st: &mut State| match st.mkdir.as_mut() {
                            Some((_, e)) => e,
                            None => &mut st.scratch,
                        }))
                    .child(text(t.rename_hint).key("mkdir-hint")
                        .font(type_::SECTION).color(tk.text_secondary))
                    .child(text(target).key("mkdir-target")
                        .font(type_::SECTION).color(tk.text_secondary)),
            ),
    )
}

/// Small FNV-1a hash of a string, used to fold the theme-pack name into the
/// wysiwyg cache key (a change in bytes always changes the key).
fn hash_str(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Middle pane: multi-line Rune text input bound to the selected note.
fn editor_pane(s: &State, tk: TokenTable) -> El {
    let t = s.t();
    let title = s.selected.clone().unwrap_or_else(|| "Untitled.md".to_string());
    let edit = s.selected_edit();
    // Route C pseudo-WYSIWYG (wysiwyg module): display-only Markdown spans,
    // marker conceal and code-fence line fills painted over the field; the
    // source text is never mutated (see the module docs and its fidelity
    // tests). Phase 2: gated by the Settings switch, computed through the
    // per-state cache so unchanged notes are not rescanned on every view
    // build. The theme discriminator changes whenever the palette can change
    // (built-in theme index or a named theme pack switch).
    let deco = s.settings.wysiwyg.then(|| {
        let theme_key = match (&s.settings.theme_pack, s.settings.theme) {
            (Some(pack), _) => hash_str(pack),
            (None, t) => t as u64 + 1,
        };
        let fingerprint = edit.text_fingerprint().1;
        let mut cache = s.wysiwyg_cache.borrow_mut();
        wysiwyg::decorations_cached(&edit.text, &edit.carets(), theme_key, fingerprint, &tk, &mut cache)
    });
    col().key("editor").w_full().h_full().fill(tk.card)
        .border_sides([0.0, 1.0, 0.0, 0.0], tk.border)
        .child(
            // Pane header, per the EdgeEver reference: the note's display
            // title (H1 text or file-name stem) in large bold type, with a
            // muted meta line under it — relative path, plain-text character
            // count and the last-updated date. Inline renaming is not
            // offered (the rename flow stays on the context menu).
            col().key("editor-head").w_full().px(16.0).py(8.0).gap(4.0)
                .fill(tk.card)
                .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
                .child(text(s.editor_title()).key("editor-title")
                    .font(heading(TextStyle::new(22.0, 700.0))).color(tk.text)
                    .truncate().min_w(0.0))
                .child(
                    row().key("editor-meta").w_full().gap(8.0).center_y()
                        .child(text(title.clone()).key("editor-path")
                            .font(type_::LABEL).color(tk.text_secondary)
                            .truncate().min_w(0.0))
                        .child(text("·").key("editor-meta-sep1")
                            .font(type_::LABEL).color(tk.text_secondary))
                        .child(text(t.char_count(plain_char_count(&edit.text)))
                            .key("editor-chars")
                            .font(type_::LABEL).color(tk.text_secondary))
                        .child(text("·").key("editor-meta-sep2")
                            .font(type_::LABEL).color(tk.text_secondary))
                        .child(text(s.editor_updated()).key("editor-updated")
                            .font(type_::LABEL).color(tk.text_secondary)),
                ),
        )
        .child(editor_toolbar(s, tk))
        .child(el().key("editor-body").w_full().grow(1.0).min_h(0.0)
            .fill(tk.card)
            .child(
                // EdgeEver canvas column: content capped at 880 px and
                // centered (`--editor-content-max-width` + `mx-auto`),
                // shrinking naturally on narrow windows. The 24 pt side
                // padding inside the column stands in for EdgeEver's
                // 1rem → 1.75rem → 6rem reading-gutter tiers (rune has no
                // breakpoint var pipeline in the editor pane).
                el().key("editor-column").max_w(880.0).self_center().w_full().h_full()
                    .pl(24.0).pr(24.0)
                    .child({
                        // Tab width: rune's tab-size equivalent (`El::mono_tab_columns`)
                        // applied to the editor's monospace runs — with the wysiwyg
                        // decorations on, every code fence is a mono span, so its tabs
                        // render at the configured width. Plain proportional text has
                        // no per-field tab-stop API in rune (Tab always inserts the
                        // literal `\t`), which the settings note states.
                        let tab = std::num::NonZeroU8::new(s.settings.tab_width.max(1))
                            .expect("tab width is clamped to >= 1");
                        // Absolute line height (TextStyle::lh is points, not a
                        // multiplier): 13.5 pt * 1.7 ≈ 23 pt. Passing 1.7 directly
                        // stacked every editor line into one blob.
                        let input = text_input(edit, TextStyle::new(13.5, 400.0).mono().lh(23.0))
                            .key("editor-input")
                            .label(t.editor_input_label)
                            .mono_tab_columns(tab)
                            .w_full().h_full()
                            .pt(12.0).pb(16.0)
                            .color(tk.text)
                            .on_edit(|st: &mut State| {
                                // Snapshot now too: this runs before the runtime applies
                                // the edit, so the revision diff picks up the previous
                                // edit's content; the view build catches the trailing one.
                                #[cfg(desktop)]
                                st.snapshot_edits();
                                st.editor_lens()
                            });
                        match deco {
                            Some(d) => input.spans(d.spans).conceal(d.conceal).line_fills(d.fills),
                            None => input,
                        }
                    }),
            ))
}

// ---------------------------------------------------------------------------
// Editor Markdown toolbar
// ---------------------------------------------------------------------------

/// One toolbar button: a 28 px square icon button that wraps/inserts
/// Markdown syntax at the editor's primary caret. The icon is a rune
/// `IconSource` (a kit glyph or a restricted-SVG `OwnedIcon` from
/// `crate::icons`), tinted with the element colour; ASCII-text buttons
/// ("H1"/"H2") pass `None` and fall back to a text glyph. Tooltips come
/// from i18n (icons need no translation); hover/press follow the shared
/// control conventions.
fn toolbar_button(
    key: &'static str,
    icon_src: Option<IconSource>,
    glyph: &'static str,
    tip: &'static str,
    tk: TokenTable,
    act: impl Fn(&mut State) + 'static,
) -> El {
    let inner = match icon_src {
        Some(src) => el::icon(src, 15.0),
        None => text(glyph).font(TextStyle::new(10.5, 600.0)),
    };
    row().key(key).w(28.0).h(28.0).center_y().justify_center()
        .radius(radius::SM)
        .hover(tk.control_track)
        .hover_motion(hover_in(), hover_out())
        .press_scale(0.94).press_motion(hover_in(), hover_out())
        .help(tip)
        .on_press(move |st: &mut State| act(st))
        .child(inner.color(tk.text_secondary))
}

/// The Markdown toolbar band between the editor head and the body (replaces
/// the earlier `toolbar-reserve` spacer). It lives inside `editor_pane`, so it
/// appears whenever the editor pane does (Edit / Split) and never over the
/// preview side. Every insert targets the primary caret of the selected
/// note's editor; the insertion helpers below match the noter-markdown
/// (comrak, GFM strikethrough/table/tasklist) syntax set, so what lands in
/// the source renders in the preview as-is.
fn editor_toolbar(s: &State, tk: TokenTable) -> El {
    let t = s.t();
    // Group divider (EdgeEver toolbar: "dividers between groups") — a 1 px
    // hairline between semantic button groups.
    let divider = || row().key("tb-div").w(1.0).h(18.0).fill(tk.border);
    row().key("editor-toolbar").w_full().h(40.0).px(16.0).gap(4.0).center_y()
        .fill(tk.card)
        // Headings
        .child(toolbar_button("tb-h1", None, "H1", t.tb_heading1, tk,
            |st| toggle_heading(st.editor_lens(), 1)))
        .child(toolbar_button("tb-h2", None, "H2", t.tb_heading2, tk,
            |st| toggle_heading(st.editor_lens(), 2)))
        .child(divider())
        // Inline marks
        .child(toolbar_button("tb-bold", Some(icons::bold::get()), "", t.tb_bold, tk, |st| {
            let ph = st.t().tb_text;
            toggle_wrap_marker(st.editor_lens(), "**", ph);
        }))
        .child(toolbar_button("tb-italic", Some(icons::italic::get()), "", t.tb_italic, tk, |st| {
            let ph = st.t().tb_text;
            toggle_wrap_marker(st.editor_lens(), "*", ph);
        }))
        .child(toolbar_button("tb-strike", Some(icons::strike::get()), "", t.tb_strike, tk, |st| {
            let ph = st.t().tb_text;
            toggle_wrap_marker(st.editor_lens(), "~~", ph);
        }))
        .child(toolbar_button("tb-code", Some(icons::code::get()), "", t.tb_code, tk, |st| {
            let ph = st.t().tb_text;
            toggle_wrap_marker(st.editor_lens(), "`", ph);
        }))
        .child(divider())
        // Blocks: code fence + horizontal rule
        .child(toolbar_button("tb-code-block", Some(icons::code_block::get()), "", t.tb_code_block, tk,
            |st| insert_code_block(st.editor_lens())))
        .child(toolbar_button("tb-hr", Some(icons::hr::get()), "", t.tb_hr, tk,
            |st| insert_horizontal_rule(st.editor_lens())))
        .child(divider())
        // Quote
        .child(toolbar_button("tb-quote", Some(icons::quote::get()), "", t.tb_quote, tk,
            |st| toggle_line_prefix(st.editor_lens(), "> ")))
        .child(divider())
        // Lists
        .child(toolbar_button("tb-bullet", Some(icons::bullet::get()), "", t.tb_bullet, tk,
            |st| toggle_line_prefix(st.editor_lens(), "- ")))
        .child(toolbar_button("tb-numbered", Some(icons::ordered::get()), "", t.tb_numbered, tk,
            |st| toggle_line_prefix(st.editor_lens(), "1. ")))
        .child(toolbar_button("tb-task", Some(icons::task::get()), "", t.tb_task, tk,
            |st| toggle_line_prefix(st.editor_lens(), "- [ ] ")))
        .child(divider())
        // Link + table
        .child(toolbar_button("tb-link", Some(icons::link::get()), "", t.tb_link, tk, |st| {
            let ph = st.t().tb_text;
            insert_link(st.editor_lens(), ph);
        }))
        .child(toolbar_button("tb-table", Some(icons::table::get()), "", t.tb_table, tk,
            |st| insert_table(st.editor_lens())))
}

/// Ordered byte range of the line (excluding its `\n`) containing the
/// primary caret.
fn primary_line_range(edit: &TextEdit) -> (usize, usize) {
    let at = edit.carets().first().map(|c| c.range().1).unwrap_or(0);
    let r = edit.line_range(edit.line_of_byte(at));
    (r.start, r.end)
}

/// Primary caret as an ordered `(anchor, focus)` range (0 when no caret).
fn primary_range(edit: &TextEdit) -> (usize, usize) {
    edit.carets().first().map(|c| c.range()).unwrap_or((0, 0))
}

/// Strips a leading ATX heading marker (`#`×1..=6 plus one space); a `#` run
/// without the separating space is not a heading and stays untouched.
fn strip_atx_heading(line: &str) -> &str {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return line;
    }
    let rest = &line[hashes..];
    match rest.strip_prefix(' ') {
        Some(body) => body,
        None if rest.is_empty() => "",
        None => line,
    }
}

/// Toggle an ATX heading of `level` (1 = `# `, 2 = `## `) on the line under
/// the primary caret: same level removes it, another level replaces it,
/// plain text gets the prefix. The caret keeps its offset in the line.
fn toggle_heading(edit: &mut TextEdit, level: u8) {
    let (a, b) = primary_line_range(edit);
    let at = primary_range(edit).1;
    let line = edit.text[a..b].to_owned();
    let body = strip_atx_heading(&line);
    let marker = format!("{} ", "#".repeat(level as usize));
    let new = if line.starts_with(&marker) {
        body.to_owned()
    } else {
        format!("{marker}{body}")
    };
    edit.set_selection(a, b);
    edit.insert(&new);
    let rel = (at - a).min(new.len());
    edit.set_selection(a + rel, a + rel);
}

/// Toggle a literal line prefix (blockquote `> `, bullet `- `, ordered
/// `1. `, task `- [ ] `) on the line under the primary caret.
fn toggle_line_prefix(edit: &mut TextEdit, prefix: &str) {
    let (a, b) = primary_line_range(edit);
    let at = primary_range(edit).1;
    let line = edit.text[a..b].to_owned();
    let (new, delta) = match line.strip_prefix(prefix) {
        Some(rest) => (rest.to_owned(), -(prefix.len() as isize)),
        None => (format!("{prefix}{line}"), prefix.len() as isize),
    };
    edit.set_selection(a, b);
    edit.insert(&new);
    let rel = ((at - a) as isize + delta).clamp(0, new.len() as isize) as usize;
    edit.set_selection(a + rel, a + rel);
}

/// Toggle a wrap marker (`**`, `*`, `` ` ``, `~~`) around the primary
/// selection: a selection already fully wrapped unwraps (toggle); otherwise
/// it is wrapped and stays selected. A collapsed caret inserts
/// `marker placeholder marker` with the placeholder selected, so typing
/// replaces it.
fn toggle_wrap_marker(edit: &mut TextEdit, marker: &str, placeholder: &str) {
    let (a, b) = primary_range(edit);
    let sel = edit.text[a..b].to_owned();
    let m = marker.len();
    if sel.len() >= 2 * m && sel.starts_with(marker) && sel.ends_with(marker) {
        let inner = sel[m..sel.len() - m].to_owned();
        edit.set_selection(a, b);
        edit.insert(&inner);
        edit.set_selection(a, a + inner.len());
    } else {
        let body = if sel.is_empty() { placeholder.to_owned() } else { sel };
        edit.set_selection(a, b);
        edit.insert(&format!("{marker}{body}{marker}"));
        edit.set_selection(a + m, a + m + body.len());
    }
}

/// Wrap the primary selection (or an empty body) in a triple-backtick fence,
/// breaking onto fresh lines first when the caret sits mid-line so the fence
/// is a real block. The caret lands on the code's first line.
fn insert_code_block(edit: &mut TextEdit) {
    let (a, b) = primary_range(edit);
    let body = edit.text[a..b].trim_matches('\n').to_owned();
    let pre = if a > 0 && edit.text.as_bytes()[a - 1] != b'\n' { "\n" } else { "" };
    let post = if b < edit.text.len() && edit.text.as_bytes()[b] != b'\n' { "\n" } else { "" };
    let ins = format!("{pre}```\n{body}\n```{post}");
    edit.set_selection(a, b);
    edit.insert(&ins);
    let caret = a + pre.len() + 4; // just past the opening "```\n"
    edit.set_selection(caret, caret);
}

/// Insert a thematic break (`---`) on a fresh line at the primary caret
/// (a newline is added first when the caret is mid-line), with the caret
/// left on a blank line after the rule so typing continues below it.
fn insert_horizontal_rule(edit: &mut TextEdit) {
    let (a, b) = primary_range(edit);
    let pre = if a > 0 && edit.text.as_bytes()[a - 1] != b'\n' { "\n" } else { "" };
    let post = if b < edit.text.len() && edit.text.as_bytes()[b] != b'\n' { "\n" } else { "" };
    let ins = format!("{pre}---\n{post}");
    edit.set_selection(a, b);
    edit.insert(&ins);
    let caret = a + pre.len() + 4; // just past "---\n"
    edit.set_selection(caret, caret);
}

/// Wrap the primary selection as `[text](url)`; without a selection insert
/// `[placeholder](url)`. The `url` segment is selected so typing replaces it.
fn insert_link(edit: &mut TextEdit, placeholder: &str) {
    let (a, b) = primary_range(edit);
    let sel = edit.text[a..b].to_owned();
    let body = if sel.is_empty() { placeholder.to_owned() } else { sel };
    edit.set_selection(a, b);
    edit.insert(&format!("[{body}](url)"));
    let url_start = a + 1 + body.len() + 2; // "[" body "]("
    edit.set_selection(url_start, url_start + 3);
}

/// Insert a GFM table template at the primary caret (a newline is added
/// first when the caret is mid-line, so the pipe rows start on fresh lines).
fn insert_table(edit: &mut TextEdit) {
    let (a, b) = primary_range(edit);
    let pre = if a > 0 && edit.text.as_bytes()[a - 1] != b'\n' { "\n" } else { "" };
    let post = if b < edit.text.len() && edit.text.as_bytes()[b] != b'\n' { "\n" } else { "" };
    let tpl = "| Header | Header |\n| --- | --- |\n| Cell | Cell |";
    edit.set_selection(a, b);
    edit.insert(&format!("{pre}{tpl}{post}"));
    let caret = a + pre.len() + 2; // inside the first header cell
    edit.set_selection(caret, caret);
}

/// Right pane: "Preview" header + noter-markdown tree rendered as styled blocks.
fn preview_pane(s: &State, tk: TokenTable) -> El {
    let doc: Document = noter_markdown::parse_document_tree(&s.selected_edit().text);
    let empty = doc.blocks.is_empty();
    let mut body = render_blocks(
        col().key("preview-body").w_full().gap(12.0),
        tk,
        &doc.blocks,
        s.settings.tab_width,
    );
    if empty {
        body = body.child(text(s.t().empty_document).key("preview-empty").font(type_::BODY)
            .color(tk.text_secondary));
    }
    col().key("preview").w_full().h_full().fill(tk.card)
        .child(
            row().key("preview-head").w_full().px(16.0).py(8.0).gap(8.0).center_y()
                .fill(tk.card)
                .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
                .child(text(s.t().preview_title.to_uppercase()).key("preview-title")
                    .font(TextStyle::new(12.0, 600.0).tracking(0.5))
                    .color(tk.text_secondary))
                .child(el().key("preview-head-spacer").grow(1.0))
                .child(text(s.t().live_rendering).key("preview-path")
                    .font(type_::LABEL).color(tk.text_secondary)),
        )
        .child(col().key("preview-scroll").w_full().grow(1.0).min_h(0.0)
            .fill(tk.card).padding(24.0)
            // Same 880 px centered column as the editor (EdgeEver canvas
            // `max-width` + `mx-auto`), so Split mode shows aligned gutters.
            .child(el().key("preview-column").max_w(880.0).self_center().w_full()
                .child(body.scroll(ScrollSpec { stick_bottom: false }).shrink().min_h(0.0))))
}

/// The AI chat column: desktop docks the panel beside the editor when open.
#[cfg(desktop)]
fn ai_column(s: &State, tk: TokenTable) -> Option<El> {
    s.ai.open.then(|| {
        el().key("ai-column").w(320.0).shrink().min_w(240.0).h_full()
            .child(crate::ai::ai_panel(s, tk))
    })
}

/// wasm has no AI panel this milestone.
#[cfg(not(desktop))]
fn ai_column(_s: &State, _tk: TokenTable) -> Option<El> {
    None
}

/// Top-bar AI entry: desktop delegates to the AI panel module; wasm omits it.
#[cfg(desktop)]
use crate::ai::ai_entry;

/// wasm top bar has no AI entry (the panel is desktop-only this milestone).
#[cfg(not(desktop))]
fn ai_entry(_s: &State, _tk: TokenTable) -> El {
    el()
}

/// Top-bar "Plugins" entry: dropdown toggle on desktop; wasm omits it.
#[cfg(desktop)]
fn plugins_entry(s: &State, tk: TokenTable) -> El {
    let open = s.plugins_menu_open;
    let t = s.t();
    text(t.plugins_sec).key("plugins-entry").font(type_::LABEL)
        .color(if open { tk.text } else { tk.text_secondary })
        .px(10.0).py(4.0).radius(radius::SM)
        .fill(if open { tk.selection } else { Color::TRANSPARENT })
        .on_press(|st: &mut State| st.plugins_menu_open = !st.plugins_menu_open)
}

#[cfg(not(desktop))]
fn plugins_entry(_s: &State, _tk: TokenTable) -> El {
    el()
}

/// Card row under the top bar: the Plugins command dropdown and the toast,
/// desktop only. `None` (nothing rendered) when both are inactive.
#[cfg(desktop)]
fn plugins_overlay(s: &State, tk: TokenTable) -> Option<El> {
    let toast = s.toast();
    if !s.plugins_menu_open && toast.is_none() {
        return None;
    }
    let t = s.t();
    let mut body = col().key("plugins-overlay").w_full().gap(8.0);
    if s.plugins_menu_open {
        let p = crate::plugins::lock_plugins(&s.plugins);
        let mut card = col().key("plugins-menu").w_full().padding(8.0).gap(6.0)
            .radius(radius::SM).fill(tk.card)
            .child(text(t.plugins_sec).key("plugins-menu-title")
                .font(type_::SECTION).color(tk.text_secondary));
        let cmds = p.enabled_commands();
        if cmds.is_empty() {
            card = card.child(text(t.no_plugin_commands)
                .key("plugins-menu-empty").font(type_::BODY).color(tk.text_secondary));
        }
        for (plugin, cmd) in &cmds {
            let label = match &cmd.hotkey_hint {
                Some(h) => format!("{} ({h})", cmd.title),
                None => cmd.title.clone(),
            };
            let (plugin, id, title) = (plugin.clone(), cmd.id.clone(), cmd.title.clone());
            card = card.child(
                text(label).key(format!("plugin-cmd-{}", cmd.id)).font(type_::BODY)
                    .color(tk.text).px(8.0).py(4.0).radius(radius::SM)
                    .hover(tk.control_track)
                    .hover_motion(hover_in(), hover_out())
                    .on_press(move |st: &mut State| {
                        st.run_plugin_command(plugin.clone(), title.clone(), id.clone())
                    }),
            );
        }
        body = body.child(card);
    }
    if let Some(msg) = toast {
        body = body.child(text(msg).key("toast").font(type_::LABEL).color(tk.text)
            .px(10.0).py(6.0).radius(radius::SM).fill(tk.card)
            .border(1.0, tk.border));
    }
    Some(body)
}

#[cfg(not(desktop))]
fn plugins_overlay(_s: &State, _tk: TokenTable) -> Option<El> {
    None
}

/// Ctrl+K path-search modal: a full-window dim backdrop with a centered
/// dialog card (autofocus query field + matching library paths). Up/Down
/// move the highlight, Enter opens the selected note, Esc and outside
/// clicks close (Esc through `handle_shortcut`'s capture ladder, outside
/// clicks through the card's `modal(true, ..)` light dismiss); clicking a
/// row opens it too.
fn search_overlay(s: &State, tk: TokenTable) -> El {
    let t = s.t();
    let matches = s.search_matches();
    let sel = s.search_sel.min(matches.len().saturating_sub(1));
    let mut list = col().key("search-list").w_full().gap(2.0);
    if matches.is_empty() {
        list = list.child(text(t.search_empty).key("search-empty")
            .font(type_::BODY).color(tk.text_secondary));
    }
    for (i, p) in matches.iter().enumerate() {
        list = list.child(
            text(p.clone()).key(format!("search-item-{p}")).w_full().px(8.0).py(4.0)
                .radius(radius::SM).hover(tk.control_track)
                .hover_motion(hover_in(), hover_out())
                .truncate()
                .fill(if i == sel { tk.control_track } else { Color::TRANSPARENT })
                .on_press(move |st: &mut State| {
                    st.search_sel = i;
                    st.open_search_selection();
                }),
        );
    }
    let card = col().key("search-card").role("dialog").label(t.search_title)
        .w(520.0).max_w_full().h(420.0).padding(12.0).gap(8.0)
        .radius(radius::SM).fill(tk.card)
        // Paper softening: the shadow layers the dialog; no full outline.
        .shadow(4.0, 24.0, Color::BLACK.alpha(0.35))
        .transition(Transition::scale(0.98))
        .transition_motion(enter_in(), exit_out())
        .modal(true, |st: &mut State| st.search_open = false)
        .child(text(t.search_title).key("search-title")
            .font(type_::SECTION).color(tk.text_secondary))
        .child(text_input(&s.search_edit, type_::BODY)
            .key("search-input").autofocus()
            .label(t.search_input_label)
            .w_full().h(30.0).px(8.0).radius(radius::SM)
            .fill(tk.control_track).color(tk.text)
            .on_edit(|st: &mut State| &mut st.search_edit))
        .child(el().key("search-scroll").w_full().grow(1.0).min_h(0.0)
            .child(list.scroll(ScrollSpec { stick_bottom: false }).shrink().min_h(0.0)));
    el().key("search-backdrop").absolute(0.0, 0.0).w_full().h_full()
        .fill(Color::BLACK.alpha(0.35))
        .center()
        .child(card)
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen(start))]
pub fn start() {
    #[allow(unused_mut)]
    let mut spec = AppSpec::new("noter", (1280.0, 800.0), State::init, view);
    #[cfg(desktop)]
    {
        // AI answers land on the worker pool; wake + drain them here. The
        // same waker also lets the sync threads wake the UI so pulled
        // remote changes are applied by the poll hook right away.
        spec.setup = Some(|s: &mut State, waker| {
            crate::ai::setup_ai(s, waker.clone());
            if let Some(h) = &s.sync {
                if let Ok(mut slot) = h.waker.lock() {
                    *slot = Some(waker);
                }
            }
            // Startup note is selected in init_desktop: take its edit lock
            // now that the waker is installed (silent on any failure).
            if let (Some(h), Some(path)) = (&s.sync, s.selected.clone()) {
                lock_switch(h, None, Some(path));
            }
        });
        spec.poll = Some(|s: &mut State, now: f64, tx: &mut rune::Tx| {
            let ai_changed = crate::ai::poll_ai(s, tx);
            let sync_changed = poll_remote_changes(s);
            // Drag-hover auto-expand: the `HOVER_EXPAND_WAKE` fired (or an
            // AI/sync wake landed after the deadline) while a directory drag
            // still hovers a row → expand it. Before the deadline (an early
            // unrelated wake) do nothing; the deadline wake re-runs poll.
            let mut hover_changed = false;
            if let (Some(id), Some(armed)) = (s.drag_over.clone(), s.drag_over_at) {
                if now - armed >= f64::from(secs(MOTION_HOVER_EXPAND_MS)) {
                    s.hover_expand_row(&id);
                    s.drag_over_at = None;
                    hover_changed = true;
                }
            }
            ai_changed || sync_changed || hover_changed
        });
    }
    let app = rune::App::new(spec).on_key_capture(handle_shortcut);
    app.run();
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;

    /// Ctrl+L core: the caret's task line is found and toggled; non-task
    /// lines yield None so the key falls through to the focused control.
    #[test]
    fn caret_task_line_resolves_and_skips_non_tasks() {
        let text = "plain line\n- [ ] open\n- [x] done\n### heading\n";
        assert_eq!(caret_task_line(text, 12), Some(2), "caret in the open task line");
        assert_eq!(caret_task_line(text, 25), Some(3), "caret in the done task line");
        assert_eq!(caret_task_line(text, 0), None, "plain line is not a task");
        assert_eq!(caret_task_line(text, text.len() - 1), None, "heading is not a task");
        // Focus clamped past EOF lands on the last (heading) line.
        assert_eq!(caret_task_line(text, text.len() + 100), None);
    }

    #[test]
    fn focus_line_indexes_by_newlines() {
        assert_eq!(focus_line("a\nb\nc", 0), 0);
        assert_eq!(focus_line("a\nb\nc", 2), 1);
        assert_eq!(focus_line("a\nb\nc", 4), 2);
        assert_eq!(focus_line("a\nb\nc", 99), 2, "clamped to the last line");
        assert_eq!(focus_line("", 0), 0);
    }

    /// Pulled path decision: unchanged content keeps, unsaved edits prompt,
    /// a clean editor silently reloads.
    #[cfg(desktop)]
    #[test]
    fn pull_decision_matches_the_remote_change_policy() {
        use PullDecision::{Banner, Keep, Reload};
        assert_eq!(pull_decision("same", "same", false), Keep);
        assert_eq!(pull_decision("same", "same", true), Keep);
        assert_eq!(pull_decision("old", "new", false), Reload);
        assert_eq!(pull_decision("my edits", "remote new", true), Banner);
    }

    /// Conflict copies map back to their original path; plain paths do not.
    #[cfg(desktop)]
    #[test]
    fn conflict_base_strips_the_numbered_copy_suffix() {
        assert_eq!(
            conflict_base("notes/a.conflict-1.md").as_deref(),
            Some("notes/a.md")
        );
        assert_eq!(
            conflict_base("notes/a.conflict-12.md").as_deref(),
            Some("notes/a.md")
        );
        assert_eq!(
            conflict_base("a.conflict-2"),
            None,
            "no extension after the copy number"
        );
        assert_eq!(conflict_base("notes/plain.md"), None);
    }

    /// Edit-session lock state machine (SSE lock_changed + heartbeat 409).
    #[cfg(desktop)]
    #[test]
    fn lock_events_drive_the_banner_state() {
        let mut ui = SyncUi {
            email: Some("me@v.w".to_string()),
            ..SyncUi::default()
        };
        // Foreign acquire on another path: banner up.
        assert!(apply_lock_event_to_ui(&mut ui, "acquired", "b.md", "other@v.w"));
        assert_eq!(ui.lock_blocked.as_deref(), Some("b.md"));
        assert_eq!(ui.lock_holder_email.as_deref(), Some("other@v.w"));
        // Duplicate event: no visible change.
        assert!(!apply_lock_event_to_ui(&mut ui, "acquired", "b.md", "other@v.w"));
        // Foreign release on that path: banner cleared.
        assert!(apply_lock_event_to_ui(&mut ui, "released", "b.md", "other@v.w"));
        assert_eq!(ui.lock_blocked, None);

        // Our own acquire broadcast (holder email = logged-in email) is
        // ignored: lock_switch owns the held state.
        assert!(!apply_lock_event_to_ui(&mut ui, "acquired", "a.md", "me@v.w"));

        // We hold a.md; the server reports it released (our push claimed it).
        ui.lock_held = Some("a.md".to_string());
        assert!(apply_lock_event_to_ui(&mut ui, "released", "a.md", "me@v.w"));
        assert_eq!(ui.lock_held, None);
        assert_eq!(ui.lock_blocked, None);

        // We hold a.md and it expired + was taken: banner with the taker.
        ui.lock_held = Some("a.md".to_string());
        assert!(apply_lock_event_to_ui(&mut ui, "expired", "a.md", "other@v.w"));
        assert_eq!(ui.lock_held, None);
        assert_eq!(ui.lock_blocked.as_deref(), Some("a.md"));
        assert_eq!(ui.lock_holder_email.as_deref(), Some("other@v.w"));
    }

    /// The edit-session id generator yields distinct ids within a run.
    #[cfg(desktop)]
    #[test]
    fn session_ids_are_distinct() {
        let a = random_session_id();
        let b = random_session_id();
        assert_ne!(a, b);
        assert!(a.starts_with("sess-"));
    }
}

#[cfg(test)]
mod list_helpers_tests {
    use super::*;

    /// parent_dir splits the last path segment; top-level files have none.
    #[test]
    fn parent_dir_splits_the_last_segment() {
        assert_eq!(parent_dir("Work Notes/a.md").as_deref(), Some("Work Notes"));
        assert_eq!(parent_dir("a/b/c.md").as_deref(), Some("a/b"));
        assert_eq!(parent_dir("top.md"), None);
    }

    /// note_title prefers the first H1 and falls back to the file stem.
    #[test]
    fn note_title_uses_the_first_heading_else_the_stem() {
        assert_eq!(note_title("d/x.md", "# Plan\n\ntext"), "Plan");
        assert_eq!(note_title("d/x.md", "no heading here"), "x");
        assert_eq!(note_title("solo.md", ""), "solo");
    }

    /// note_summary returns the first non-empty paragraph, flattened.
    #[test]
    fn note_summary_takes_the_first_paragraph() {
        assert_eq!(
            note_summary("# H\n\nfirst para\n\nsecond"),
            "first para"
        );
        assert_eq!(note_summary("# only heading"), "");
    }

    /// headings_of collects H1-H3 (skipping deeper levels) in order,
    /// recursing into quotes and lists.
    #[test]
    fn headings_of_collects_h1_to_h3_in_order() {
        let doc = noter_markdown::parse_document_tree(
            "# One\n\ntext\n\n## Two\n\n> ### Quoted\n\n#### Too deep\n",
        );
        assert_eq!(
            headings_of(&doc.blocks),
            vec![
                (1u8, String::from("One")),
                (2, String::from("Two")),
                (3, String::from("Quoted")),
            ],
            "actual: {:?}",
            headings_of(&doc.blocks)
        );
    }

    /// list_paths scopes by directory and sorts by the active key.
    #[test]
    fn list_paths_scopes_and_sorts() {
        let note = |p: &str| NoteDoc { path: String::from(p), text: TextEdit::new("# T\n") };
        let mut s = State {
            notes: vec![note("b/second.md"), note("a/first.md"), note("top.md")],
            list_dir: Some(String::from("a")),
            list_sort: ListSort::Title,
            list_sort_desc: false,
            mtimes: vec![
                (String::from("b/second.md"), 10),
                (String::from("a/first.md"), 99),
                (String::from("top.md"), 5),
            ],
            ..State::demo_state()
        };
        assert_eq!(s.list_paths(), vec!["a/first.md"]);
        s.list_dir = None;
        assert_eq!(
            s.list_paths(),
            vec!["b/second.md", "a/first.md", "top.md"],
            "title sort ascending: all titles equal (T) -> stable order"
        );
        s.list_sort = ListSort::Updated;
        s.list_sort_desc = true;
        assert_eq!(
            s.list_paths(),
            vec!["a/first.md", "b/second.md", "top.md"],
            "mtime sort descending"
        );
        s.list_sort_desc = false;
        assert_eq!(s.list_paths().first().map(String::as_str), Some("top.md"));
    }

    /// The live list filter keeps only notes whose display title contains
    /// the query (case-insensitive); an empty query restores everything.
    #[test]
    fn list_filter_matches_titles_case_insensitively() {
        let mk = |p: &str, title: &str| NoteDoc {
            path: String::from(p),
            text: TextEdit::new(&format!("# {title}\n")),
        };
        let mut s = State {
            notes: vec![mk("a/Rust Tips.md", "Rust Tips"), mk("b/Go Notes.md", "Go Notes")],
            ..State::demo_state()
        };
        // Empty query: everything visible.
        assert_eq!(s.list_paths().len(), 2);
        s.list_filter = TextEdit::new(String::from("rust"));
        let paths = s.list_paths();
        assert_eq!(paths, vec!["a/Rust Tips.md"]);
        // Case-insensitive on the query side too.
        s.list_filter = TextEdit::new(String::from("RUST"));
        assert_eq!(s.list_paths(), vec!["a/Rust Tips.md"]);
        // No match: empty result.
        s.list_filter = TextEdit::new(String::from("python"));
        assert!(s.list_paths().is_empty());
        s.list_filter = TextEdit::new(String::new());
        assert_eq!(s.list_paths().len(), 2, "clearing the filter restores all");
    }

    /// The live tree filter drops model rows whose label does not match
    /// (case-insensitive); the "All notes" root always shows, a matching
    /// parent keeps its subtree navigable, and an empty query restores all.
    #[test]
    fn tree_row_visible_filters_labels() {
        let mut s = State::demo_state();
        s.notes = vec![NoteDoc {
            path: String::from("work/plan.md"),
            text: TextEdit::new("# Plan\n"),
        }, NoteDoc {
            path: String::from("personal/diary.md"),
            text: TextEdit::new("# Diary\n"),
        }];
        s.rebuild_tree();
        // Everything visible with an empty query (root + work + personal
        // + .trash).
        assert_eq!(s.tree_model.visible_len(), 4);
        // Case-insensitive match: only the matching label's subtree.
        s.tree_filter = TextEdit::new(String::from("wORk"));
        s.apply_tree_filter();
        assert!(s.tree_model.is_match("work"), "case-insensitive match");
        assert!(s.tree_model.contains("work"));
        assert!(!s.tree_model.is_match("personal"));
        // Clearing restores everything.
        s.tree_filter = TextEdit::new(String::new());
        s.apply_tree_filter();
        assert!(s.tree_model.is_match("personal"), "empty filter shows everything again");
    }

    /// Directory creation: mkdir_confirm registers a pending ghost under
    /// the parent, nested paths materialize as indented tree rows, and the
    /// parent chain is force-expanded so the new node is visible.
    #[test]
    fn mkdir_creates_nested_pending_dirs() {
        let mut s = State::demo_state();
        s.begin_new_dir(String::from("Work"));
        // Simulate typing the name, then Enter.
        if let Some((_, edit)) = s.mkdir.as_mut() {
            *edit = TextEdit::new(String::from(" Sub "));
        }
        s.mkdir_confirm();
        assert!(s.mkdir.is_none(), "overlay closed after confirm");
        assert!(s.pending_dirs.contains(&String::from("Work/Sub")), "nested pending dir registered");
        // Tree renders it as a depth-1 row under Work.
        let rows = build_tree(&[], &s.pending_dirs.clone());
        let sub = rows.iter().find(|r| r.key == "Work/Sub").expect("Work/Sub row");
        assert_eq!(sub.depth, 1.0);
        assert!(sub.ghost, "pending until its first note lands");
        // Deeper nesting: a child under the new dir.
        s.begin_new_dir(String::from("Work/Sub"));
        if let Some((_, edit)) = s.mkdir.as_mut() {
            *edit = TextEdit::new(String::from("Deep"));
        }
        s.mkdir_confirm();
        assert!(s.pending_dirs.contains(&String::from("Work/Sub/Deep")));
        let rows = build_tree(&[], &s.pending_dirs.clone());
        let deep = rows.iter().find(|r| r.key == "Work/Sub/Deep").expect("deep row");
        assert_eq!(deep.depth, 2.0);
        // Collapsed parents are re-expanded so the new row shows.
        assert_eq!(s.tree_expanded.get("Work"), Some(&true));
        assert_eq!(s.tree_expanded.get("Work/Sub"), Some(&true));
        // Empty names are rejected: no overlay change, no dir.
        s.begin_new_dir(String::from("Work"));
        if let Some((_, edit)) = s.mkdir.as_mut() {
            *edit = TextEdit::new(String::from("   "));
        }
        s.mkdir_confirm();
        assert!(!s.pending_dirs.iter().any(|d| d.ends_with("/Sub") && d != "Work/Sub"));
    }

    /// create_subdir guards: duplicate names and path separators are
    /// rejected (state-level, no GUI). Uses the in-memory demo state so
    /// parallel tests and prior runs' settings files cannot leak state.
    #[test]
    fn create_subdir_rejects_duplicates_and_slashes() {
        let mut s = State::demo_state();
        s.create_subdir("", "Notes");
        s.create_subdir("", "Notes");
        assert_eq!(s.pending_dirs, vec![String::from("Notes")], "duplicate ignored");
        s.create_subdir("Notes", "a/b");
        assert!(!s.pending_dirs.iter().any(|d| d.contains('/')), "slash rejected");        // A real directory (materialized notes) still accepts a new child;
        // create_subdir only blocks when the exact pending path already
        // exists or a note lives under the requested prefix.
        s.create_subdir("Real", "Archive");
        assert!(s.pending_dirs.contains(&String::from("Real/Archive")));
    }

    /// The tree lists directories only (notes never appear as rows), the
    /// "All notes" root first, counts are direct children, ghost rows mark
    /// pending empty directories and `.trash` stays last.
    #[test]
    fn tree_lists_directories_only() {
        let paths = vec![
            String::from("b/one.md"),
            String::from("a/b/deep.md"),
            String::from("top.md"),
        ];
        let pending = vec![String::from("b/c")];
        let rows = build_tree(&paths, &pending);
        assert!(rows.first().unwrap().all, "the all-notes root is the first row");
        assert!(rows.iter().all(|r| r.key.is_empty() || r.key == ".trash" || !r.key.ends_with(".md")), "no file rows in the tree");
        let keys: Vec<&str> = rows.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(
            keys,
            vec!["", "a", "a/b", "b", "b/c", ".trash"],
            "sorted dirs with parents before children, trash last"
        );
        let ab = rows.iter().find(|r| r.key == "a/b").unwrap();
        assert_eq!(ab.count, 1);
        assert!(!ab.ghost);
        let bc = rows.iter().find(|r| r.key == "b/c").unwrap();
        assert!(bc.ghost, "a pending dir without notes is a ghost row");
        assert_eq!(bc.count, 0);
        assert!(rows.last().unwrap().trash);
    }

    /// create_subdir registers a pending ghost directory; renaming and
    /// deleting it only move/remove the pending entry.
    #[test]
    fn pending_subdir_lifecycle() {
        let mut s = State::demo_state();
        s.pending_dirs.clear();
        s.mkdir = Some((String::from("zzq"), TextEdit::new(String::from("  notes "))));
        s.mkdir_confirm();
        assert_eq!(s.pending_dirs, vec![String::from("zzq/notes")]);
        assert!(s.tree.iter().any(|r| r.key == "zzq/notes" && r.ghost));
        s.rename = Some(RenameData {
            old: String::from("zzq/notes"),
            edit: TextEdit::new(String::from("docs")),
            is_dir: true,
        });
        s.rename_confirm();
        assert_eq!(s.pending_dirs, vec![String::from("zzq/docs")]);
        s.delete_pending_dir("zzq/docs");
        assert!(s.pending_dirs.is_empty());
        assert!(!s.tree.iter().any(|r| r.key == "zzq/docs"));
    }
}

#[cfg(test)]
mod sidebar_batch_c_tests {
    use super::*;

    /// The tree row's context target: the virtual root, pending ghost
    /// directories and real directories map to their `Ctx` variants.
    #[test]
    fn tree_ctx_target_maps_row_ids() {
        let mut s = State::demo_state();
        s.pending_dirs = vec![String::from("a/b/c")];
        assert!(matches!(tree_ctx_target(&s, ALL_KEY).0, Ctx::Root));
        assert!(matches!(tree_ctx_target(&s, "a/b/c").0, Ctx::GhostDir(_)));
        assert!(matches!(tree_ctx_target(&s, "Work").0, Ctx::Dir(_)));
    }

    /// The desktop popup menu for a directory follows the EdgeEver order
    /// (spec 3): create note, create sub-notebook, rename, copy path,
    /// separator, destructive delete. EdgeEver-only semantics (import,
    /// appearance, hide, share) are absent.
    #[cfg(desktop)]
    #[test]
    fn ctx_menu_dir_follows_edgever_order() {
        let s = State::demo_state();
        let menu = ctx_popup_menu(&s, &Ctx::Dir(String::from("Work")));
        let ids: Vec<String> = menu
            .entries
            .iter()
            .filter_map(|e| match e {
                rune::PopupEntry::Item(i) => Some(String::from(i.id())),
                rune::PopupEntry::Separator => Some(String::from("---")),
                _ => None,
            })
            .collect();
        assert_eq!(
            ids,
            ["ctx-new", "ctx-newdir", "ctx-rename", "ctx-copyid", "---", "ctx-delete"]
        );
        let del = menu.entries.iter().find_map(|e| match e {
            rune::PopupEntry::Item(i) if i.id() == "ctx-delete" => Some(i),
            _ => None,
        });
        assert!(del.is_some_and(|i| i.is_destructive()), "delete is destructive");
    }

    /// Drop move: dragging a directory into another rewrites every note
    /// path (and ghost children) under the dragged prefix.
    #[test]
    fn move_dir_into_rewrites_paths() {
        let mut s = State::demo_state();
        s.notes = vec![
            NoteDoc { path: String::from("src/a.md"), text: TextEdit::new("# A\n") },
            NoteDoc { path: String::from("src/deep/b.md"), text: TextEdit::new("# B\n") },
            NoteDoc { path: String::from("dst/c.md"), text: TextEdit::new("# C\n") },
        ];
        s.pending_dirs = vec![String::from("src/ghost")];
        s.rebuild_tree();
        s.move_dir_into("src", "dst");
        let paths: Vec<String> = s.notes.iter().map(|n| n.path.clone()).collect();
        assert!(paths.contains(&String::from("dst/src/a.md")));
        assert!(paths.contains(&String::from("dst/src/deep/b.md")));
        assert!(paths.contains(&String::from("dst/c.md")), "unrelated notes stay put");
        assert_eq!(s.pending_dirs, vec![String::from("dst/src/ghost")]);
    }

    /// Drop move to the "All notes" root moves the directory to the top
    /// level.
    #[test]
    fn move_dir_into_root_unnest() {
        let mut s = State::demo_state();
        s.notes = vec![NoteDoc {
            path: String::from("a/b/deep.md"),
            text: TextEdit::new("# D\n"),
        }];
        s.rebuild_tree();
        s.move_dir_into("a/b", "");
        assert_eq!(s.notes[0].path, "b/deep.md");
    }

    /// A drop that would collide with an existing target path is refused.
    #[test]
    fn move_dir_into_refuses_collisions() {
        let mut s = State::demo_state();
        s.notes = vec![
            NoteDoc { path: String::from("src/a.md"), text: TextEdit::new("# A\n") },
            NoteDoc { path: String::from("dst/src/a.md"), text: TextEdit::new("# X\n") },
        ];
        s.rebuild_tree();
        s.move_dir_into("src", "dst");
        assert_eq!(s.notes[0].path, "src/a.md", "collision refused, no move");
    }

    /// Moving a directory into its own descendant is refused by the
    /// accept predicate (and the move would be a no-op loop).
    #[test]
    fn move_dir_into_own_descendant_is_noop() {
        let mut s = State::demo_state();
        s.notes = vec![NoteDoc {
            path: String::from("src/inner/a.md"),
            text: TextEdit::new("# A\n"),
        }];
        s.rebuild_tree();
        s.move_dir_into("src", "src/inner");
        assert_eq!(s.notes[0].path, "src/inner/a.md", "unchanged");
    }

    /// Note move (context menu / card drag drop): the note lands under the
    /// target directory with the same file name; the selection follows.
    #[test]
    fn move_note_into_rewrites_path() {
        let mut s = State::demo_state();
        s.notes = vec![NoteDoc {
            path: String::from("src/a.md"),
            text: TextEdit::new("# A\n"),
        }];
        s.rebuild_tree();
        s.selected = Some(String::from("src/a.md"));
        s.move_note_into("src/a.md", "dst");
        assert_eq!(s.notes[0].path, "dst/a.md");
        assert_eq!(s.selected.as_deref(), Some("dst/a.md"), "selection follows the move");
    }

    /// Moving a note to the "All notes" root ("") strips the directory.
    #[test]
    fn move_note_into_root() {
        let mut s = State::demo_state();
        s.notes = vec![NoteDoc {
            path: String::from("a/b/deep.md"),
            text: TextEdit::new("# D\n"),
        }];
        s.rebuild_tree();
        s.move_note_into("a/b/deep.md", "");
        assert_eq!(s.notes[0].path, "deep.md");
    }

    /// A name collision in the target notebook is refused (matching
    /// `move_dir_into`); the note stays put.
    #[test]
    fn move_note_into_refuses_collisions() {
        let mut s = State::demo_state();
        s.notes = vec![
            NoteDoc { path: String::from("src/a.md"), text: TextEdit::new("# A\n") },
            NoteDoc { path: String::from("dst/a.md"), text: TextEdit::new("# X\n") },
        ];
        s.rebuild_tree();
        s.move_note_into("src/a.md", "dst");
        assert_eq!(s.notes[0].path, "src/a.md", "collision refused, no move");
        assert_eq!(s.notes[1].path, "dst/a.md", "target untouched");
    }

    /// The pure target-path helper: same-path moves and missing file names
    /// are `None` (the caller no-ops), root and nested targets concatenate.
    #[test]
    fn move_note_target_cases() {
        assert_eq!(move_note_target("src/a.md", "dst"), Some(String::from("dst/a.md")));
        assert_eq!(move_note_target("a/b/deep.md", ""), Some(String::from("deep.md")));
        assert_eq!(move_note_target("a.md", "dst"), Some(String::from("dst/a.md")));
        assert_eq!(move_note_target("src/a.md", "src"), None, "already there");
        assert_eq!(move_note_target("a.md", ""), None, "root to root");
    }
}

#[cfg(test)]
mod toolbar_tests {
    use super::*;

    /// Wrap: a selection gains markers and stays selected as the body.
    #[test]
    fn wrap_marker_wraps_and_selects_the_body() {
        let mut e = TextEdit::new(String::from("hello"));
        e.set_selection(0, 5);
        toggle_wrap_marker(&mut e, "**", "text");
        assert_eq!(e.text, "**hello**");
        let (a, b) = primary_range(&e);
        assert_eq!((a, b), (2, 7));
    }

    /// Toggle: a fully wrapped selection unwraps.
    #[test]
    fn wrap_marker_unwraps_a_fully_wrapped_selection() {
        let mut e = TextEdit::new(String::from("**hello**"));
        e.set_selection(0, 9);
        toggle_wrap_marker(&mut e, "**", "text");
        assert_eq!(e.text, "hello");
        let (a, b) = primary_range(&e);
        assert_eq!((a, b), (0, 5));
    }

    /// Empty selection: marker + placeholder, placeholder selected.
    #[test]
    fn wrap_marker_empty_selection_inserts_a_selected_placeholder() {
        let mut e = TextEdit::new(String::from("ab"));
        e.set_selection(1, 1);
        toggle_wrap_marker(&mut e, "*", "text");
        assert_eq!(e.text, "a*text*b");
        let (a, b) = primary_range(&e);
        assert_eq!((a, b), (2, 6));
    }

    /// Heading toggles on and off on the caret's line.
    #[test]
    fn heading_toggles_on_and_off() {
        let mut e = TextEdit::new(String::from("Title\nbody"));
        e.set_selection(2, 2);
        toggle_heading(&mut e, 1);
        assert!(e.text.starts_with("# Title\n"));
        toggle_heading(&mut e, 1);
        assert!(e.text.starts_with("Title\n"));
    }

    /// Heading on another level is replaced, not stacked.
    #[test]
    fn heading_upgrade_replaces_a_lower_level() {
        let mut e = TextEdit::new(String::from("# Title\n"));
        e.set_selection(0, 0);
        toggle_heading(&mut e, 2);
        assert!(e.text.starts_with("## Title\n"), "actual: {:?}", e.text);
    }

    /// Line prefixes (quote/list markers) toggle on and off.
    #[test]
    fn line_prefix_toggles() {
        let mut e = TextEdit::new(String::from("item"));
        toggle_line_prefix(&mut e, "- ");
        assert_eq!(e.text, "- item");
        toggle_line_prefix(&mut e, "- ");
        assert_eq!(e.text, "item");
    }

    /// Code block and table inserts start on a fresh line when the caret is
    /// mid-line.
    #[test]
    fn code_block_and_table_start_on_fresh_lines() {
        let mut e = TextEdit::new(String::from("abc"));
        e.set_selection(1, 1);
        insert_code_block(&mut e);
        assert!(e.text.starts_with("a\n```\n\n```\n"), "{}", e.text);
        let mut t = TextEdit::new(String::from("abc"));
        t.set_selection(1, 1);
        insert_table(&mut t);
        assert!(t.text.starts_with("a\n| Header | Header |\n| --- | --- |"), "{}", t.text);
    }

    /// HR insert starts on a fresh line when the caret is mid-line.
    #[test]
    fn hr_insert_starts_on_a_fresh_line() {
        let mut e = TextEdit::new(String::from("abc"));
        e.set_selection(1, 1);
        insert_horizontal_rule(&mut e);
        assert!(e.text.starts_with("a\n---\n\nb"), "{}", e.text);
        let mut e2 = TextEdit::new(String::from("x\n"));
        e2.set_selection(e2.text.len(), e2.text.len());
        insert_horizontal_rule(&mut e2);
        assert!(e2.text.starts_with("x\n---\n"), "{}", e2.text);
    }

    /// Link: the selection becomes the label, the url segment is selected.
    #[test]
    fn link_wraps_the_selection_and_selects_the_url() {
        let mut e = TextEdit::new(String::from("doc"));
        e.set_selection(0, 3);
        insert_link(&mut e, "text");
        assert_eq!(e.text, "[doc](url)");
        let (a, b) = primary_range(&e);
        assert_eq!(&e.text[a..b], "url");
    }

    /// ATX stripping only accepts real headings (space after the hashes).
    #[test]
    fn strip_atx_heading_only_takes_real_headings() {
        assert_eq!(strip_atx_heading("# H"), "H");
        assert_eq!(strip_atx_heading("### H"), "H");
        assert_eq!(strip_atx_heading("#htag"), "#htag");
        assert_eq!(strip_atx_heading("plain"), "plain");
        assert_eq!(strip_atx_heading("#"), "");
    }

    /// The sidebar TreeModel mirrors the app tree: parents before children,
    /// the virtual root and `.trash` at top level, ghost rows as leaves,
    /// dirs with children as branches.
    #[test]
    fn tree_model_mirrows_build_tree() {
        let mut s = State::demo_state();
        s.notes = vec![NoteDoc {
            path: String::from("a/b/deep.md"),
            text: TextEdit::new("# D\n"),
        }, NoteDoc {
            path: String::from("top.md"),
            text: TextEdit::new("# T\n"),
        }];
        s.pending_dirs = vec![String::from("a/b/c")];
        s.rebuild_tree();
        let m = &s.tree_model;
        assert!(m.contains(ALL_KEY) && m.contains(".trash"));
        assert!(m.contains("a") && m.contains("a/b") && m.contains("a/b/c"));
        // Branch markers: parents of children are branches, the ghost leaf
        // is not.
        assert!(m.is_branch("a"));
        assert!(m.is_branch("a/b"));
        assert!(!m.is_branch("a/b/c"), "ghost rows stay leaves");
        assert!(!m.is_branch(".trash"));
        // Selection mirrors the list scope (default: the root).
        assert!(m.is_selected(ALL_KEY));
        s.list_dir = Some(String::from("a"));
        s.rebuild_tree_model();
        assert!(s.tree_model.is_selected("a"));
    }

    /// Expansion state persists through model rebuilds: closing a folder
    /// records `false` in `tree_expanded` (the app default is open) and a
    /// rebuild re-applies it.
    #[test]
    fn tree_expansion_persists_through_rebuild() {
        let mut s = State::demo_state();
        s.notes = vec![NoteDoc {
            path: String::from("a/b/deep.md"),
            text: TextEdit::new("# D\n"),
        }];
        s.rebuild_tree();
        assert!(s.tree_model.is_expanded("a"), "default is expanded");
        // The `on_toggle` handler persists what the widget reports.
        s.tree_expanded.insert(String::from("a"), false);
        s.rebuild_tree();
        assert!(!s.tree_model.is_expanded("a"), "rebuild restores the closed state");
        assert!(s.tree_model.is_branch("a"), "a keeps its chevron (it still has children)");
    }

    /// The `Tree` selection handler maps model ids to list scopes: the
    /// root clears, a directory selects, trash selects the trash scope.
    #[test]
    fn tree_scope_select_maps_ids() {
        let mut s = State::demo_state();
        s.tree_scope_select("Work");
        assert_eq!(s.list_dir.as_deref(), Some("Work"));
        s.tree_scope_select(ALL_KEY);
        assert_eq!(s.list_dir, None);
        s.tree_scope_select(".trash");
        assert_eq!(s.list_dir.as_deref(), Some(".trash"));
    }

    /// The rename/mkdir overlays mount directly in the root children (the
    /// search-host pattern): opening the rename overlay puts the
    /// `rename-overlay` element in the tree, and the old wrapper-host key
    /// (`rename-host`) is gone — a wrapper would have let the absolute
    /// backdrop resolve against a zero-height flow row at the bottom of
    /// the root column.
    #[test]
    fn overlays_mount_at_the_root_without_hosts() {
        let mut rt = rune::Runtime::new(State::demo_state(), view, (800.0, 600.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(|s: &mut State, _| {
            s.begin_rename_dir(String::from("Work"));
        });
        rt.frame(0.0);
        let keys: Vec<Option<String>> = rt.elements().into_iter().map(|e| e.key).collect();
        assert!(keys.iter().any(|k| k.as_deref() == Some("rename-overlay")), "the overlay element mounts");
        assert!(!keys.iter().any(|k| k.as_deref() == Some("rename-host")), "no wrapper host");
        assert!(!keys.iter().any(|k| k.as_deref() == Some("mkdir-host")), "no wrapper host");
        rt.update(|s: &mut State, _| s.rename = None);
        rt.frame(0.0);
        let keys: Vec<Option<String>> = rt.elements().into_iter().map(|e| e.key).collect();
        assert!(!keys.iter().any(|k| k.as_deref() == Some("rename-overlay")), "closing removes the overlay");
    }

    /// Accent preset application, end to end at the view layer: selecting a
    /// preset persists in `Settings.accent`, the rebuilt view keeps the
    /// swatch row mounted (the rebuild ran), and the token resolution the
    /// view performs yields the preset color — the chain
    /// swatch press → set_settings → view rebuild → effective_tokens.
    /// Regression guard for the "accent picker does nothing" report.
    #[test]
    fn accent_preset_selection_flows_through_the_view_rebuild() {
        let mut rt = rune::Runtime::new(State::demo_state(), view, (1280.0, 800.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        // Open the settings page so the accent row mounts.
        rt.update(|s: &mut State, _| s.settings_open = true);
        rt.frame(0.0);
        let keys: Vec<Option<String>> = rt.elements().into_iter().map(|e| e.key).collect();
        assert!(keys.iter().any(|k| k.as_deref() == Some("set-accent-blue")), "blue swatch mounted");

        // Press the blue swatch through the real handler path.
        rt.update(|s: &mut State, _| st_settings_pick_accent(s, "blue"));
        rt.frame(0.0);
        rt.update(|s: &mut State, _| {
            assert_eq!(s.settings.accent.as_deref(), Some("blue"), "preset id persisted in settings");
            // The exact resolution `view` performs each rebuild:
            let accent = s.settings.accent.as_deref().and_then(|id| theme::accent_preset_color(id, false));
            let tk = theme::effective_tokens(false, s.settings.theme_pack.as_deref(), &s.theme_packs, accent);
            let builtin = theme::builtin_tokens(false);
            assert_ne!(tk.accent, builtin.accent, "preset accent overrides the built-in amber");
        });
    }
}

/// Test hook mirroring the blue swatch's `on_press` body (the closure itself
/// captures the rune `Tx` plumbing, so tests call this equivalent).
#[cfg(test)]
fn st_settings_pick_accent(s: &mut State, id: &str) {
    s.set_settings(|gg| gg.accent = Some(String::from(id)));
}

#[cfg(test)]
mod hover_spin_tests {
    use super::*;

    /// Headless regression for the hover_motion 100%-CPU spin (see
    /// docs/BACKLOG.md "Bug investigations"): after pointer input onto the
    /// app's real view — a WM_MOUSEMOVE onto tree rows is the live
    /// reproduction — the runtime's `animating` flag (the same flag the
    /// host uses to keep scheduling frames) must settle back to false
    /// within the curve durations plus margin. A permanently-true flag
    /// here is the exact "single core pegged forever" bug.
    ///
    /// Settle loop: `Runtime::frame` returns `animating`; the host keeps
    /// drawing only while it is true. We step 1/60 s frames until it drops,
    /// bounded by a generous limit (the hover curves are 0.1-0.18 s; the
    /// kit's control spring is 0.5 s).
    fn settle(rt: &mut rune::Runtime<State>, limit: f64) -> (bool, f64) {
        let mut t = 0.0;
        loop {
            if !rt.frame(1.0 / 60.0) {
                return (true, t);
            }
            t += 1.0 / 60.0;
            if t >= limit {
                return (false, t);
            }
        }
    }

    /// Presence-exit spin suspect: the right-press context menu (and every
    /// other overlay) mounts with `.transition(Transition::scale(0.98))` +
    /// `.transition_motion(enter_in(), exit_out())`. Opening and dismissing
    /// it must leave the runtime idle once the 0.15 s exit tween lands.
    #[test]
    fn hover_spin_settles_after_ctx_menu_open_and_close() {
        let s = State::demo_state();
        let mut rt = rune::Runtime::new(s, view, (1280.0, 800.0), rune::Env::new(true, 2.0));
        rt.frame(0.0);
        let _ = settle(&mut rt, 2.0);

        // Open the context menu through the app's own state (the same path
        // the tree row's on_menu handler takes) and let the enter tween land.
        rt.update(|s, _| s.ctx = Some(Ctx::Root));
        rt.frame(1.0 / 60.0);
        assert!(rt.animating(), "menu enter should animate");
        let (settled, t) = settle(&mut rt, 2.0);
        assert!(settled, "menu enter must settle; still animating at t={t:.3}s");

        // Dismiss it (light dismiss / item press both just clear s.ctx).
        rt.update(|s, _| s.ctx = None);
        rt.frame(1.0 / 60.0);
        let (settled, t) = settle(&mut rt, 2.0);
        assert!(settled, "menu exit must settle; still animating at t={t:.3}s");
        assert!(!rt.animating(), "runtime fully idle after ctx menu closed");
    }

    /// The exact live-repro input: the lead session posted a `WM_MOUSEMOVE`
    /// with `lParam = 0`, i.e. the pointer arriving at window (0, 0) — the
    /// top bar's left edge. Hovering there (and any top-bar pill row) must
    /// settle too.
    #[test]
    fn hover_spin_settles_after_pointer_at_window_origin() {
        let s = State::demo_state();
        let mut rt = rune::Runtime::new(s, view, (1280.0, 800.0), rune::Env::new(true, 2.0));
        rt.frame(0.0);
        let _ = settle(&mut rt, 2.0);
        assert!(!rt.animating(), "must be idle before input");

        rt.pointer_move(0.0, 0.0);
        rt.frame(1.0 / 60.0);
        let (settled, t) = settle(&mut rt, 2.0);
        assert!(settled, "hover at (0,0) must settle; still animating at t={t:.3}s");

        // And the top-bar pill rows near the left edge (hover_border +
        // hover_motion rows).
        rt.pointer_move(10.0, 10.0);
        rt.frame(1.0 / 60.0);
        let (settled, t) = settle(&mut rt, 2.0);
        assert!(settled, "hover near origin must settle; still animating at t={t:.3}s");
        assert!(!rt.animating(), "runtime fully idle");
    }

    #[test]
    fn hover_spin_settles_on_the_real_app_view() {
        let s = State::demo_state();
        let mut rt = rune::Runtime::new(s, view, (1280.0, 800.0), rune::Env::new(true, 2.0));
        rt.frame(0.0);
        let _ = settle(&mut rt, 2.0); // drain the first-commit tail
        assert!(!rt.animating(), "app view must be idle before any input");

        // Hover the sidebar's "+" affordance (a hover_motion row).
        let (x, y) = rt.find("tree-add-notebook").expect("tree-add-notebook mounted");
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        let (settled, t) = settle(&mut rt, 2.0);
        assert!(settled, "hover on tree-add-notebook must settle; still animating at t={t:.3}s");

        // Move onto an actual tree row (the rune-kit Tree widget's own
        // hover + chevron motion), then between two rows.
        let row = rt.find_by_role("treeitem", "Work Notes").expect("tree row 'Work Notes' mounted");
        let cx = row.rect[0] + row.rect[2] / 2.0;
        let cy = row.rect[1] + row.rect[3] / 2.0;
        rt.pointer_move(cx, cy);
        rt.frame(1.0 / 60.0);
        let (settled, t) = settle(&mut rt, 2.0);
        assert!(settled, "hover on tree row must settle; still animating at t={t:.3}s");

        // Move across to the "New note" button (hover_motion + press_motion
        // + hover_brightness, the full interaction stack).
        let (x, y) = rt.find("new-note-btn").expect("new-note-btn mounted");
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        let (settled, t) = settle(&mut rt, 2.0);
        assert!(settled, "hover on new-note-btn must settle; still animating at t={t:.3}s");
        assert!(!rt.animating(), "runtime fully idle after hovering app view");
    }
}

#[cfg(test)]
mod pane_geometry_tests {
    use super::geometry::*;
    use super::*;

    /// Sidebar clamp: default inside the range, small and large values
    /// clamped to 180–420 (spec §2), non-finite falls back to the default.
    #[test]
    fn sidebar_width_clamps_to_spec_range() {
        assert!((clamp_sidebar_w(240.0) - 240.0).abs() < f32::EPSILON);
        assert!((clamp_sidebar_w(50.0) - SIDEBAR_MIN_W).abs() < f32::EPSILON);
        assert!((clamp_sidebar_w(900.0) - SIDEBAR_MAX_W).abs() < f32::EPSILON);
        assert!((clamp_sidebar_w(f32::NAN) - SIDEBAR_DEFAULT_W).abs() < f32::EPSILON);
    }

    /// List clamp: 300–800 range and the editor floor (spec §2: when the
    /// window shrinks, the list reaches its minimum first and the editor
    /// keeps >= 640).
    #[test]
    fn list_width_clamps_and_keeps_editor_floor() {
        let side = 240.0;
        // Wide window: the nominal 800 max applies (1700 − 240 − 640 = 820
        // > 800, so the nominal cap wins).
        let w = clamp_list_w(1000.0, 1700.0, side);
        assert!((w - LIST_MAX_W).abs() < f32::EPSILON);
        // Editor floor: 1200 − 240 = 960 available; 800 is capped to the
        // window cap 320 so the editor keeps 640.
        let w = clamp_list_w(1000.0, 1200.0, side);
        assert!((w - (1200.0 - side - EDITOR_MIN_W)).abs() < f32::EPSILON);
        // Below the list minimum: the list stays at 300 (the responsive
        // folds then take over), the editor keeps its floor.
        let w = clamp_list_w(1000.0, 900.0, side);
        assert!((w - LIST_MIN_W).abs() < f32::EPSILON);
        // Non-finite falls back to the default.
        assert!((clamp_list_w(f32::INFINITY, 1600.0, side) - LIST_DEFAULT_W).abs() < f32::EPSILON);
    }

    /// Effective sidebar width: collapsed = the 56px rail, expanded = the
    /// clamped stored width.
    #[test]
    fn sidebar_effective_width_rail_and_expanded() {
        assert!((sidebar_effective_w(true, 240.0) - SIDEBAR_RAIL_W).abs() < f32::EPSILON);
        assert!((sidebar_effective_w(false, 240.0) - 240.0).abs() < f32::EPSILON);
        assert!((sidebar_effective_w(false, 900.0) - SIDEBAR_MAX_W).abs() < f32::EPSILON);
    }

    /// Dragging the sidebar handle below the collapse point folds the pane
    /// into the rail; dragging back out re-expands (state-level, spec §2).
    #[test]
    fn sidebar_drag_collapse_threshold() {
        let mut s = State::demo_state();
        s.settings.sidebar_collapsed = false;
        s.settings.sidebar_width = 240.0;
        s.drag_sidebar_width(100.0);
        assert!(!s.settings.sidebar_collapsed);
        assert!((s.settings.sidebar_width - 180.0).abs() < f32::EPSILON, "clamped to min");
        s.drag_sidebar_width(60.0);
        assert!(s.settings.sidebar_collapsed, "≤ collapse point folds to the rail");
        s.drag_sidebar_width(300.0);
        assert!(!s.settings.sidebar_collapsed, "dragging out re-expands");
        assert!((s.settings.sidebar_width - 300.0).abs() < f32::EPSILON);
    }

    /// Persistence round-trip: the three new Settings fields survive a
    /// serde JSON round-trip (desktop cfg), and missing fields fall back
    /// to the defaults (old files stay compatible).
    #[test]
    #[cfg(desktop)]
    fn settings_pane_geometry_roundtrip() {
        let mut s = Settings::default();
        s.sidebar_width = 317.0;
        s.list_width = 505.0;
        s.sidebar_collapsed = true;
        let json = serde_json::to_string(&s).expect("serialize settings");
        let back: Settings = serde_json::from_str(&json).expect("deserialize settings");
        assert!((back.sidebar_width - 317.0).abs() < f32::EPSILON);
        assert!((back.list_width - 505.0).abs() < f32::EPSILON);
        assert!(back.sidebar_collapsed);
        // Old file (fields absent): serde(default) fills the spec defaults.
        let old: Settings = serde_json::from_str("{}").expect("empty legacy object");
        assert!((old.sidebar_width - SIDEBAR_DEFAULT_W).abs() < f32::EPSILON);
        assert!((old.list_width - LIST_DEFAULT_W).abs() < f32::EPSILON);
        assert!(!old.sidebar_collapsed);
        // Density (spec §4): the new flag serializes and defaults to the
        // preview density on old files.
        let mut s = Settings::default();
        s.list_compact = true;
        let json = serde_json::to_string(&s).expect("serialize list_compact");
        let back: Settings = serde_json::from_str(&json).expect("deserialize list_compact");
        assert!(back.list_compact);
        let old: Settings = serde_json::from_str("{}").expect("legacy object, density");
        assert!(!old.list_compact, "missing field falls back to preview density");
    }

    /// Toggle round-trip via the top-bar / rail affordances flips the
    /// collapsed flag.
    #[test]
    fn sidebar_toggle_flips_collapsed() {
        let mut s = State::demo_state();
        s.settings.sidebar_collapsed = false;
        s.toggle_sidebar_collapsed();
        assert!(s.settings.sidebar_collapsed);
        s.toggle_sidebar_collapsed();
        assert!(!s.settings.sidebar_collapsed);
    }
}