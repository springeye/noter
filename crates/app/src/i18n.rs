//! UI copy dictionary (i18n): every user-visible string in the app shell,
//! the settings page, the todo view, the trash UI, the sync banners/panel,
//! the AI panel and the plugin panels, in English and Chinese.
//!
//! `Settings.lang` (0 = zh, 1 = en) selects the table through [`tr`]; the
//! view layer looks strings up per build, so switching the language in the
//! settings page takes effect on the next redraw (the settings write path
//! already triggers one). Sample note content is user data, not UI copy,
//! and is intentionally not translated.
//!
//! Not translated (by design, see the task report): transport/protocol
//! error text produced by the sync client and the plugin host (diagnostic
//! log lines), plugin manifest data (command/panel titles), and strings
//! sent to the AI model (system prompt / action prompts).

/// One language table. All fields are the copy for that language. Desktop
/// sections (sync / AI / plugins) are only rendered on desktop, so on wasm
/// the unread ones are allowed dead.
#[cfg_attr(not(desktop), allow(dead_code))]
pub struct Tr {
    // -- top bar ------------------------------------------------------------
    pub edit: &'static str,
    pub split: &'static str,
    pub preview_mode: &'static str,
    pub tasks: &'static str,
    pub settings_btn: &'static str,
    // sync chip
    pub local_library: &'static str,
    pub syncing: &'static str,
    /// Desktop chip while the SSE watcher is connected (live sync).
    pub sse_live: &'static str,
    pub sync_failed_retry: &'static str,
    pub sync_chip: &'static str,
    /// wasm static status marker only.
    #[cfg_attr(desktop, allow(dead_code))]
    pub synced: &'static str,
    // -- sync connection panel ----------------------------------------------
    pub server_hint: &'static str,
    pub email: &'static str,
    pub password: &'static str,
    pub sign_in: &'static str,
    pub sign_out: &'static str,
    pub conflict_files_title: &'static str,
    // -- remote-change / lock banners ----------------------------------------
    pub reload: &'static str,
    pub dismiss: &'static str,
    pub another_session: &'static str,
    // -- generic pane chrome -------------------------------------------------
    pub settings_title: &'static str,
    pub close: &'static str,
    pub preview_title: &'static str,
    pub live_rendering: &'static str,
    pub empty_document: &'static str,
    // -- settings: appearance -------------------------------------------------
    pub appearance: &'static str,
    pub theme: &'static str,
    pub follow_system: &'static str,
    pub light: &'static str,
    pub dark: &'static str,
    pub body_font: &'static str,
    pub lang_label: &'static str,
    pub small: &'static str,
    pub medium: &'static str,
    pub large: &'static str,
    pub theme_pack: &'static str,
    pub builtin: &'static str,
    pub accent_color: &'static str,
    pub note_lang_font: &'static str,
    pub note_theme_packs: &'static str,
    // -- settings: editor ------------------------------------------------------
    pub editor_sec: &'static str,
    pub font_size: &'static str,
    pub autosave_interval: &'static str,
    pub tab_width: &'static str,
    pub markdown_deco: &'static str,
    pub on: &'static str,
    pub off: &'static str,
    pub note_editor: &'static str,
    /// Accessible name for the editor's main text input (a11y label).
    pub editor_input_label: &'static str,
    /// Accessible name for the Ctrl+K path-search input (a11y label).
    pub search_input_label: &'static str,
    /// Accessible name for the sidebar notebook filter input (a11y label).
    pub tree_filter_input_label: &'static str,
    /// Accessible name for the list filter input (a11y label).
    pub list_filter_input_label: &'static str,
    /// Accessible name for the rename dialog input (a11y label).
    pub rename_input_label: &'static str,
    /// Accessible name for the new-notebook dialog input (a11y label).
    pub mkdir_input_label: &'static str,
    // -- settings: sync ---------------------------------------------------------
    pub sync_sec: &'static str,
    pub server_address: &'static str,
    /// Sync-section status row label.
    pub sync_status: &'static str,
    /// Sync-section "sync immediately" button.
    pub sync_now: &'static str,
    pub auto_sync: &'static str,
    pub sync_interval: &'static str,
    pub data_directory: &'static str,
    /// wasm "Data directory" value only.
    #[cfg_attr(desktop, allow(dead_code))]
    pub desktop_only: &'static str,
    /// wasm `server_display` only.
    #[cfg_attr(desktop, allow(dead_code))]
    pub wasm_server_na: &'static str,
    // -- settings: account --------------------------------------------------------
    pub account: &'static str,
    pub not_signed_in: &'static str,
    pub local_library_mode: &'static str,
    pub current_account: &'static str,
    /// wasm Account section value only.
    #[cfg_attr(desktop, allow(dead_code))]
    pub wasm_no_sync_account: &'static str,
    // -- settings: AI ---------------------------------------------------------------
    pub base_url: &'static str,
    pub model: &'static str,
    pub api_key: &'static str,
    pub key_status: &'static str,
    pub not_set: &'static str,
    pub set: &'static str,
    pub save_ai: &'static str,
    pub note_ai: &'static str,
    // -- settings: plugins ------------------------------------------------------------
    pub plugins_sec: &'static str,
    pub no_plugins: &'static str,
    pub no_plugin_commands: &'static str,
    pub note_plugins: &'static str,
    /// wasm Plugins section note only.
    #[cfg_attr(desktop, allow(dead_code))]
    pub plugins_wasm_note: &'static str,
    pub perm_none: &'static str,
    // -- settings: shortcuts -------------------------------------------------------------
    pub shortcuts_sec: &'static str,
    pub shortcuts_rebind_label: &'static str,
    pub shortcuts_rebind_value: &'static str,
    pub shortcuts_note_label: &'static str,
    pub shortcuts_note_value: &'static str,
    pub bound: &'static str,
    pub unbound: &'static str,
    pub key_save: &'static str,
    pub key_cycle: &'static str,
    pub key_tasks: &'static str,
    pub key_settings_page: &'static str,
    pub key_toggle_task: &'static str,
    pub key_search: &'static str,
    pub key_new_dir: &'static str,
    pub key_focus_search: &'static str,
    pub key_bold: &'static str,
    pub key_italic: &'static str,
    pub key_sidebar: &'static str,
    // -- Ctrl+K path-search panel ------------------------------------------------
    pub search_title: &'static str,
    pub search_empty: &'static str,
    // -- settings: about -----------------------------------------------------------------
    pub about: &'static str,
    pub version: &'static str,
    pub description: &'static str,
    pub about_desc: &'static str,
    pub source: &'static str,
    // -- todo view --------------------------------------------------------------------------
    pub filter_all: &'static str,
    pub filter_open: &'static str,
    pub filter_done: &'static str,
    pub todo_subtitle: &'static str,
    pub empty_all: &'static str,
    pub empty_open: &'static str,
    pub empty_done: &'static str,
    // -- sidebar / trash ----------------------------------------------------------------------
    /// Superseded by the search box + actions redesign (kept for parity).
    #[allow(dead_code)]
    pub contents: &'static str,
    /// Live sidebar filter placeholder (tree column): filters notebooks by
    /// title substring, case-insensitive.
    pub filter_notebooks_placeholder: &'static str,
    /// Live list column filter placeholder: filters notes by title
    /// substring, case-insensitive.
    pub filter_notes_placeholder: &'static str,
    /// Superseded by the list-header search redesign (kept for parity).
    #[allow(dead_code)]
    pub search_hint: &'static str,
    /// Still referenced by the Ctrl+K overlay's future copy; the sidebar
    /// boxes now use the live-filter placeholders. Kept for parity.
    #[allow(dead_code)]
    pub search_placeholder: &'static str,
    pub new_note: &'static str,
    pub confirm_q: &'static str,
    pub empty_trash_btn: &'static str,
    pub restore: &'static str,
    /// Trash context menu: hard-delete one entry (desktop, two-step confirm).
    pub delete_permanently: &'static str,
    // -- AI panel -------------------------------------------------------------------------------
    pub ai_configure: &'static str,
    pub ai_empty_hint: &'static str,
    pub you: &'static str,
    pub assistant: &'static str,
    pub thinking: &'static str,
    pub insert_cursor: &'static str,
    pub replace_note: &'static str,
    pub copy: &'static str,
    pub include_note_label: &'static str,
    pub translate_target: &'static str,
    pub send: &'static str,
    pub ai_hint: &'static str,
    pub ai_slash_hint: &'static str,
    pub back_to_notes: &'static str,
    pub ai_err_no_model: &'static str,
    pub ai_err_no_key: &'static str,
    pub ai_err_empty_note: &'static str,
    pub src_selection: &'static str,
    pub src_note: &'static str,
    pub src_paragraph: &'static str,
    pub translate: &'static str,
    pub rewrite: &'static str,
    pub continue_writing: &'static str,
    pub summarize: &'static str,
    // -- fragments (used only by the formatting helpers below) ----------------
    pub click_sync_suffix: &'static str,
    pub last_sync_failed_prefix: &'static str,
    pub login_failed_prefix: &'static str,
    pub signing_in: &'static str,
    pub enter_email_and_password: &'static str,
    pub banner_conflict_a: &'static str,
    pub banner_conflict_b: &'static str,
    pub banner_conflict_c: &'static str,
    pub banner_reload_a: &'static str,
    pub banner_reload_b: &'static str,
    pub lock_a: &'static str,
    pub lock_b: &'static str,
    pub lock_c: &'static str,
    pub plugin_cmd_done_prefix: &'static str,
    // -- note list column (EdgeEver-style three panes) ------------------------
    pub list_all_notes: &'static str,
    /// Superseded by the dashed empty-state card (title + description);
    /// kept for parity.
    #[allow(dead_code)]
    pub list_empty: &'static str,
    pub sort_title: &'static str,
    pub sort_updated: &'static str,
    /// Dashed empty-state title (EdgeEver spec §4: "No notes yet").
    pub list_empty_title: &'static str,
    /// Dashed empty-state description (EdgeEver: "Create a note first…").
    pub list_empty_desc: &'static str,
    /// Compact/preview density toggle label (list header pill).
    pub density_compact: &'static str,
    /// Preview (default) density toggle label.
    pub density_preview: &'static str,
    /// Card context menu: copy the note's file path (EdgeEver "Copy ID").
    pub ctx_copy_path: &'static str,
    /// Card context menu: open the move-to-notebook picker.
    pub ctx_move: &'static str,
    /// Move picker: move the note to the library root ("All notes").
    pub ctx_move_root: &'static str,
    // -- sidebar / list header redesign ----------------------------------------
    /// Tree column group title above the directory rows.
    pub section_notebooks: &'static str,
    /// "New notebook" item in the new-note dropdown menu (root-level dir).
    pub new_note_root_dir: &'static str,
    /// Suffix for the list count helper (`12 …`).
    pub notes_count_suffix: &'static str,
    /// Suffix for the editor word-count helper (`340 …`).
    pub char_count_suffix: &'static str,
    // -- context menus (right-click) ------------------------------------------
    pub ctx_open: &'static str,
    pub ctx_rename: &'static str,
    pub ctx_delete: &'static str,
    pub ctx_new_note_here: &'static str,
    pub ctx_new_subdir: &'static str,
    /// Copies the notebook's path (the noter analog of EdgeEver's Copy ID).
    pub ctx_copy_id: &'static str,
    /// The tree row's hover-revealed "more actions" (⋯) button tooltip.
    pub tree_row_more: &'static str,
    pub new_dir_title: &'static str,
    pub dir_empty: &'static str,
    // -- rename overlay ---------------------------------------------------------
    pub rename_title: &'static str,
    pub rename_hint: &'static str,
    // -- outline rail -------------------------------------------------------------
    pub outline: &'static str,
    // -- shortcuts ------------------------------------------------------------------
    pub key_new_note: &'static str,
    // -- editor Markdown toolbar (glyph buttons; tooltips only) ---------------
    pub tb_heading1: &'static str,
    pub tb_heading2: &'static str,
    pub tb_bold: &'static str,
    pub tb_italic: &'static str,
    pub tb_strike: &'static str,
    pub tb_code: &'static str,
    pub tb_code_block: &'static str,
    pub tb_quote: &'static str,
    pub tb_bullet: &'static str,
    pub tb_numbered: &'static str,
    pub tb_task: &'static str,
    pub tb_link: &'static str,
    pub tb_hr: &'static str,
    pub tb_table: &'static str,
    /// Placeholder word inserted for empty selections (bold/italic/link...).
    pub tb_text: &'static str,
    // -- settings rebuild (EdgeEver PreferenceCard design language) ------------
    /// Group-card title above the general interface rows.
    pub group_interface: &'static str,
    /// Group-card title above the data / sync / storage rows.
    pub group_data: &'static str,
    /// Group-card title above the editor rows.
    pub group_editor: &'static str,
    /// Group-card title above the account rows.
    pub group_account: &'static str,
    /// Group-card title above the AI rows.
    pub group_ai: &'static str,
    /// Group-card title above the plugin rows.
    pub group_plugins: &'static str,
    /// Secondary description on the data-directory row.
    pub data_dir_desc: &'static str,
    /// Button opening the data directory in the OS file manager.
    pub open_folder: &'static str,
    /// Secondary description on the auto-sync switch row.
    pub auto_sync_desc: &'static str,
    /// Info row label: the last completed sync round's time.
    pub last_sync_time: &'static str,
    /// Value when no sync round completed yet.
    pub never_synced: &'static str,
    /// Secondary description of the conflict-policy row (keep-both policy).
    pub conflict_policy_desc: &'static str,
    /// Conflict-policy row title.
    pub conflict_policy: &'static str,
    /// Avatar placeholder label (initials fallback) on the account card.
    pub avatar_placeholder: &'static str,
    /// Value when the account email is hidden / unavailable.
    pub email_hidden: &'static str,
}

