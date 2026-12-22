//! Tantivy backend integration tests (compiled and run on desktop only, with feature `tantivy`).
//!
//! Note the visibility semantics: content is only searchable after flush/commit
//! (or once the auto-commit threshold accumulates); every case calls `flush()`
//! explicitly before searching.

use std::path::Path;

use crate::SearchIndex;

fn tmp_index_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("noter-search-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn open_at(dir: &Path) -> Box<dyn SearchIndex> {
    Box::new(crate::tantivy_backend::TantivyIndex::open(dir).expect("open index"))
}

#[test]
fn index_and_search() {
    let dir = tmp_index_dir("basic");
    let mut idx = open_at(&dir);
    idx.index_doc("a.md", "The Old Man", "He was an old man who fished alone in a skiff.")
        .unwrap();
    idx.index_doc("b.md", "Cookbook", "Recipes for tomatoes and basil.").unwrap();
    idx.flush().unwrap();

    let hits = idx.search("fished", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, "a.md");
    assert_eq!(hits[0].title, "The Old Man");
    assert!(!hits[0].snippet.is_empty());

    // An empty query returns nothing.
    assert!(idx.search("", 10).unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn delete_then_not_searchable() {
    let dir = tmp_index_dir("delete");
    let mut idx = open_at(&dir);
    idx.index_doc("a.md", "T", "searchable content here").unwrap();
    idx.flush().unwrap();
    assert_eq!(idx.search("searchable", 10).unwrap().len(), 1);

    idx.remove_doc("a.md").unwrap();
    idx.flush().unwrap();
    assert_eq!(idx.search("searchable", 10).unwrap().len(), 0);

    // Removing a non-existent path succeeds silently.
    idx.remove_doc("missing.md").unwrap();
    idx.flush().unwrap();

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn update_same_path_dedups() {
    let dir = tmp_index_dir("update");
    let mut idx = open_at(&dir);
    idx.index_doc("a.md", "V1", "first version content").unwrap();
    idx.flush().unwrap();
    // Re-indexing the same path = update, no duplicate hits.
    idx.index_doc("a.md", "V2", "second version content").unwrap();
    idx.flush().unwrap();

    let hits = idx.search("version", 10).unwrap();
    assert_eq!(hits.len(), 1, "same path must not produce duplicate hits");
    assert_eq!(hits[0].title, "V2");
    assert_eq!(idx.search("first", 10).unwrap().len(), 0);
    assert_eq!(idx.search("second", 10).unwrap().len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unflushed_pending_docs_not_visible() {
    let dir = tmp_index_dir("pending");
    let mut idx = open_at(&dir);
    idx.index_doc("a.md", "T", "flush visibility check").unwrap();
    // Not flushed: not searchable.
    assert_eq!(idx.search("visibility", 10).unwrap().len(), 0);
    idx.flush().unwrap();
    assert_eq!(idx.search("visibility", 10).unwrap().len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn chinese_unigram_substring_query() {
    let dir = tmp_index_dir("chinese");
    let mut idx = open_at(&dir);
    idx.index_doc("c.md", "日记", "今天天气很好，我们一起去公园散步。").unwrap();
    idx.index_doc("d.md", "读书笔记", "用 Rust 编写的笔记应用设计文档。").unwrap();
    idx.flush().unwrap();

    // After uni-gram tokenization the two-character query splits into one term per
    // character; AND is enough to recall documents containing the phrase.
    let hits = idx.search("笔记", 10).unwrap();
    assert_eq!(hits.len(), 1, "uni-gram substring query should match");
    assert_eq!(hits[0].path, "d.md");

    // A single-character query also hits (documents containing that character only).
    assert_eq!(idx.search("散", 10).unwrap().len(), 1);

    // The original whole-phrase query still hits (uni-gram is its superset).
    assert_eq!(idx.search("公园散步", 10).unwrap().len(), 1);

    // Documents containing none of the query characters do not hit.
    assert!(idx.search("咖啡", 10).unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn chinese_multiword_and_query() {
    let dir = tmp_index_dir("chinese-and");
    let mut idx = open_at(&dir);
    idx.index_doc("a.md", "会议", "本周三的项目会议记录已归档。").unwrap();
    idx.index_doc("b.md", "纪要", "会议纪要要点整理。").unwrap();
    idx.flush().unwrap();

    // The two-word query = (char1 AND char2) AND (char3 AND char4): only a.md satisfies both groups.
    let hits = idx.search("会议 记录", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, "a.md");

    // The first word alone hits both documents.
    assert_eq!(idx.search("会议", 10).unwrap().len(), 2);

    // AND semantics: a query containing a character that exists in only one document
    // (or nowhere) does not hit.
    assert!(idx.search("会议 茶水", 10).unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mixed_zh_en_query() {
    let dir = tmp_index_dir("mixed");
    let mut idx = open_at(&dir);
    idx.index_doc("a.md", "设计", "使用 Rust 编写笔记应用。").unwrap();
    idx.index_doc("b.md", "Go", "用 Go 实现的命令行工具。").unwrap();
    idx.flush().unwrap();

    // Mixed CJK/Latin query, grouped AND.
    let hits = idx.search("rust 笔记", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, "a.md");

    // Case folding applies to Latin text.
    assert_eq!(idx.search("RUST", 10).unwrap().len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reopen_persists() {
    let dir = tmp_index_dir("reopen");
    {
        let mut idx = open_at(&dir);
        idx.index_doc("a.md", "Persist", "index survives reopen").unwrap();
        idx.flush().unwrap();
    }
    {
        let idx = open_at(&dir);
        let hits = idx.search("survives", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "a.md");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn for_target_returns_tantivy_on_desktop() {
    let dir = tmp_index_dir("factory");
    let mut idx = crate::for_target(&dir).expect("for_target");
    idx.index_doc("a.md", "F", "factory produced backend").unwrap();
    idx.flush().unwrap();
    assert_eq!(idx.search("factory", 10).unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}
