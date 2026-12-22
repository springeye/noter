//! Tantivy 后端集成测试（仅桌面 + feature `tantivy` 下编译执行）。
//!
//! 注意可见性语义：只有 flush/commit（或攒满自动 commit 阈值）之后的
//! 内容才可搜，每个用例搜索前都显式 `flush()`。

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

    // 空查询返回空。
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

    // 删除不存在的 path 静默成功。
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
    // 同 path 重索引 = 更新，不产生重复命中。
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
    // 未 flush：不可搜。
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

    // uni-gram 分词后查询「笔记」切为 笔+记，AND 即可召回含「笔记」的文档。
    let hits = idx.search("笔记", 10).unwrap();
    assert_eq!(hits.len(), 1, "uni-gram substring query should match");
    assert_eq!(hits[0].path, "d.md");

    // 单字查询也可命中（仅含该字的文档）。
    assert_eq!(idx.search("散", 10).unwrap().len(), 1);

    // 原整段查询依然命中（uni-gram 是它的超集）。
    assert_eq!(idx.search("公园散步", 10).unwrap().len(), 1);

    // 不含任何查询字的文档不命中。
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

    // 「会议 记录」= (会 AND 议) AND (记 AND 录)：只有 a.md 同时满足。
    let hits = idx.search("会议 记录", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, "a.md");

    // 单词「会议」两篇都命中。
    assert_eq!(idx.search("会议", 10).unwrap().len(), 2);

    // AND 语义：查询含不存在字（录 只在 a.md，茶 哪都没有）不命中。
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

    // 中英混合查询，分组 AND。
    let hits = idx.search("rust 笔记", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, "a.md");

    // 大小写折叠对西文生效。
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