#[cfg_attr(not(desktop), allow(dead_code))]
impl Tr {
    /// Sync chip after a successful round: `↑N ↓N 🗑N ⚠N · HH:MM:SS`.
    pub fn sync_report(
        &self,
        pushed: usize,
        pulled: usize,
        removed: usize,
        conflicts: usize,
        clock: &str,
    ) -> String {
        format!("↑{pushed} ↓{pulled} 🗑{removed} ⚠{conflicts} · {clock}")
    }

    /// List column header count, e.g. `12 notes` / `12 条笔记`.
    pub fn notes_count(&self, n: usize) -> String {
        format!("{n} {}", self.notes_count_suffix)
    }

    /// Editor meta word count, e.g. `340 chars` / `340 字`.
    pub fn char_count(&self, n: usize) -> String {
        format!("{n} {}", self.char_count_suffix)
    }

    /// Sync chip while logged in without a fresh report.
    pub fn click_to_sync(&self, email: &str) -> String {
        format!("{email} · {}", self.click_sync_suffix)
    }

    /// Red line under the connection panel after a failed round.
    pub fn last_sync_failed(&self, err: &str) -> String {
        format!("{}{err}", self.last_sync_failed_prefix)
    }

    /// Banner: the remote copy was kept as a numbered conflict file.
    pub fn banner_conflict(&self, path: &str, copy: &str) -> String {
        format!(
            "{}{path}{}{copy}{}",
            self.banner_conflict_a, self.banner_conflict_b, self.banner_conflict_c
        )
    }

