//! noter-markdown: a comrak wrapper providing the parsing layer for editor
//! preview and Todo aggregation.
//!
//! - [`parse_document`]: parses Markdown into a serializable block-level tree
//!   ([`Document`]), with inline content flattened into styled text segments
//!   ([`Inline`]).
//! - [`extract_tasks`]: extracts `- [ ]` / `- [x]` task lines (including
//!   `#tag`) for the Todo aggregate view.
//! - [`toggle_task_at_line`]: checks/unchecks a task by line number and
//!   returns the updated text.

use comrak::nodes::{NodeValue, TableAlignment};
use comrak::{parse_document, Arena, Options};
use serde::Serialize;

/// Block-level structure tree.
#[derive(Debug, Clone, Serialize)]
pub struct Document {
    pub blocks: Vec<Block>,
}

/// Block-level node. Inline content is uniformly flattened into styled [`Inline`] text segments.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub enum Block {
    Heading {
        level: u8,
        inlines: Vec<Inline>,
    },
    Paragraph {
        inlines: Vec<Inline>,
    },
    CodeBlock {
        language: Option<String>,
        code: String,
        fenced: bool,
    },
    List {
        ordered: bool,
        start: u64,
        items: Vec<ListItem>,
    },
    Table {
        alignments: Vec<TableAlign>,
        /// Each row is a list of cells; each cell is a sequence of inline segments.
        rows: Vec<TableRow>,
    },
    BlockQuote {
        blocks: Vec<Block>,
    },
    ThematicBreak,
}

/// List item. `task` being `Some(checked)` marks a GFM task list item.
#[derive(Debug, Clone, Serialize)]
pub struct ListItem {
    pub blocks: Vec<Block>,
    pub task: Option<bool>,
}

/// Table cell.
#[derive(Debug, Clone, Serialize)]
pub struct TableCell {
    pub inlines: Vec<Inline>,
}

/// Table row.
#[derive(Debug, Clone, Serialize)]
pub struct TableRow {
    pub header: bool,
    pub cells: Vec<TableCell>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TableAlign {
    None,
    Left,
    Center,
    Right,
}

/// Inline text segment. Adjacent text with identical styling has been merged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "value")]
pub enum Inline {
    Text {
        text: String,
        bold: bool,
        italic: bool,
        strikethrough: bool,
        code: bool,
    },
    Link {
        url: String,
        title: String,
        inlines: Vec<Inline>,
    },
    Image {
        url: String,
        alt: String,
    },
}

/// Task item extracted from Markdown, consumed directly by the Todo aggregate view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskItem {
    pub text: String,
    pub checked: bool,
    /// 1-based line number in the source file.
    pub line: usize,
    pub tags: Vec<String>,
}

fn comrak_options() -> Options<'static> {
    let mut opts = Options::default();
    opts.extension.strikethrough = true;
    opts.extension.table = true;
    opts.extension.autolink = true;
    opts.extension.tasklist = true;
    opts
}

/// Parses Markdown into a block-level structure tree.
pub fn parse_document_tree(md: &str) -> Document {
    let arena = Arena::new();
    let root = parse_document(&arena, md, &comrak_options());
    Document {
        blocks: blocks_of_children(root),
    }
}

fn blocks_of_children<'a>(node: comrak::nodes::Node<'a>) -> Vec<Block> {
    let mut out = Vec::new();
    let mut child = node.first_child();
    while let Some(c) = child {
        out.extend(block_of(c));
        child = c.next_sibling();
    }
    out
}

