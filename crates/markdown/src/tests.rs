use super::*;

#[test]
fn extract_basic_tasks() {
    let md = "- [ ] open task #work\n- [x] finished task #work #urgent\n- plain item\n";
    let tasks = extract_tasks(md);
    assert_eq!(tasks.len(), 2);
    assert!(!tasks[0].checked);
    assert_eq!(tasks[0].line, 1);
    assert_eq!(tasks[0].tags, vec!["work"]);
    assert!(tasks[1].checked);
    assert_eq!(tasks[1].line, 2);
    assert_eq!(tasks[1].tags, vec!["work", "urgent"]);
}

#[test]
fn extract_tasks_nested_lists() {
    let md = "- top level\n  - [ ] nested one #a\n  - [X] nested two\n- [ ] top-level task\n";
    let tasks = extract_tasks(md);
    assert_eq!(tasks.len(), 3);
    assert_eq!(tasks[0].line, 2);
    assert!(!tasks[0].checked);
    // [X] also counts as checked
    assert!(tasks[1].checked);
    assert_eq!(tasks[1].line, 3);
    assert_eq!(tasks[2].line, 4);
}

#[test]
fn extract_tasks_tags_unicode_and_punctuation() {
    let md = "- [ ] buy groceries #café #tag-with-dash.#not_tag\n";
    let tasks = extract_tasks(md);
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].tags, vec!["café", "tag-with-dash"]);
}

#[test]
fn extract_tasks_task_with_inline_markup() {
    let md = "- [ ] **bold** and `code` [link](https://example.com)\n";
    let tasks = extract_tasks(md);
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].text, "bold and code link");
}

#[test]
fn toggle_roundtrip() {
    let md = "- [ ] task one\n- [x] task two\n";
    let after = toggle_task_at_line(md, 1);
    assert_eq!(after, "- [x] task one\n- [x] task two\n");
    let back = toggle_task_at_line(&after, 1);
    assert_eq!(back, md);
}

#[test]
fn toggle_only_target_line() {
    let md = "- [ ] a\n- [ ] b\n";
    assert_eq!(
        toggle_task_at_line(md, 2),
        "- [ ] a\n- [x] b\n"
    );
}

#[test]
fn toggle_last_line_without_trailing_newline() {
    let md = "- [ ] a\n- [x] b";
    assert_eq!(toggle_task_at_line(md, 2), "- [ ] a\n- [ ] b");
}

#[test]
fn toggle_non_task_line_is_noop() {
    let md = "# Heading [ ] looks like\n- plain item\n";
    assert_eq!(toggle_task_at_line(md, 1), md);
    assert_eq!(toggle_task_at_line(md, 2), md);
}

#[test]
fn toggle_matches_extract_line_numbers() {
    let md = "Intro\n\n- [ ] todo #tag\n\n## Section\n\n- [x] done\n";
    let tasks = extract_tasks(md);
    assert_eq!(tasks.len(), 2);
    for t in &tasks {
        let toggled = toggle_task_at_line(md, t.line);
        let now = extract_tasks(&toggled);
        let flipped = now.iter().find(|n| n.text == t.text).unwrap();
        assert_eq!(flipped.checked, !t.checked, "line {}", t.line);
    }
}

#[test]
fn parse_heading_paragraph() {
    let doc = parse_document_tree("# Main Title\n\nBody *italic* **bold** ~~gone~~ `code`\n");
    assert_eq!(doc.blocks.len(), 2);
    assert!(matches!(
        &doc.blocks[0],
        Block::Heading { level: 1, .. }
    ));
    match &doc.blocks[1] {
        Block::Paragraph { inlines } => {
            // Same-style merging: Text("Body "), Text("italic", italic), Text(" "), Text("bold", bold)...
            let texts: Vec<&Inline> = inlines.iter().collect();
            assert!(texts.iter().any(|i| matches!(
                i,
                Inline::Text { text, italic: true, .. } if text == "italic"
            )));
            assert!(texts.iter().any(|i| matches!(
                i,
                Inline::Text { text, bold: true, .. } if text == "bold"
            )));
            assert!(texts.iter().any(|i| matches!(
                i,
                Inline::Text { text, strikethrough: true, .. } if text == "gone"
            )));
            assert!(texts.iter().any(|i| matches!(
                i,
                Inline::Text { text, code: true, .. } if text == "code"
            )));
        }
        _ => panic!("expected paragraph"),
    }
}