    /// Banner: clean reload offered for a remotely updated note.
    pub fn banner_reload(&self, path: &str) -> String {
        format!("{}{path}{}", self.banner_reload_a, self.banner_reload_b)
    }

    /// Banner: the open note's edit-session lock is held elsewhere.
    pub fn lock_banner(&self, path: &str, holder: &str) -> String {
        format!("{}{path}{}{holder}{}", self.lock_a, self.lock_b, self.lock_c)
    }

    /// AI quick-action echo above the conversation, e.g. `改写 (选区, 120 chars)`.
    pub fn action_echo(&self, label: &str, kind: &str, chars: usize) -> String {
        format!("{label} ({kind}, {chars} chars)")
    }

    /// Toast after running a plugin command.
    pub fn plugin_cmd_done(&self, title: &str) -> String {
        format!("{}{title}", self.plugin_cmd_done_prefix)
    }
}

/// English table (the original copy).
pub const EN: Tr = Tr {
    edit: "Edit",
    split: "Split",
    preview_mode: "Preview",
    tasks: "Tasks",
    settings_btn: "⚙ Settings",
    local_library: "Local library",
    syncing: "Syncing…",
    sse_live: "SSE live",
    sync_failed_retry: "Sync failed (click to retry)",
    sync_chip: "Sync",
    synced: "Synced",
    server_hint: "Enter the address of your self-hosted sync server",
    email: "Email",
    password: "Password",
    sign_in: "Sign in",
    sign_out: "Sign out",
    conflict_files_title: "Conflict files (a copy kept on both the local side and the server):",
    reload: "Reload",
    dismiss: "Dismiss",
    another_session: "another session",
    settings_title: "Settings",
    close: "Close",
    preview_title: "Preview",
    live_rendering: "Live rendering",
    empty_document: "(empty document)",
    appearance: "Appearance",
    theme: "Theme",
    follow_system: "Follow system",
    light: "Light",
    dark: "Dark",
    body_font: "Body font size",
    lang_label: "Language",
    small: "Small",
    medium: "Medium",
    large: "Large",
    theme_pack: "Theme pack",
    builtin: "Built-in",
    accent_color: "Accent color",
    note_lang_font: "Body font size and language are persisted only this milestone; applying them to UI copy and rendering is deferred.",
    note_theme_packs: "Theme packs are scanned once at startup from <data directory>/themes/*.json (desktop only). Unknown token names are ignored with a warning; a file with an invalid hex/oklch color is skipped. Contrast is validated per WCAG 2.x (body/text/text_secondary >= 4.5:1, accent >= 3:1 against the background): a pack failing it is tinted red, warned below the list and never applied.",
    editor_sec: "Editor",
    font_size: "Font size",
    autosave_interval: "Autosave interval",
    tab_width: "Tab width",
    markdown_deco: "Markdown decorations",
    on: "On",
    off: "Off",
    note_editor: "The autosave interval is the disk write-back debounce and takes effect immediately. Tab width sets the tab stop width of code blocks (preview code blocks and editor code fences).",
    sync_sec: "Sync",
    server_address: "Server address",
    sync_status: "Status",
    sync_now: "Sync now",
    auto_sync: "Auto sync",
    sync_interval: "Sync interval",
    data_directory: "Data directory",
    desktop_only: "Desktop only",
    wasm_server_na: "Not available (wasm demo)",
    account: "Account",
    not_signed_in: "Not signed in",
    local_library_mode: "Local library mode (sync not wired)",
    current_account: "Current account",
    wasm_no_sync_account: "Not signed in (wasm demo has no sync)",
    base_url: "Base URL",
    model: "Model",
    api_key: "API Key",
    key_status: "Key status",
    not_set: "Not set",
    set: "Set",
    save_ai: "Save AI settings",
    note_ai: "Leave the key empty to keep it; no plaintext echo. This milestone is form + persistence only, no calls are made. The key is stored in the OS keyring on desktop (in memory on wasm).",
    plugins_sec: "Plugins",
    no_plugins: "No plugins found (each plugin lives in <data directory>/plugins/<id>/plugin.json).",
    no_plugin_commands: "No plugin commands registered (disabled plugins are skipped).",
    note_plugins: "Enable/disable is in-memory this milestone: disabled plugins' commands, panels and event hooks are skipped by the plugin host.",
    plugins_wasm_note: "Plugins run on desktop through the built-in wasm host; the web build does not include the plugin runtime.",
    perm_none: "none",
    shortcuts_sec: "Shortcuts",
    shortcuts_rebind_label: "Note",
    shortcuts_rebind_value: "Shortcuts are fixed in this version. Rebinding is planned.",
    shortcuts_note_label: "Scope",
    shortcuts_note_value: "Window-level shortcuts; work while the editor is focused (Ctrl = the primary modifier, ⌘ on macOS)",
    bound: "Bound",
    unbound: "Planned",
    key_save: "Save the current note immediately",
    key_cycle: "Cycle Edit / Split / Preview",
    key_tasks: "Toggle the Tasks view",
    key_settings_page: "Open the Settings page",
    key_toggle_task: "Toggle the checkbox on the caret's task line",
    key_search: "Open the path search panel (Ctrl+K)",
    key_new_dir: "New directory in the current scope (Ctrl+Shift+N)",
    key_focus_search: "Focus the notebook search box (Ctrl+F)",
    key_bold: "Toggle bold (**wrapper**) on the selection",
    key_italic: "Toggle italic (*wrapper*) on the selection",
    key_sidebar: "Collapse / expand the sidebar (Ctrl+\\)",
    search_title: "Search notes",
    search_empty: "No matching notes",
    about: "About",
    version: "Version",
    description: "Description",
    about_desc: "noter — a local-first notes + todo app (built on rune)",
    source: "Source",
    filter_all: "All",
    filter_open: "Open",
    filter_done: "Done",
    todo_subtitle: "Aggregate task items from all notes, grouped by source file",
    empty_all: "No tasks in any notes yet; write a - [ ] todo line in a note.",
    empty_open: "No open tasks; all done 🎉",
    empty_done: "No completed tasks yet.",
    contents: "Contents",
    search_placeholder: "Search title or path…",
    filter_notebooks_placeholder: "Filter notebooks…",
    filter_notes_placeholder: "Filter notes…",
    search_hint: "Matches titles and paths (or press Ctrl+K)",
    new_note: "New note",
    confirm_q: "Confirm?",
    empty_trash_btn: "Empty",
    restore: "Restore",
    delete_permanently: "Delete permanently",
    ai_configure: "Configure AI in Settings",
    ai_empty_hint: "Chat with noter, or use the quick actions below; they run on the current note or selection.",
    you: "You",
    assistant: "Assistant",
    thinking: "Thinking…",
    insert_cursor: "Insert at cursor",
    replace_note: "Replace note",
    copy: "Copy",
    include_note_label: "Attach current note",
    translate_target: "Translate into",
    send: "Send",
    ai_hint: "Ask noter…",
    ai_slash_hint: "Slash commands: /summarize /translate /continue /rewrite",
    back_to_notes: "Notes",
    ai_err_no_model: "Set a model in Settings first.",
    ai_err_no_key: "Configure AI in Settings (provider and API key).",
    ai_err_empty_note: "Nothing to work on: the note is empty.",
    src_selection: "selection",
    src_note: "note",
    src_paragraph: "paragraph at cursor",
    translate: "Translate",
    rewrite: "Rewrite",
    continue_writing: "Continue",
    summarize: "Summarize",
    // fragments
    click_sync_suffix: "Click to sync",
    last_sync_failed_prefix: "Last sync failed: ",
    login_failed_prefix: "Login failed: ",
    signing_in: "Signing in…",
    enter_email_and_password: "Please enter the email and password",
    banner_conflict_a: "",
    banner_conflict_b: " was updated remotely; your version was kept and the remote copy saved as ",
    banner_conflict_c: ".",
    banner_reload_a: "",
    banner_reload_b: " was updated remotely. Reload? (your unsaved edits are kept)",
    lock_a: "",
    lock_b: " is locked by ",
    lock_c: "; you can edit locally, but the server will reject your pushes until the lock is released.",
    plugin_cmd_done_prefix: "plugin command executed: ",
    list_all_notes: "All Notes",
    list_empty: "No notes here yet",
    sort_title: "Title",
    sort_updated: "Updated",
    list_empty_title: "No notes yet",
    list_empty_desc: "From your notes to your ideas — create a note first.",
    density_compact: "Compact",
    density_preview: "Preview",
    ctx_copy_path: "Copy path",
    ctx_move: "Move to notebook…",
    ctx_move_root: "Move to root",
    section_notebooks: "Notebooks",
    new_note_root_dir: "New notebook",
    notes_count_suffix: "notes",
    char_count_suffix: "chars",
    ctx_open: "Open",
    ctx_rename: "Rename",
    ctx_delete: "Move to Trash",
    ctx_new_note_here: "New note here",
    ctx_new_subdir: "New sub-notebook",
    ctx_copy_id: "Copy path",
    tree_row_more: "More actions",
    new_dir_title: "New notebook",
    dir_empty: "empty",
    rename_title: "Rename",
    rename_hint: "Enter to confirm, Esc to cancel",
    editor_input_label: "Note editor",
    search_input_label: "Search notes",
    tree_filter_input_label: "Filter notebooks",
    list_filter_input_label: "Filter notes",
    rename_input_label: "New name",
    mkdir_input_label: "Notebook name",
    outline: "Outline",
    key_new_note: "New note",
    tb_heading1: "Toggle heading 1 (# )",
    tb_heading2: "Toggle heading 2 (## )",
    tb_bold: "Toggle bold (**)",
    tb_italic: "Toggle italic (*)",
    tb_strike: "Toggle strikethrough (~~)",
    tb_code: "Toggle inline code (`)",
    tb_code_block: "Fenced code block",
    tb_quote: "Toggle blockquote (> )",
    tb_bullet: "Toggle bullet list (- )",
    tb_numbered: "Toggle numbered list (1. )",
    tb_task: "Toggle task item (- [ ] )",
    tb_link: "Insert link ([text](url))",
    tb_hr: "Insert horizontal rule (---)",
    tb_table: "Insert table",
    tb_text: "text",
    group_interface: "Interface",
    group_data: "Data & sync",
    group_editor: "Editor",
    group_account: "Account",
    group_ai: "AI",
    group_plugins: "Plugins",
    data_dir_desc: "Notes are stored as Markdown files in this folder",
    open_folder: "Open",
    auto_sync_desc: "Sync automatically when remote changes arrive",
    last_sync_time: "Last sync",
    never_synced: "Never",
    conflict_policy: "Conflict handling",
    conflict_policy_desc: "When the same note changed on both sides, both versions are kept: the conflicting copy is saved next to the original as a separate .conflict.md file, so no edits are ever lost",
    avatar_placeholder: "N",
    email_hidden: "Not available",
};