fn block_of(node: comrak::nodes::Node) -> Option<Block> {
    let ast = node.data();
    match &ast.value {
        NodeValue::Document => Some(Block::Paragraph {
            inlines: Vec::new(),
        }),
        NodeValue::Paragraph => Some(Block::Paragraph {
            inlines: inlines_of_children(node),
        }),
        NodeValue::Heading(h) => Some(Block::Heading {
            level: h.level,
            inlines: inlines_of_children(node),
        }),
        NodeValue::CodeBlock(cb) => Some(Block::CodeBlock {
            language: if cb.info.is_empty() {
                None
            } else {
                cb.info.split_whitespace().next().map(str::to_string)
            },
            code: cb.literal.clone(),
            fenced: cb.fenced,
        }),
        NodeValue::List(list) => {
            let mut items = Vec::new();
            let mut child = node.first_child();
            while let Some(li) = child {
                // comrak 1.x: plain items are Item; GFM task items appear directly as TaskItem nodes in place of list items.
                let task_flag = match &li.data().value {
                    NodeValue::Item(_) => li.first_child().and_then(|c| match &c.data().value {
                        NodeValue::TaskItem(item) => Some(item.symbol.is_some()),
                        _ => None,
                    }),
                    NodeValue::TaskItem(item) => Some(item.symbol.is_some()),
                    _ => None,
                };
                if let (NodeValue::Item(_), _) | (NodeValue::TaskItem(_), _) =
                    (&li.data().value, ())
                {
                    items.push(ListItem {
                        blocks: blocks_of_children(li),
                        task: task_flag,
                    });
                }
                child = li.next_sibling();
            }
            Some(Block::List {
                ordered: matches!(list.list_type, comrak::nodes::ListType::Ordered),
                start: list.start as u64,
                items,
            })
        }
        NodeValue::TaskItem(_) => {
            // Top-level stray TaskItem (not under a List): treat as a paragraph.
            Some(Block::Paragraph {
                inlines: inlines_of_children(node),
            })
        }
        NodeValue::Table(t) => {
            let mut rows = Vec::new();
            let mut child = node.first_child();
            while let Some(tr) = child {
                if let NodeValue::TableRow(ref row) = tr.data().value {
                    let mut cells = Vec::new();
                    let mut cell = tr.first_child();
                    while let Some(td) = cell {
                        if let NodeValue::TableCell = td.data().value {
                            cells.push(TableCell {
                                inlines: inlines_of_children(td),
                            });
                        }
                        cell = td.next_sibling();
                    }
                    rows.push(TableRow {
                        header: row.header,
                        cells,
                    });
                }
                child = tr.next_sibling();
            }
            Some(Block::Table {
                alignments: t
                    .alignments
                    .iter()
                    .map(|a| match a {
                        TableAlignment::None => TableAlign::None,
                        TableAlignment::Left => TableAlign::Left,
                        TableAlignment::Center => TableAlign::Center,
                        TableAlignment::Right => TableAlign::Right,
                    })
                    .collect(),
                rows,
            })
        }
        NodeValue::BlockQuote => Some(Block::BlockQuote {
            blocks: blocks_of_children(node),
        }),
        NodeValue::ThematicBreak(_) => Some(Block::ThematicBreak),
        _ => None,
    }
}

fn inlines_of_children(node: comrak::nodes::Node) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::new();
    let mut child = node.first_child();
    while let Some(c) = child {
        collect_inline(c, &mut InlineStyle::default(), &mut out);
        child = c.next_sibling();
    }
    out
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    strikethrough: bool,
}

fn push_text(out: &mut Vec<Inline>, text: &str, style: InlineStyle, code: bool) {
    if text.is_empty() {
        return;
    }
    if let Some(Inline::Text {
        text: last,
        bold,
        italic,
        strikethrough,
        code: last_code,
    }) = out.last_mut()
    {
        if *bold == style.bold
            && *italic == style.italic
            && *strikethrough == style.strikethrough
            && *last_code == code
        {
            last.push_str(text);
            return;
        }
    }
    out.push(Inline::Text {
        text: text.to_string(),
        bold: style.bold,
        italic: style.italic,
        strikethrough: style.strikethrough,
        code,
    });
}

fn collect_inline(node: comrak::nodes::Node, style: &InlineStyle, out: &mut Vec<Inline>) {
    match &node.data().value {
        NodeValue::Text(t) => push_text(out, t, *style, false),
        NodeValue::Code(c) => push_text(out, &c.literal, *style, true),
        NodeValue::Strong(_) => walk_children(node, &InlineStyle { bold: true, ..*style }, out),
        NodeValue::Emph(_) => walk_children(node, &InlineStyle { italic: true, ..*style }, out),
        NodeValue::Strikethrough(_) => {
            walk_children(node, &InlineStyle { strikethrough: true, ..*style }, out)
        }
        NodeValue::Link(l) => {
            let mut inner: Vec<Inline> = Vec::new();
            walk_children(node, style, &mut inner);
            out.push(Inline::Link {
                url: l.url.clone(),
                title: l.title.clone(),
                inlines: inner,
            });
        }
        NodeValue::Image(l) => {
            let mut alt = String::new();
            let mut child = node.first_child();
            while let Some(c) = child {
                collect_alt(c, &mut alt);
                child = c.next_sibling();
            }
            out.push(Inline::Image {
                url: l.url.clone(),
                alt,
            });
        }
        NodeValue::HtmlInline(h) => push_text(out, h, *style, true),
        _ => {}
    }
}

/// Image alt text is taken as plain text.
fn collect_alt(node: comrak::nodes::Node, alt: &mut String) {
    match &node.data().value {
        NodeValue::Text(t) => alt.push_str(t),
        NodeValue::Code(c) => alt.push_str(&c.literal),
        NodeValue::HtmlInline(h) => alt.push_str(h),
        NodeValue::Strong(_) => walk_children_alt(node, alt),
        NodeValue::Emph(_) => walk_children_alt(node, alt),
        NodeValue::Strikethrough(_) => walk_children_alt(node, alt),
        _ => {}
    }
}

