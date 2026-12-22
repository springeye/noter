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
//! wasm32), thin `main.rs` bin for desktop. Colors are inlined from
//! `design mockups/workspace.html` tokens for this phase.

#![forbid(unsafe_code)]

use noter_markdown::{Block, Document, Inline, ListItem, extract_tasks, toggle_task_at_line};

use rune::tok::{self, radius, type_};
use rune::{
    AppSpec, Color, Cx, El, ScrollSpec, TextEdit, col, el, oklch, row, text, text_input,
};

#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
#[cfg(not(target_arch = "wasm32"))]
use futures_util::StreamExt as _;
#[cfg(not(target_arch = "wasm32"))]
use noter_storage::StorageBackend;
#[cfg(not(target_arch = "wasm32"))]
use noter_sync_client::SyncClient;
#[cfg(not(target_arch = "wasm32"))]
use noter_sync_executor::{SyncExecutor, SyncReport};

/// Accent from the design mockup (`--color-accent`), light / dark.
fn accent(dark: bool) -> Color {
    if dark { oklch(0.802, 0.161, 86.0) } else { oklch(0.666, 0.157, 58.0) }
}
/// Success green for the static "已同步" sync status.
fn sync_ok() -> Color {
    oklch(0.72, 0.17, 150.0)
}

/// Which panes are visible: editor only / editor + preview / preview only.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Edit,
    Split,
    Preview,
}

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Mode::Edit => "编辑",
            Mode::Split => "分屏",
            Mode::Preview => "预览",
        }
    }
}

/// One selectable row in the sidebar tree (built from the loaded library).
struct TreeRow {
    key: String,
    label: String,
    depth: f32,
    dir: bool,
    /// Renders muted + struck-through style (the `.trash` node).
    trash: bool,
}

/// Build the tree rows for a sorted list of note paths: one row per ancestor
/// directory (first time it appears) plus one row per file, then the folded
/// `.trash` pseudo-entry.
fn build_tree(paths: &[String]) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    let mut dirs: Vec<String> = Vec::new();
    for path in paths {
        let segs: Vec<&str> = path.split('/').collect();
        for d in 1..segs.len() {
            let dir = segs[..d].join("/");
            if !dirs.contains(&dir) {
                dirs.push(dir.clone());
                rows.push(TreeRow {
                    key: dir.clone(),
                    label: segs[d - 1].to_string(),
                    depth: (d - 1) as f32,
                    dir: true,
                    trash: false,
                });
            }
        }
        rows.push(TreeRow {
            key: path.clone(),
            label: segs.last().copied().unwrap_or(path).to_string(),
            depth: (segs.len().saturating_sub(1)) as f32,
            dir: false,
            trash: false,
        });
    }
    rows.push(TreeRow {
        key: ".trash".to_string(),
        label: ".trash".to_string(),
        depth: 0.0,
        dir: true,
        trash: true,
    });
    rows
}

/// Filter applied to the aggregated todo view.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TaskFilter {
    All,
    Open,
    Done,
}

impl TaskFilter {
    fn label(self) -> &'static str {
        match self {
            TaskFilter::All => "全部",
            TaskFilter::Open => "未完成",
            TaskFilter::Done => "已完成",
        }
    }
}

/// One note of the library. The editable state lives in the note itself, so
/// typing in the editor updates the aggregated todo view in real time.
struct NoteDoc {
    path: String,
    text: TextEdit,
}

/// Demo library used on wasm and as the desktop fallback (backend unusable or
/// empty-without-seed). Same content as the previous static phase.
const NOTE_PATHS: &[&str] = &[
    "工作笔记/项目计划.md",
    "工作笔记/会议记录.md",
    "工作笔记/随想.md",
    "工作笔记/子目录/调研笔记.md",
];

const TODO_NOTES: &[&str] = &[
    "# 项目计划

noter 三栏主界面的阶段性计划。

## 待办

- [x] 搭建应用壳（Rune） #infra
- [x] 目录树静态节点 #ui
- [ ] 编辑器接入同步引擎 #sync
- [ ] 预览富排版 #ui

> 阶段产物，样式先内联，后续接入 design-system token。
",
    "# 会议记录

周会对齐结论与后续行动。

## 行动项

- [ ] 整理同步冲突策略说明 #sync
- [x] 确定 M1 范围（三栏 + Todo） #plan
- [ ] 邀请评审预览排版效果 #ui

散会。
",
    "# 随想

碎片想法，待整理。

- [ ] 把 #tag 筛选做成点击徽标过滤 #idea #ui
- [ ] 试试键盘快捷键 #idea
",
    "# 调研笔记

子目录下的调研结论。

## 结论

- [x] Rune 布局模型验证通过 #infra #done
- [ ] 对比 comrak 与 pulldown-cmark 性能 #idea
",
];