/// Chinese table (运行时 UI 语言数据).
pub const ZH: Tr = Tr {
    edit: "编辑",
    split: "分栏",
    preview_mode: "预览",
    tasks: "任务",
    settings_btn: "⚙ 设置",
    local_library: "本地笔记库",
    syncing: "同步中…",
    sse_live: "实时同步（SSE）",
    sync_failed_retry: "同步失败（点击重试）",
    sync_chip: "同步",
    synced: "已同步",
    server_hint: "填写你的自托管同步服务器地址",
    email: "邮箱",
    password: "密码",
    sign_in: "登录",
    sign_out: "退出登录",
    conflict_files_title: "冲突文件（本地与服务器各保留了一份副本）：",
    reload: "重新加载",
    dismiss: "忽略",
    another_session: "另一个会话",
    settings_title: "设置",
    close: "关闭",
    preview_title: "预览",
    live_rendering: "实时渲染",
    empty_document: "（空文档）",
    appearance: "外观",
    theme: "主题",
    follow_system: "跟随系统",
    light: "浅色",
    dark: "深色",
    body_font: "正文字号",
    lang_label: "语言",
    small: "小",
    medium: "中",
    large: "大",
    theme_pack: "主题包",
    builtin: "内置",
    accent_color: "主色调",
    note_lang_font: "正文字号与语言当前仅持久化保存，应用到界面文案与渲染推迟到后续版本。",
    note_theme_packs: "主题包在启动时从 <数据目录>/themes/*.json 扫描一次（仅桌面端）。未知 token 名称会忽略并告警；hex/oklch 颜色非法的文件会被跳过。对比度按 WCAG 2.x 校验（body/text/text_secondary 对背景 ≥ 4.5:1，accent ≥ 3:1）：不达标的主题包显示为红色、在列表下方告警且永不应用。",
    editor_sec: "编辑器",
    font_size: "字号",
    autosave_interval: "自动保存间隔",
    tab_width: "Tab 宽度",
    markdown_deco: "Markdown 装饰",
    on: "开",
    off: "关",
    note_editor: "自动保存间隔即磁盘写回的去抖时间，立即生效。Tab 宽度设定代码块的制表位宽度（预览代码块与编辑器代码围栏）。",
    sync_sec: "同步",
    server_address: "服务器地址",
    sync_status: "状态",
    sync_now: "立即同步",
    auto_sync: "自动同步",
    sync_interval: "同步间隔",
    data_directory: "数据目录",
    desktop_only: "仅桌面端",
    wasm_server_na: "不可用（wasm 演示）",
    account: "账号",
    not_signed_in: "未登录",
    local_library_mode: "本地笔记库模式（同步未接入）",
    current_account: "当前账号",
    wasm_no_sync_account: "未登录（wasm 演示无同步）",
    base_url: "Base URL",
    model: "模型",
    api_key: "API 密钥",
    key_status: "密钥状态",
    not_set: "未设置",
    set: "已设置",
    save_ai: "保存 AI 设置",
    note_ai: "密钥留空则保持不变；不明文回显。本版本仅表单 + 持久化，不发起调用。密钥在桌面端存于操作系统凭据管理器（wasm 端仅存内存）。",
    plugins_sec: "插件",
    no_plugins: "未发现插件（每个插件位于 <数据目录>/plugins/<id>/plugin.json）。",
    no_plugin_commands: "没有已注册的插件命令（被禁用的插件会被跳过）。",
    note_plugins: "本版本启用/禁用仅存内存：被禁用插件的命令、面板与事件钩子会被插件宿主跳过。",
    plugins_wasm_note: "插件在桌面端经内置 wasm 宿主运行；Web 版不包含插件运行时。",
    perm_none: "无",
    shortcuts_sec: "快捷键",
    shortcuts_rebind_label: "说明",
    shortcuts_rebind_value: "快捷键当前为固定配置，自定义绑定在规划中。",
    shortcuts_note_label: "作用范围",
    shortcuts_note_value: "窗口级快捷键；编辑器获得焦点时同样生效（Ctrl = 主修饰键，macOS 为 ⌘）",
    bound: "已绑定",
    unbound: "计划中",
    key_save: "立即保存当前笔记",
    key_cycle: "循环切换 编辑 / 分栏 / 预览",
    key_tasks: "打开/关闭任务视图",
    key_settings_page: "打开设置页",
    key_toggle_task: "切换光标所在任务行的勾选状态",
    key_search: "打开路径搜索面板（Ctrl+K）",
    key_new_dir: "在当前目录下新建目录（Ctrl+Shift+N）",
    key_focus_search: "聚焦笔记本搜索框（Ctrl+F）",
    key_bold: "对选区切换加粗（** 包裹）",
    key_italic: "对选区切换斜体（* 包裹）",
    key_sidebar: "收起 / 展开侧栏（Ctrl+\\）",
    search_title: "搜索笔记",
    search_empty: "没有匹配的笔记",
    about: "关于",
    version: "版本",
    description: "描述",
    about_desc: "noter — 本地优先的笔记 + 待办应用（基于 rune 构建）",
    source: "源码",
    filter_all: "全部",
    filter_open: "未完成",
    filter_done: "已完成",
    todo_subtitle: "汇总所有笔记中的任务，按来源文件分组",
    empty_all: "还没有任何笔记包含任务；在笔记里写一行 - [ ] 待办即可。",
    empty_open: "没有未完成的任务；全部完成 🎉",
    empty_done: "还没有已完成的任务。",
    contents: "目录",
    search_placeholder: "搜索标题或路径…",
    filter_notebooks_placeholder: "筛选笔记本…",
    filter_notes_placeholder: "筛选笔记…",
    search_hint: "匹配标题与路径（或按 Ctrl+K）",
    new_note: "新建笔记",
    confirm_q: "确认？",
    empty_trash_btn: "清空",
    restore: "恢复",
    delete_permanently: "永久删除",
    ai_configure: "请先在设置中配置 AI",
    ai_empty_hint: "与 noter 对话，或使用下方快捷操作；它们作用于当前笔记或选区。",
    you: "你",
    assistant: "助手",
    thinking: "思考中…",
    insert_cursor: "插入到光标处",
    replace_note: "替换笔记",
    copy: "复制",
    include_note_label: "附带当前笔记",
    translate_target: "翻译目标",
    send: "发送",
    ai_hint: "向 noter 提问…",
    ai_slash_hint: "斜杠命令：/summarize /translate /continue /rewrite",
    back_to_notes: "笔记",
    ai_err_no_model: "请先在设置中填写模型。",
    ai_err_no_key: "请在设置中配置 AI（提供商与 API 密钥）。",
    ai_err_empty_note: "没有可处理的内容：笔记为空。",
    src_selection: "选区",
    src_note: "整篇笔记",
    src_paragraph: "光标所在段落",
    translate: "翻译",
    rewrite: "改写",
    continue_writing: "续写",
    summarize: "总结",
    // fragments
    click_sync_suffix: "点击同步",
    last_sync_failed_prefix: "上次同步失败：",
    login_failed_prefix: "登录失败：",
    signing_in: "登录中…",
    enter_email_and_password: "请输入邮箱和密码",
    banner_conflict_a: "",
    banner_conflict_b: " 已被远端更新；已保留你的版本，远端副本另存为 ",
    banner_conflict_c: "。",
    banner_reload_a: "",
    banner_reload_b: " 已被远端更新。重新加载？（未保存的本地编辑会保留）",
    lock_a: "",
    lock_b: " 正被 ",
    lock_c: " 锁定；你可以继续本地编辑，但在锁释放前服务器会拒绝你的推送。",
    plugin_cmd_done_prefix: "插件命令已执行：",
    list_all_notes: "全部笔记",
    list_empty: "这里还没有笔记",
    sort_title: "标题",
    sort_updated: "更新时间",
    list_empty_title: "还没有笔记",
    list_empty_desc: "从笔记到灵感——先新建一篇笔记。",
    density_compact: "紧凑",
    density_preview: "预览",
    ctx_copy_path: "复制路径",
    ctx_move: "移动到笔记本…",
    ctx_move_root: "移动到根目录",
    section_notebooks: "笔记本",
    new_note_root_dir: "新建笔记本",
    notes_count_suffix: "条笔记",
    char_count_suffix: "字",
    ctx_open: "打开",
    ctx_rename: "重命名",
    ctx_delete: "移入回收站",
    ctx_new_note_here: "在此新建笔记",
    ctx_new_subdir: "新建子笔记本",
    ctx_copy_id: "复制路径",
    tree_row_more: "更多操作",
    new_dir_title: "新建笔记本",
    dir_empty: "空",
    rename_title: "重命名",
    rename_hint: "回车确认，Esc 取消",
    editor_input_label: "笔记编辑器",
    search_input_label: "搜索笔记",
    tree_filter_input_label: "筛选笔记本",
    list_filter_input_label: "筛选笔记",
    rename_input_label: "新名称",
    mkdir_input_label: "笔记本名称",
    outline: "大纲",
    key_new_note: "新建笔记",
    tb_heading1: "切换一级标题（# ）",
    tb_heading2: "切换二级标题（## ）",
    tb_bold: "切换加粗（**）",
    tb_italic: "切换斜体（*）",
    tb_strike: "切换删除线（~~）",
    tb_code: "切换行内代码（`）",
    tb_code_block: "围栏代码块",
    tb_quote: "切换引用（> ）",
    tb_bullet: "切换无序列表（- ）",
    tb_numbered: "切换有序列表（1. ）",
    tb_task: "切换任务项（- [ ] ）",
    tb_link: "插入链接（[文字](url)）",
    tb_hr: "插入分隔线（---）",
    tb_table: "插入表格",
    tb_text: "文字",
    group_interface: "界面",
    group_data: "数据与同步",
    group_editor: "编辑器",
    group_account: "账号",
    group_ai: "AI",
    group_plugins: "插件",
    data_dir_desc: "笔记以 Markdown 文件形式保存在此目录",
    open_folder: "打开",
    auto_sync_desc: "远端有变更时自动同步",
    last_sync_time: "上次同步",
    never_synced: "从未",
    conflict_policy: "冲突处理",
    conflict_policy_desc: "同一笔记在两端都被修改时，两个版本都会保留：冲突副本以独立的 .conflict.md 文件保存在原笔记旁，不会丢失任何改动",
    avatar_placeholder: "N",
    email_hidden: "暂不可用",
};

/// Map `Settings.lang` (0 = zh, 1 = en) to its copy table. Any other value
/// falls back to Chinese (the app's default language).
pub fn tr(lang: u8) -> &'static Tr {
    if lang == 1 { &EN } else { &ZH }
}
