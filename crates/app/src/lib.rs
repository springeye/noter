//! noter app shell: three-pane workspace (sidebar tree / editor / preview) with a
//! top bar switching between Edit / Split / Preview modes. Static demo data only:
//! no persistence, no sync. Preview renders the editor's Markdown through comrak
//! into simple plain-text blocks.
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

/// One selectable row in the static sidebar tree.
struct TreeItem {
    key: &'static str,
    label: &'static str,
    depth: f32,
    dir: bool,
    /// Renders muted + struck-through style (the `.trash` node).
    trash: bool,
}

const TREE: &[TreeItem] = &[
    TreeItem { key: "notes", label: "工作笔记", depth: 0.0, dir: true, trash: false },
    TreeItem { key: "n1", label: "项目计划.md", depth: 1.0, dir: false, trash: false },
    TreeItem { key: "n2", label: "会议记录.md", depth: 1.0, dir: false, trash: false },
    TreeItem { key: "n3", label: "随想.md", depth: 1.0, dir: false, trash: false },
    TreeItem { key: "sub", label: "子目录", depth: 1.0, dir: true, trash: false },
    TreeItem { key: "n4", label: "调研笔记.md", depth: 2.0, dir: false, trash: false },
    TreeItem { key: "trash", label: ".trash", depth: 0.0, dir: true, trash: true },
];

/// Sample Markdown loaded into the editor (includes task-list lines).
const SAMPLE_MD: &str = "# 项目计划

noter 三栏主界面的阶段性计划。

## 待办

- [x] 搭建应用壳（Rune）
- [x] 目录树静态节点
- [ ] 编辑器接入同步引擎
- [ ] 预览富排版

> 阶段产物，样式先内联，后续接入 design-system token。

更多背景见 `docs/design.md`。
";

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

/// One demo note contributing tasks to the aggregated todo view.
struct NoteDoc {
    path: &'static str,
    text: String,
}

const TODO_NOTES: &[&str] = &[
    // "工作笔记/项目计划.md" — same content as SAMPLE_MD (kept as separate copy
    // so toggling in the todo view never shifts the editor demo).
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
        .map(|(i, md)| NoteDoc { path: NOTE_PATHS[i], text: (*md).to_string() })
        .collect()
}

const NOTE_PATHS: &[&str] = &[
    "工作笔记/项目计划.md",
    "工作笔记/会议记录.md",
    "工作笔记/随想.md",
    "工作笔记/子目录/调研笔记.md",
];

struct State {
    /// `None` = workspace (three-pane), `Some(_)` = aggregated todo view.
    todo_view: bool,
    mode: Mode,
    selected: &'static str,
    editor: TextEdit,
    notes: Vec<NoteDoc>,
    filter: TaskFilter,
}

impl Default for State {
    fn default() -> Self {
        Self {
            todo_view: false,
            mode: Mode::Split,
            selected: "n1",
            editor: TextEdit::new(SAMPLE_MD),
            notes: demo_notes(),
            filter: TaskFilter::All,
        }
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
    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let accent = accent(dark);
    let [top, right, bottom, left] = cx.safe_area();

    col().w_full().h_full().fill(t.bg)
        .pt(8.0 + top).pr(8.0 + right).pb(8.0 + bottom).pl(8.0 + left)
        .gap(8.0)
        .child(top_bar(s, t, accent))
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
        notes.iter().map(|n| extract_tasks(&n.text)).flatten()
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
        .child(text("已同步").key("sync").font(type_::LABEL).color(sync_ok()))
}

/// Aggregated todo view: tasks from every demo note, grouped by source file.
fn todo_pane(s: &State, t: tok::Theme, accent: Color) -> El {
    // One toggle closes a task; the count from the top bar is mirrored here
    // via a per-filter tally shown in the filter row.
    let count_done = |notes: &[NoteDoc]| {
        notes.iter().map(|n| extract_tasks(&n.text)).flatten()
            .filter(|task| task.checked).count()
    };
    let count_all = |notes: &[NoteDoc]| {
        notes.iter().map(|n| extract_tasks(&n.text)).flatten().count()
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
        let tasks = extract_tasks(&note.text);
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
        let path = note.path;
        let mut group = col().key(format!("group-{path}")).w_full().gap(4.0);
        group = group.child(row().key(format!("group-head-{path}")).w_full().gap(8.0).center_y()
            .child(text(path).key(format!("group-title-{path}"))
                .font(type_::SECTION).color(t.text))
            .child(text(format!("{done_in_note}/{}", tasks.len()))
                .key(format!("group-badge-{path}")).font(type_::SECTION)
                .color(t.text_secondary)));
        for task in visible {
            let line = task.line;
            let mark = if task.checked { "☑" } else { "☐" };
            let mark_color = if task.checked { sync_ok() } else { accent };
            let mut task_row = row().key(format!("task-{path}-{line}")).w_full()
                .px(8.0).py(4.0).gap(8.0).center_y().radius(radius::SM)
                .fill(Color::TRANSPARENT)
                .on_press(move |st: &mut State| {
                    if let Some(note) = st.notes.iter_mut().find(|n| n.path == path) {
                        note.text = toggle_task_at_line(&note.text, line);
                    }
                })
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

/// Left pane: static two-level note tree plus collapsed `.trash`; click selects.
fn sidebar(s: &State, t: tok::Theme) -> El {
    let mut list = col().key("tree").w_full().gap(2.0);
    for item in TREE {
        let key = item.key;
        let selected = s.selected == key;
        let label_color = if item.trash { t.text_secondary } else { t.text };
        let prefix = if item.dir { "▾ " } else { "  " };
        let mut row = row().key(format!("tree-{key}")).w_full().h(32.0)
            .pl(8.0 + item.depth * 16.0).pr(8.0).gap(4.0).center_y()
            .radius(radius::SM)
            .fill(if selected { t.control_track } else { Color::TRANSPARENT })
            .on_press(move |st: &mut State| st.selected = key)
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

/// Middle pane: multi-line Rune text input loaded with the sample Markdown.
fn editor_pane(s: &State, t: tok::Theme) -> El {
    col().key("editor").w_full().h_full().padding(8.0).gap(8.0)
        .radius(radius::MD).fill(t.card)
        .child(text("Untitled.md").key("editor-title").font(type_::SECTION)
            .color(t.text_secondary))
        .child(el().key("editor-body").w_full().grow(1.0).min_h(0.0).radius(radius::SM)
            .fill(t.control_track)
            .child(text_input(&s.editor, tok::type_::BODY)
                .key("editor-input")
                .w_full().h_full().padding(8.0)
                .color(t.text)
                .on_edit(|st: &mut State| &mut st.editor)))
}

/// Right pane: "预览" title + noter-markdown tree rendered as styled blocks.
fn preview_pane(s: &State, t: tok::Theme) -> El {
    let doc: Document = noter_markdown::parse_document_tree(&s.editor.text);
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
    let app = rune::App::new(AppSpec::new("noter", (1280.0, 800.0), State::default, view));
    app.run();
}