fn demo_notes() -> Vec<NoteDoc> {
    TODO_NOTES.iter().enumerate()
        .map(|(i, md)| NoteDoc { path: NOTE_PATHS[i].to_string(), text: TextEdit::new(*md) })
        .collect()
}

/// Sample notes seeded into a fresh (empty) note home on desktop.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
const WELCOME_MD: &str = "# 欢迎

这是 noter 的本地笔记库，所有文件就保存在笔记目录里。

- 直接编辑，内容会在停止输入约 0.8 秒后自动保存
- 在左侧目录树点击任意笔记即可打开
";

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
const TASKS_MD: &str = "# 待办示例

任务视图会聚合所有笔记里的 - [ ] 待办。

- [ ] 在左侧打开「欢迎」看看预览 #ui
- [ ] 把这个示例改成你自己的清单 #idea
- [x] 完成第一次启动 #done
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
    /// Desktop: shared debounced-save core (`None` on wasm / demo fallback).
    #[cfg(not(target_arch = "wasm32"))]
    save: Option<Arc<Mutex<SaveCore>>>,
    /// Desktop: sync wiring (client + background threads + shared UI state).
    #[cfg(not(target_arch = "wasm32"))]
    sync: Option<Arc<SyncHandles>>,
    /// Desktop: connection panel visibility.
    #[cfg(not(target_arch = "wasm32"))]
    sync_panel: bool,
    #[cfg(not(target_arch = "wasm32"))]
    sync_server: TextEdit,
    #[cfg(not(target_arch = "wasm32"))]
    sync_email: TextEdit,
    #[cfg(not(target_arch = "wasm32"))]
    sync_pass: TextEdit,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    #[cfg(target_arch = "wasm32")]
    save: (),
}

// ---------------------------------------------------------------------------
// Desktop persistence: load + debounced write-back through DiskBackend.
// ---------------------------------------------------------------------------

#[cfg(not(target_arch = "wasm32"))]
const DEBOUNCE: Duration = Duration::from_millis(800);

/// Default sync server root pre-filled in the connection panel.
#[cfg(not(target_arch = "wasm32"))]
const DEFAULT_SERVER: &str = "http://127.0.0.1:18080";

/// One pending (not yet flushed) note write.
#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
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
}

#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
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
                .is_some_and(|p| p.at.elapsed() >= DEBOUNCE);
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
/// - `syncing`            → "同步中…"
/// - `error.is_some()`    → "同步失败（点击重试）"
/// - report present       → counts + completion time
/// - logged in, no report → "邮箱（点击同步）"
/// - otherwise            → "同步" (opens the connection panel)
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Default)]
struct SyncUi {
    /// Logged-in email; `None` until the first successful login.
    email: Option<String>,
    /// A sync round is currently running (manual or SSE-triggered).
    syncing: bool,
    /// Last sync failure message; sticky until the next successful round.
    error: Option<String>,
    /// Report of the last successful round.
    report: Option<SyncReport>,
    /// Unix timestamp of that round's completion (for the clock display).
    at_unix: Option<u64>,
    /// Local paths of files materialized as conflict copies.
    conflict_paths: Vec<String>,
    /// Validation / transport message from the login attempt.
    login_error: Option<String>,
}

/// Handles shared between the UI closures and the sync/SSE background
/// threads. `rt` is a dedicated tokio runtime for all sync-side IO so it
/// never contends with the writer thread's debounce runtime.
#[cfg(not(target_arch = "wasm32"))]
struct SyncHandles {
    core: Arc<Mutex<SaveCore>>,
    ui: Arc<Mutex<SyncUi>>,
    rt: Arc<tokio::runtime::Runtime>,
    /// Note home root; a fresh [`noter_storage::DiskBackend`] is opened per
    /// sync round (the executor owns its backend for the round).
    root: std::path::PathBuf,
}

/// Clock string (UTC+8) for the sync completion time, avoiding a chrono dep.
#[cfg(not(target_arch = "wasm32"))]
fn fmt_clock(unix: u64) -> String {
    let (h, m, s) = ((unix / 3600 + 8) % 24, (unix / 60) % 60, unix % 60);
    format!("{h:02}:{m:02}:{s:02}")
}

#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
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
            Err(e) => return Err(format!("打开本地笔记目录失败: {e}")),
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
                ui.report = Some(report);
                ui.at_unix = Some(unix_now());
                ui.conflict_paths = conflict_paths;
            }
            Err(e) => {
                ui.error = Some(e);
            }
        }
    }
}