fn walk_children_alt(node: comrak::nodes::Node, alt: &mut String) {
    let mut child = node.first_child();
    while let Some(c) = child {
        collect_alt(c, alt);
        child = c.next_sibling();
    }
}

fn walk_children(node: comrak::nodes::Node, style: &InlineStyle, out: &mut Vec<Inline>) {
    collect_children(node, style, out);
}

fn collect_children(node: comrak::nodes::Node, style: &InlineStyle, out: &mut Vec<Inline>) {
    let mut child = node.first_child();
    while let Some(c) = child {
        collect_inline(c, style, out);
        child = c.next_sibling();
    }
}

/// Extracts all task items from the document (including nested lists).
/// `line` is the 1-based line number in the source file.
pub fn extract_tasks(md: &str) -> Vec<TaskItem> {
    let arena = Arena::new();
    let root = parse_document(&arena, md, &comrak_options());
    let mut tasks = Vec::new();
    collect_tasks(root, &mut tasks);
    tasks
}

fn collect_tasks(node: comrak::nodes::Node, out: &mut Vec<TaskItem>) {
    if let NodeValue::TaskItem(item) = node.data().value.clone() {
        let text = plain_text(node);
        out.push(TaskItem {
            tags: parse_tags(&text),
            text,
            checked: item.symbol.is_some(),
            line: node.data().sourcepos.start.line,
        });
    }
    let mut child = node.first_child();
    while let Some(c) = child {
        collect_tasks(c, out);
        child = c.next_sibling();
    }
}

/// Task text = plain-text concatenation of descendant Text/Code/HtmlInline (link text is kept).
fn plain_text(node: comrak::nodes::Node) -> String {
    let mut s = String::new();
    let mut d = node.descendants();
    if let Some(first) = d.next() {
        for n in std::iter::once(first).chain(d) {
            match &n.data().value {
                NodeValue::Text(t) => s.push_str(t),
                NodeValue::Code(c) => s.push_str(&c.literal),
                NodeValue::HtmlInline(h) => s.push_str(h),
                _ => {}
            }
        }
    }
    s.trim().to_string()
}

/// Parses `#tag`: `#` followed by alphanumerics/underscores/hyphens, split on whitespace.
fn parse_tags(text: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for token in text.split_whitespace() {
        if let Some(rest) = token.strip_prefix('#') {
            if rest.is_empty() {
                continue;
            }
            let tag: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            if !tag.is_empty() && !tags.contains(&tag) {
                tags.push(tag);
            }
        }
    }
    tags
}

/// Toggles the task on the given line (1-based) between `[ ]` / `[x]` and
/// returns the new text. Returns the input unchanged if the line has no task marker.
pub fn toggle_task_at_line(md: &str, line: usize) -> String {
    let mut out = String::with_capacity(md.len());
    for (i, l) in split_lines(md).iter().enumerate() {
        if i + 1 == line {
            out.push_str(&toggle_in_line(l));
        } else {
            out.push_str(l);
        }
    }
    out
}

fn split_lines(md: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = Vec::new();
    let mut rest = md;
    while let Some(pos) = rest.find('\n') {
        let (l, r) = rest.split_at(pos + 1);
        lines.push(l);
        rest = r;
    }
    if !rest.is_empty() {
        lines.push(rest);
    }
    lines
}

fn toggle_in_line(line: &str) -> String {
    // Only toggle the task marker when the line looks like `- [ ] ` / `1. [x] `
    // (optional indentation, optional `\r`).
    let bytes = line.as_bytes();
    let mut i = 0;
    // Skip leading whitespace
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    // List marker: [-*+] or digits + ['.'/')']
    if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+' || bytes[i] == b'*') {
        i += 1;
    } else {
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == start || i >= bytes.len() || (bytes[i] != b'.' && bytes[i] != b')') {
            return line.to_string();
        }
        i += 1;
    }
    // Whitespace must follow the marker
    if i >= bytes.len() || bytes[i] != b' ' {
        return line.to_string();
    }
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    // Task brackets
    if i + 2 < bytes.len()
        && bytes[i] == b'['
        && (bytes[i + 1] == b' ' || bytes[i + 1] == b'x' || bytes[i + 1] == b'X')
        && bytes[i + 2] == b']'
    {
        let mid = if bytes[i + 1] == b' ' { 'x' } else { ' ' };
        let mut s = line.to_string();
        s.replace_range(i..i + 3, &format!("[{}]", mid));
        return s;
    }
    line.to_string()
}

#[cfg(test)]
mod tests;
