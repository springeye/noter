//! noter app shell: three-pane workspace (sidebar tree / editor / preview) with a
//! top bar switching between Edit / Split / Preview modes. Static demo data only:
//! no persistence, no sync. Preview renders the editor's Markdown through comrak
//! into simple plain-text blocks.
//!
//! Mirrors `rune/examples/web-hello`: lib with `start()` (wasm-bindgen start on
//! wasm32), thin `main.rs` bin for desktop. Colors are inlined from
//! `design mockups/workspace.html` tokens for this phase.

#![forbid(unsafe_code)]


use comrak::nodes::AstNode;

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

struct State {
    mode: Mode,
    selected: &'static str,
    editor: TextEdit,
}

impl Default for State {
    fn default() -> Self {
        Self { mode: Mode::Split, selected: "n1", editor: TextEdit::new(SAMPLE_MD) }
    }
}

/// One plain-text block produced by comrak from the editor Markdown.
enum Block {
    Heading(usize, String),
    Para(String),
    Task(bool, String),
}

/// Parse the Markdown source with comrak and flatten it to simple text blocks
/// (headings / paragraphs / task items). Placeholder-grade rendering for the
/// preview pane; rich layout comes later.
fn extract_blocks(md: &str) -> Vec<Block> {
    use comrak::nodes::NodeValue;
    use comrak::{Arena, Options, parse_document};

    let mut options = Options::default();
    options.extension.tasklist = true;

    let arena = Arena::new();
    let root = parse_document(&arena, md, &options);

    let mut blocks = Vec::new();
    for node in root.children() {
        match &node.data.borrow().value {
            NodeValue::Heading(h) => {
                blocks.push(Block::Heading(h.level as usize, inline_text(node)));
            }
            NodeValue::Paragraph => blocks.push(Block::Para(inline_text(node))),
            NodeValue::TaskItem(t) => {
                blocks.push(Block::Task(t.symbol.is_some(), inline_text(node)));
            }
            NodeValue::List(_) => {
                for item in node.children() {
                    match &item.data.borrow().value {
                        NodeValue::TaskItem(t) => {
                            blocks.push(Block::Task(t.symbol.is_some(), inline_text(item)));
                        }
                        NodeValue::Paragraph => blocks.push(Block::Para(inline_text(item))),
                        _ => blocks.push(Block::Para(inline_text(item))),
                    }
                }
            }
            NodeValue::CodeBlock(cb) => blocks.push(Block::Para(cb.literal.clone())),
            _ => {}
        }
    }
    blocks
}

/// Concatenate all inline `Text` content under `node` into one plain string.
fn inline_text<'a>(node: &'a AstNode<'a>) -> String {
    use comrak::nodes::NodeValue;
    let mut out = String::new();
    for d in node.descendants() {        if let NodeValue::Text(t) = &d.data.borrow().value {
            out.push_str(t.as_ref());
            out.push(' ');
        }
    }
    out.trim_end().to_string()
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
        .child(row().w_full().grow(1.0).min_h(0.0).gap(8.0)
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
}

/// Top bar: app title, mode switcher, static sync status.
fn top_bar(s: &State, t: tok::Theme, accent: Color) -> El {
    let button = |mode: Mode, active: bool| {
        text(mode.label()).key(mode.label()).font(type_::LABEL)
            .color(if active { accent } else { t.text_secondary })
            .px(10.0).py(4.0).radius(radius::SM)
            .fill(if active { t.card } else { Color::TRANSPARENT })
            .on_press(move |st: &mut State| st.mode = mode)
    };
    row().key("topbar").w_full().h(44.0).px(12.0).gap(8.0).center_y()
        .radius(radius::MD).fill(t.card)
        .child(text("noter").key("brand").font(type_::TITLE).color(accent))
        .child(button(Mode::Edit, s.mode == Mode::Edit))
        .child(button(Mode::Split, s.mode == Mode::Split))
        .child(button(Mode::Preview, s.mode == Mode::Preview))
        .child(el().key("spacer").grow(1.0))
        .child(text("已同步").key("sync").font(type_::LABEL).color(sync_ok()))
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

/// Right pane: "预览" title + comrak output as plain paragraphs.
fn preview_pane(s: &State, t: tok::Theme) -> El {
    let blocks = extract_blocks(&s.editor.text);
    let mut body = col().key("preview-body").w_full().gap(8.0);
    for b in &blocks {
        match b {
            Block::Heading(1, line) => {
                body = body.child(text(line.clone()).font(tok::TextStyle::new(18.0, 700.0))
                    .color(t.text));
            }
            Block::Heading(level, line) => {
                let size = if *level == 2 { 15.0 } else { 14.0 };
                body = body.child(text(line.clone()).font(tok::TextStyle::new(size, 600.0))
                    .color(t.text));
            }
            Block::Task(done, line) => {
                let mark = if *done { "☑ " } else { "☐ " };
                body = body.child(text(format!("{mark}{line}"))
                    .font(type_::BODY)
                    .color(if *done { t.text_secondary } else { t.text }));
            }
            Block::Para(line) => {
                body = body.child(text(line.clone()).font(type_::BODY)
                    .color(t.text_secondary));
            }
        }
    }
    if blocks.is_empty() {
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