/// Spawn the SSE watcher: connects to `/api/sync/sse` once a token exists,
/// triggers one sync round per `changed` event, and silently reconnects in a
/// simple loop (2 s pause between attempts, including after a dropped
/// connection). One thread for the app's lifetime; it no-ops while logged
/// out.
#[cfg(not(target_arch = "wasm32"))]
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
        let stream = match h.rt.block_on(client.sse()) {
            Ok(s) => s,
            // No token (logged out) / transport error: retry after the pause.
            Err(_) => continue,
        };
        let mut changed = false;
        h.rt.block_on(async {
            // Box::pin: the events stream is not Unpin, StreamExt::next
            // requires an Unpin receiver.
            let mut events = Box::pin(stream.events());
            while let Some(ev) = events.as_mut().next().await {
                if ev.is_ok() {
                    changed = true;
                    break;
                }
            }
        });
        if changed {
            run_sync(&h);
        }
    });
}

/// Which action a press on the sync area asks for.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
enum SyncPress {
    TogglePanel,
    SyncNow,
    Retry,
    Refresh,
}

/// Desktop startup: open the note home, seed two sample notes when it is
/// empty, load every `.md` file. `None` falls back to the demo library.
#[cfg(not(target_arch = "wasm32"))]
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
        let _ = rt.block_on(backend.write("欢迎.md", WELCOME_MD.as_bytes()));
        let _ = rt.block_on(backend.write("待办示例.md", TASKS_MD.as_bytes()));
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

    let selected = notes.first().map(|n| n.path.clone());
    let tree = build_tree(&md_paths);
    let last_rev = notes
        .first()
        .map(|n| n.text.content_revision())
        .unwrap_or(0);
    let save = Arc::new(Mutex::new(SaveCore {
        backend: Arc::new(backend),
        rt: Arc::clone(&rt),
        last_rev,
        pending: None,
        client: SyncClient::new(DEFAULT_SERVER).expect("default server url"),
        base_url: DEFAULT_SERVER.to_string(),
        sync_busy: false,
    }));
    spawn_writer(&save);

    // Sync side: dedicated runtime + shared UI state + SSE watcher thread.
    let sync_rt = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("sync runtime"),
    );
    let handles = Arc::new(SyncHandles {
        core: Arc::clone(&save),
        ui: Arc::new(Mutex::new(SyncUi::default())),
        rt: sync_rt,
        root: noter_home(),
    });
    spawn_sse_watcher(&handles);

    Some(State {
        todo_view: false,
        mode: Mode::Split,
        selected,
        scratch: TextEdit::new(String::new()),
        notes,
        tree,
        filter: TaskFilter::All,
        save: Some(save),
        sync: Some(handles),
        sync_panel: false,
        sync_server: TextEdit::new(DEFAULT_SERVER),
        sync_email: TextEdit::new(String::new()),
        sync_pass: TextEdit::new(String::new()),
    })
}