#[test]
fn parse_code_block() {
    let doc = parse_document_tree("```rust\nfn main() {}\n```\n");
    match &doc.blocks[0] {
        Block::CodeBlock {
            language,
            code,
            fenced,
        } => {
            assert_eq!(language.as_deref(), Some("rust"));
            assert_eq!(code, "fn main() {}\n");
            assert!(*fenced);
        }
        _ => panic!("expected code block"),
    }
}

#[test]
fn parse_table() {
    let doc = parse_document_tree(
        "| A | B |\n|:-:|--:|\n| 1 | 2 |\n",
    );
    match &doc.blocks[0] {
        Block::Table { alignments, rows } => {
            assert_eq!(alignments, &vec![TableAlign::Center, TableAlign::Right]);
            assert_eq!(rows.len(), 2);
            assert!(rows[0].header);
            assert_eq!(rows[0].cells[0].inlines[0].text_repr(), "A");
            assert_eq!(rows[1].cells[1].inlines[0].text_repr(), "2");
        }
        _ => panic!("expected table"),
    }
}

#[test]
fn parse_blockquote_and_list() {
    let doc = parse_document_tree("> quoted text\n\n1. first\n2. second\n");
    assert_eq!(doc.blocks.len(), 2);
    assert!(matches!(&doc.blocks[0], Block::BlockQuote { .. }));
    match &doc.blocks[1] {
        Block::List {
            ordered,
            start,
            items,
        } => {
            assert!(*ordered);
            assert_eq!(*start, 1);
            assert_eq!(items.len(), 2);
            assert!(items.iter().all(|i| i.task.is_none()));
        }
        _ => panic!("expected list"),
    }
}

#[test]
fn parse_list_task_flag() {
    let doc = parse_document_tree("- [ ] not done\n- [x] done\n- plain\n");
    match &doc.blocks[0] {
        Block::List { items, .. } => {
            assert_eq!(items[0].task, Some(false));
            assert_eq!(items[1].task, Some(true));
            assert_eq!(items[2].task, None);
        }
        _ => panic!("expected list"),
    }
}

#[test]
fn inline_link_and_image() {
    let doc = parse_document_tree("[link](https://a.b) and ![img](img.png)\n");
    match &doc.blocks[0] {
        Block::Paragraph { inlines } => {
            assert!(inlines.iter().any(|i| matches!(
                i,
                Inline::Link { url, inlines, .. }
                    if url == "https://a.b" && !inlines.is_empty()
            )));
            assert!(inlines
                .iter()
                .any(|i| matches!(i, Inline::Image { url, alt } if url == "img.png" && alt == "img")));
        }
        _ => panic!("expected paragraph"),
    }
}

#[test]
fn empty_document() {
    let doc = parse_document_tree("");
    assert!(doc.blocks.is_empty());
    assert!(extract_tasks("").is_empty());
    assert_eq!(toggle_task_at_line("", 1), "");
    // Blank document
    let doc2 = parse_document_tree("\n\n\n");
    assert!(doc2.blocks.is_empty());
    assert_eq!(toggle_task_at_line("a\n\n", 5), "a\n\n");
}

#[test]
fn document_serializes_to_json() {
    let doc = parse_document_tree("# T\n\n- [ ] x\n");
    let json = serde_json::to_string(&doc).unwrap();
    assert!(json.contains("\"type\":\"Heading\""));
    assert!(json.contains("\"task\":false"));
}

impl Inline {
    /// Test helper: get the content of a Text variant.
    fn text_repr(&self) -> &str {
        match self {
            Inline::Text { text, .. } => text,
            _ => panic!("not text"),
        }
    }
}