impl State {
    /// Build the initial state: real library on desktop, demo library on wasm
    /// or when the desktop backend is unusable.
    fn init() -> State {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(state) = init_desktop() {
            return state;
        }
        let notes = demo_notes();
        let paths: Vec<String> = notes.iter().map(|n| n.path.clone()).collect();
        let selected = notes.first().map(|n| n.path.clone());
        State {
            todo_view: false,
            mode: Mode::Split,
            selected,
            scratch: TextEdit::new(String::new()),
            notes,
            tree: build_tree(&paths),
            filter: TaskFilter::All,
            #[cfg(not(target_arch = "wasm32"))]
            save: None,
            // Demo fallback on desktop: sync stack not wired (no disk home).
            #[cfg(not(target_arch = "wasm32"))]
            sync: None,
            #[cfg(not(target_arch = "wasm32"))]
            sync_panel: false,
            #[cfg(not(target_arch = "wasm32"))]
            sync_server: TextEdit::new(String::new()),
            #[cfg(not(target_arch = "wasm32"))]
            sync_email: TextEdit::new(String::new()),
            #[cfg(not(target_arch = "wasm32"))]
            sync_pass: TextEdit::new(String::new()),
            #[cfg(target_arch = "wasm32")]
            save: (),
        }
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
    #[cfg(not(target_arch = "wasm32"))]
    fn snapshot_edits(&self) {
        let Some(save) = &self.save else { return };
        if let Ok(mut core) = save.lock() {
            core.observe(self.selected.as_deref(), self.selected_edit());
        }
    }

    /// Open a note from the tree. Prefers the in-memory cache (no file I/O on
    /// the UI thread); falls back to a backend read for uncached paths.
    fn select_note(&mut self, path: &str) {
        #[cfg(not(target_arch = "wasm32"))]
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
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(note) = self.notes.iter().find(|n| n.path == path) {
                if let Some(save) = &self.save {
                    if let Ok(mut core) = save.lock() {
                        core.resync(&note.text);
                    }
                }
            }
            self.selected = Some(path.to_string());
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
        #[cfg(not(target_arch = "wasm32"))]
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

    // -- desktop sync (all cfg'd out on wasm) ------------------------------

    /// Snapshot of the shared sync UI state, if sync is wired up.
    #[cfg(not(target_arch = "wasm32"))]
    fn sync_ui_snapshot(&self) -> Option<SyncUi> {
        self.sync.as_ref().and_then(|h| h.ui.lock().ok().map(|g| g.clone()))
    }

    /// Dispatch a press from the sync chip.
    #[cfg(not(target_arch = "wasm32"))]
    fn sync_press(&mut self, act: SyncPress) {
        match act {
            SyncPress::TogglePanel => self.sync_panel = !self.sync_panel,
            SyncPress::SyncNow | SyncPress::Retry => self.desktop_sync_now(),
            SyncPress::Refresh => self.refresh_library(),
        }
    }

    /// Kick one sync round on a background thread (no-op while one runs).
    #[cfg(not(target_arch = "wasm32"))]
    fn desktop_sync_now(&mut self) {
        let Some(h) = self.sync.clone() else { return };
        std::thread::spawn(move || run_sync(&h));
    }

    /// Login on a background thread: build a fresh client for the given
    /// server, POST /api/auth/login, and on success store the client (its
    /// clones share the token) in the core, then run a first sync round.
    /// Credentials stay in memory only; nothing is persisted.
    #[cfg(not(target_arch = "wasm32"))]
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
                ui.login_error = Some("请填写邮箱与密码".to_string());
            }
            return;
        }
        if let Ok(mut ui) = h.ui.lock() {
            ui.login_error = Some("登录中…".to_string());
        }
        std::thread::spawn(move || {
            let fail = |msg: String| {
                if let Ok(mut ui) = h.ui.lock() {
                    ui.login_error = Some(msg);
                }
            };
            let client = match SyncClient::new(&server) {
                Ok(c) => c,
                Err(e) => return fail(format!("登录失败：{e}")),
            };
            if let Err(e) = h.rt.block_on(client.login(&email, &pass)) {
                return fail(format!("登录失败：{e}"));
            }
            {
                let mut core = match h.core.lock() {
                    Ok(c) => c,
                    Err(_) => return,
                };
                core.client = client;
                core.base_url = server;
            }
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
    #[cfg(not(target_arch = "wasm32"))]
    fn desktop_logout(&mut self) {
        let Some(h) = self.sync.clone() else { return };
        if let Ok(mut core) = h.core.lock() {
            // SyncClient::new only fails on a bad reqwest builder config,
            // which a previously working base_url rules out in practice; on
            // the (impossible) failure path we keep the old client.
            if let Ok(fresh) = SyncClient::new(&core.base_url) {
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
    #[cfg(not(target_arch = "wasm32"))]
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
        for path in &md {
            if self.notes.iter().any(|n| &n.path == path) {
                continue;
            }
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
        self.tree = build_tree(&md);
    }
}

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
            Inline::Image { alt, .. } => out.push_str(&format!("[图片:{alt}]")),
        }
    }
    out
}

/// Render a parsed `Document` (or any block slice) into preview children,
/// appending to `body` and returning it.
fn render_blocks(
    body: rune::El,
    t: tok::Theme,
    blocks: &[Block],
) -> rune::El {
    let mut body = body;
    for b in blocks {
        body = render_block(body, t, b);
    }
    body
}

fn render_block(body: rune::El, t: tok::Theme, b: &Block) -> rune::El {
    match b {
        Block::Heading { level, inlines } => {
            let line = inline_text(inlines);
            let (size, weight) = match level {
                1 => (18.0, 700.0),
                2 => (15.0, 600.0),
                _ => (14.0, 600.0),
            };
            body.child(text(line).font(tok::TextStyle::new(size, weight)).color(t.text))
        }
        Block::Paragraph { inlines } => body.child(
            text(inline_text(inlines)).font(type_::BODY).color(t.text_secondary),
        ),
        Block::CodeBlock { language, code, .. } => {
            let mut col = col().gap(4.0)
                .pl(12.0).pr(8.0).py(4.0)
                .radius(radius::SM)
                .fill(t.control_track);
            if let Some(lang) = language {
                col = col.child(text(lang.clone()).font(type_::LABEL)
                    .color(t.text_secondary));
            }
            col = col.child(text(code.clone()).font(type_::BODY)
                .color(t.text_secondary));
            body.child(col)
        }
        Block::List { ordered, start, items } => {
            let mut list = col().gap(4.0).pl(12.0);
            for (i, item) in items.iter().enumerate() {
                let (prefix, color, line) = match item.task {
                    Some(done) => {
                        let mark = if done { "☑" } else { "☐" };
                        (format!("{mark} "), if done { t.text_secondary } else { t.text },
                         inline_text(&list_item_text(item)))
                    }
                    None => {
                        let mark = if *ordered {
                            format!("{}. ", *start + i as u64)
                        } else {
                            "• ".to_string()
                        };
                        (mark, t.text_secondary, inline_text(&list_item_text(item)))
                    }
                };
                list = list.child(text(format!("{prefix}{line}"))
                    .font(type_::BODY).color(color));
            }
            body.child(list)
        }
        Block::BlockQuote { blocks } => {
            // Indented + secondary color to distinguish from body text.
            let mut inner = col().gap(6.0);
            inner = render_blocks(inner, t, blocks);
            body.child(el().pl(12.0).pr(4.0).py(4.0)
                .radius(radius::SM).fill(t.control_track)
                .child(inner))
        }
        Block::Table { .. } | Block::ThematicBreak => body,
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
    #[cfg(not(target_arch = "wasm32"))]
    s.snapshot_edits();

    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let accent = accent(dark);
    let [top, right, bottom, left] = cx.safe_area();

    col().w_full().h_full().fill(t.bg)
        .pt(8.0 + top).pr(8.0 + right).pb(8.0 + bottom).pl(8.0 + left)
        .gap(8.0)
        .child(top_bar(s, t, accent))
        .children(if sync_panel_open(s) {
            Some(el().key("sync-panel-host").w_full().child(sync_panel(s, t, accent)))
        } else {
            None
        })
        .children(if s.todo_view {
            // Todo 聚合视图占满主区域（保留侧栏目录树）。
            Some(el().key("todos").grow(1.0).h_full().child(todo_pane(s, t, accent)))
        } else {
            Some(row().key("workspace").w_full().grow(1.0).min_h(0.0).gap(8.0)
                .child(el().key("sidebar").w(260.0).h_full().child(sidebar(s, t)))
                .children(if s.mode != Mode::Preview {
                    Some(el().key("editor").grow(1.0).h_full().child(editor_pane(s, t)))
                } else {
                    None
                })
                .children(if s.mode != Mode::Edit {
                    Some(el().key("preview").grow(1.0).h_full().child(preview_pane(s, t)))
                } else {
                    None
                }))
        })
}

/// Top bar: app title, mode switcher, todo entry, static sync status.
fn top_bar(s: &State, t: tok::Theme, accent: Color) -> El {
    let button = |mode: Mode, active: bool| {
        text(mode.label()).key(mode.label()).font(type_::LABEL)
            .color(if active { accent } else { t.text_secondary })
            .px(10.0).py(4.0).radius(radius::SM)
            .fill(if active { t.card } else { Color::TRANSPARENT })
            .on_press(move |st: &mut State| { st.mode = mode; st.todo_view = false; })
    };
    let open_count = |notes: &[NoteDoc], done: bool| {
        notes.iter().map(|n| extract_tasks(&n.text.text)).flatten()
            .filter(|task| task.checked == done).count()
    };
    let todo_total = open_count(&s.notes, true) + open_count(&s.notes, false);
    let todo_done = open_count(&s.notes, true);
    row().key("topbar").w_full().h(44.0).px(12.0).gap(8.0).center_y()
        .radius(radius::MD).fill(t.card)
        .child(text("noter").key("brand").font(type_::TITLE).color(accent))
        .child(button(Mode::Edit, !s.todo_view && s.mode == Mode::Edit))
        .child(button(Mode::Split, !s.todo_view && s.mode == Mode::Split))
        .child(button(Mode::Preview, !s.todo_view && s.mode == Mode::Preview))
        .child(text("任务").key("todos-entry").font(type_::LABEL)
            .color(if s.todo_view { accent } else { t.text_secondary })
            .px(10.0).py(4.0).radius(radius::SM)
            .fill(if s.todo_view { t.card } else { Color::TRANSPARENT })
            .on_press(|st: &mut State| st.todo_view = true))
        .child(text(format!("{todo_done}/{todo_total}")).key("todos-badge")
            .font(type_::SECTION).color(t.text_secondary))
        .child(el().key("spacer").grow(1.0))
        .child(sync_area(s, t, accent))
}

/// Right end of the top bar: live sync status on desktop, static marker on
/// wasm. Desktop chip actions: open the panel / retry / manual sync / refresh.
#[cfg(not(target_arch = "wasm32"))]
fn sync_area(s: &State, t: tok::Theme, accent: Color) -> El {
    let Some(ui) = s.sync_ui_snapshot() else {
        return text("本地库").key("sync").font(type_::LABEL).color(t.text_secondary);
    };
    let chip = |label: String, color: Color, act: SyncPress| {
        text(label).key("sync").font(type_::LABEL).color(color)
            .px(10.0).py(4.0).radius(radius::SM)
            .on_press(move |st: &mut State| st.sync_press(act))
    };
    if ui.syncing {
        chip("同步中…".to_string(), t.text_secondary, SyncPress::TogglePanel)
    } else if ui.error.is_some() {
        chip("同步失败（点击重试）".to_string(), oklch(0.62, 0.19, 25.0), SyncPress::Retry)
    } else if let (Some(rep), Some(at)) = (&ui.report, ui.at_unix) {
        let removed = rep.deleted_local + rep.deleted_remote;
        chip(
            format!("↑{} ↓{} 🗑{} ⚠{} · {}", rep.pushed, rep.pulled, removed, rep.conflicts, fmt_clock(at)),
            sync_ok(),
            SyncPress::Refresh,
        )
    } else if let Some(email) = &ui.email {
        chip(format!("{email} · 点击同步"), sync_ok(), SyncPress::SyncNow)
    } else {
        chip("同步".to_string(), accent, SyncPress::TogglePanel)
    }
}

/// wasm keeps the old static status marker.
#[cfg(target_arch = "wasm32")]
fn sync_area(_s: &State, _t: tok::Theme, _accent: Color) -> El {
    text("已同步").key("sync").font(type_::LABEL).color(sync_ok())
}

/// Connection panel visibility (desktop only).
#[cfg(not(target_arch = "wasm32"))]
fn sync_panel_open(s: &State) -> bool {
    s.sync_panel
}

#[cfg(target_arch = "wasm32")]
fn sync_panel_open(_s: &State) -> bool {
    false
}

/// Connection panel: server / email / password fields, login (and logout)
/// actions, the login error line and the conflict file list from the last
/// sync. Rendered as a card row under the top bar (rune has no modal layer).
#[cfg(not(target_arch = "wasm32"))]
fn sync_panel(s: &State, t: tok::Theme, accent: Color) -> El {
    let ui = s.sync_ui_snapshot().unwrap_or_default();
    let field = |key: &'static str, label: &'static str, edit: &TextEdit,
                 lens: fn(&mut State) -> &mut TextEdit| {
        row().key(key).w_full().gap(8.0).center_y()
            .child(text(label).key(format!("{key}-label"))
                .font(type_::LABEL).color(t.text_secondary).w(56.0))
            .child(text_input(edit, type_::BODY).key(format!("{key}-input"))
                .w_full().h(30.0).px(8.0).radius(radius::SM)
                .fill(t.control_track).color(t.text)
                .on_edit(lens))
    };
    let mut body = col().key("sync-panel").w_full().padding(8.0).gap(8.0)
        .radius(radius::MD).fill(t.card)
        .child(row().key("sync-panel-head").w_full().center_y().gap(8.0)
            .child(text("连接同步服务器").key("sync-panel-title")
                .font(type_::SECTION).color(t.text_secondary))
            .child(el().key("sync-panel-spacer").grow(1.0))
            .child(text("收起").key("sync-panel-close").font(type_::LABEL)
                .color(t.text_secondary).px(10.0).py(4.0)
                .on_press(|st: &mut State| st.sync_panel = false)));
    body = body
        .child(field("sync-f-server", "服务器", &s.sync_server, |st| &mut st.sync_server))
        .child(field("sync-f-email", "邮箱", &s.sync_email, |st| &mut st.sync_email))
        .child(field("sync-f-pass", "密码", &s.sync_pass, |st| &mut st.sync_pass))
        .child(row().key("sync-panel-actions").w_full().gap(8.0).center_y()
            .child(text(if ui.email.is_some() { "已登录，重新登录可切换账号" } else { "登录" })
                .key("sync-login").font(type_::LABEL).color(accent)
                .px(10.0).py(4.0).radius(radius::SM).fill(t.control_track)
                .on_press(|st: &mut State| st.desktop_login()))
            .children(if ui.email.is_some() {
                Some(text("退出登录").key("sync-logout").font(type_::LABEL)
                    .color(t.text_secondary).px(10.0).py(4.0)
                    .on_press(|st: &mut State| st.desktop_logout()))
            } else {
                None
            }));
    if let Some(err) = &ui.login_error {
        body = body.child(text(err.clone()).key("sync-login-error")
            .font(type_::LABEL).color(oklch(0.62, 0.19, 25.0)));
    }
    if let Some(err) = &ui.error {
        body = body.child(text(format!("最近一次同步失败：{err}")).key("sync-error")
            .font(type_::LABEL).color(oklch(0.62, 0.19, 25.0)));
    }
    if !ui.conflict_paths.is_empty() {
        let mut list = col().key("sync-conflicts").w_full().gap(2.0)
            .child(text("冲突文件（本地与服务器都保留了一版）：").key("sync-conflicts-title")
                .font(type_::LABEL).color(t.text_secondary));
        for (i, p) in ui.conflict_paths.iter().enumerate() {
            list = list.child(text(p.clone()).key(format!("sync-conflict-{i}"))
                .font(type_::BODY).color(oklch(0.62, 0.19, 25.0)));
        }
        body = body.child(list);
    }
    body
}

#[cfg(target_arch = "wasm32")]
fn sync_panel(_s: &State, _t: tok::Theme, _accent: Color) -> El {
    el()
}

/// Aggregated todo view: tasks from every note, grouped by source file.
fn todo_pane(s: &State, t: tok::Theme, accent: Color) -> El {
    // One toggle closes a task; the count from the top bar is mirrored here
    // via a per-filter tally shown in the filter row.
    let count_done = |notes: &[NoteDoc]| {
        notes.iter().map(|n| extract_tasks(&n.text.text)).flatten()
            .filter(|task| task.checked).count()
    };
    let count_all = |notes: &[NoteDoc]| {
        notes.iter().map(|n| extract_tasks(&n.text.text)).flatten().count()
    };
    let (done_total, all_total) = (count_done(&s.notes), count_all(&s.notes));

    let filter_button = |f: TaskFilter, active: bool| {
        text(f.label()).key(f.label()).font(type_::LABEL)
            .color(if active { accent } else { t.text_secondary })
            .px(10.0).py(4.0).radius(radius::SM)
            .fill(if active { t.control_track } else { Color::TRANSPARENT })
            .on_press(move |st: &mut State| st.filter = f)
    };

    let mut body = col().key("todo-body").w_full().gap(8.0);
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
        let mut group = col().key(format!("group-{path}")).w_full().gap(4.0);
        group = group.child(row().key(format!("group-head-{path}")).w_full().gap(8.0).center_y()
            .child(text(note.path.clone()).key(format!("group-title-{path}"))
                .font(type_::SECTION).color(t.text))
            .child(text(format!("{done_in_note}/{}", tasks.len()))
                .key(format!("group-badge-{path}")).font(type_::SECTION)
                .color(t.text_secondary)));
        for task in visible {
            let line = task.line;
            let mark = if task.checked { "☑" } else { "☐" };
            let mark_color = if task.checked { sync_ok() } else { accent };
            let task_path = path.clone();
            let mut task_row = row().key(format!("task-{path}-{line}")).w_full()
                .px(8.0).py(4.0).gap(8.0).center_y().radius(radius::SM)
                .fill(Color::TRANSPARENT)
                .on_press(move |st: &mut State| st.toggle_task(task_path.clone(), line))
                .child(text(mark).key(format!("task-mark-{path}-{line}"))
                    .font(type_::BODY).color(mark_color))
                .child(text(task.text.clone()).key(format!("task-text-{path}-{line}"))
                    .font(type_::BODY)
                    .color(if task.checked { t.text_secondary } else { t.text }));
            if !task.tags.is_empty() {
                task_row = task_row.child(text(task.tags.iter()
                        .map(|tag| format!("#{tag}")).collect::<Vec<_>>().join(" "))
                    .key(format!("task-tags-{path}-{line}"))
                    .font(type_::SECTION).color(t.text_secondary));
            }
            group = group.child(task_row);
        }
        body = body.child(el().key(format!("group-card-{path}")).w_full()
            .padding(8.0).radius(radius::MD).fill(t.card).child(group));
    }

    if shown == 0 {
        body = body.child(text(match s.filter {
            TaskFilter::All => "所有笔记里还没有任务，在笔记里写一行 - [ ] 待办吧。",
            TaskFilter::Open => "没有未完成任务，全部搞定 🎉",
            TaskFilter::Done => "还没有已完成的任务。",
        }).key("todo-empty").font(type_::BODY).color(t.text_secondary));
    }

    col().key("todo-pane").w_full().h_full().padding(8.0).gap(8.0)
        .radius(radius::MD).fill(t.card)
        .child(row().key("todo-head").w_full().gap(8.0).center_y()
            .child(text("任务").key("todo-title").font(type_::SECTION)
                .color(t.text_secondary))
            .child(text(format!("{done_total}/{all_total}")).key("todo-total-badge")
                .font(type_::SECTION).color(t.text_secondary))
            .child(filter_button(TaskFilter::All, s.filter == TaskFilter::All))
            .child(filter_button(TaskFilter::Open, s.filter == TaskFilter::Open))
            .child(filter_button(TaskFilter::Done, s.filter == TaskFilter::Done)))
        .child(el().key("todo-scroll").w_full().grow(1.0).min_h(0.0)
            .radius(radius::SM).fill(t.control_track).padding(8.0)
            .child(body.scroll(ScrollSpec { stick_bottom: false }).shrink().min_h(0.0)))
}

/// Left pane: the note tree built from the loaded library; click opens a note.
fn sidebar(s: &State, t: tok::Theme) -> El {
    let mut list = col().key("tree").w_full().gap(2.0);
    for item in &s.tree {
        let selected = s.selected.as_deref() == Some(item.key.as_str());
        let label_color = if item.trash { t.text_secondary } else { t.text };
        let prefix = if item.dir { "▾ " } else { "  " };
        let row_key = item.key.clone();
        let is_file = !item.dir && !item.trash;
        let mut row = row().key(format!("tree-{}", item.key)).w_full().h(32.0)
            .pl(8.0 + item.depth * 16.0).pr(8.0).gap(4.0).center_y()
            .radius(radius::SM)
            .fill(if selected { t.control_track } else { Color::TRANSPARENT })
            .on_press(move |st: &mut State| {
                if is_file {
                    st.select_note(&row_key);
                }
            })
            .child(text(format!("{prefix}{}", item.label))
                .font(if item.dir { type_::LABEL } else { type_::BODY })
                .color(label_color));
        if item.trash {
            row = row.child(el().key("trash-spacer").grow(1.0))
                .child(text("折叠").key("trash-tag").font(type_::SECTION)
                    .color(t.text_secondary));
        }
        list = list.child(row);
    }
    col().key("sidebar").w_full().h_full().padding(8.0).gap(8.0)
        .radius(radius::MD).fill(t.card)
        .child(text("目录").key("sidebar-title").font(type_::SECTION)
            .color(t.text_secondary))
        .child(list.scroll(ScrollSpec { stick_bottom: false }).shrink().min_h(0.0))
}

/// Middle pane: multi-line Rune text input bound to the selected note.
fn editor_pane(s: &State, t: tok::Theme) -> El {
    let title = s.selected.clone().unwrap_or_else(|| "Untitled.md".to_string());
    let edit = s.selected_edit();
    col().key("editor").w_full().h_full().padding(8.0).gap(8.0)
        .radius(radius::MD).fill(t.card)
        .child(text(title).key("editor-title").font(type_::SECTION)
            .color(t.text_secondary))
        .child(el().key("editor-body").w_full().grow(1.0).min_h(0.0).radius(radius::SM)
            .fill(t.control_track)
            .child(text_input(edit, tok::type_::BODY)
                .key("editor-input")
                .w_full().h_full().padding(8.0)
                .color(t.text)
                .on_edit(|st: &mut State| {
                    // Snapshot now too: this runs before the runtime applies
                    // the edit, so the revision diff picks up the previous
                    // edit's content; the view build catches the trailing one.
                    #[cfg(not(target_arch = "wasm32"))]
                    st.snapshot_edits();
                    st.editor_lens()
                })))
}

/// Right pane: "预览" title + noter-markdown tree rendered as styled blocks.
fn preview_pane(s: &State, t: tok::Theme) -> El {
    let doc: Document = noter_markdown::parse_document_tree(&s.selected_edit().text);
    let empty = doc.blocks.is_empty();
    let mut body = render_blocks(col().key("preview-body").w_full().gap(8.0), t, &doc.blocks);
    if empty {
        body = body.child(text("（空文档）").key("preview-empty").font(type_::BODY)
            .color(t.text_secondary));
    }
    col().key("preview").w_full().h_full().padding(8.0).gap(8.0)
        .radius(radius::MD).fill(t.card)
        .child(text("预览").key("preview-title").font(type_::SECTION)
            .color(t.text_secondary))
        .child(col().key("preview-scroll").w_full().grow(1.0).min_h(0.0).radius(radius::SM)
            .fill(t.control_track).padding(8.0)
            .child(body.scroll(ScrollSpec { stick_bottom: false }).shrink().min_h(0.0)))
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen(start))]
pub fn start() {
    let app = rune::App::new(AppSpec::new("noter", (1280.0, 800.0), State::init, view));
    app.run();
}
