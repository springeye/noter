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
fn chinese_whole_phrase_query() {
    let dir = tmp_index_dir("chinese");
    let mut idx = open_at(&dir);
    idx.index_doc("c.md", "日记", "今天天气很好，我们一起去公园散步。").unwrap();
    idx.flush().unwrap();

    // 默认 SimpleTokenizer 把逗号分隔的整段连续中文各切成单 token：
    // 索引后 token 为「今天天气很好」「我们一起去公园散步」。
    // 因此查询串与索引中的整段 run 完全一致时可命中。
    let hits = idx.search("我们一起去公园散步", 10).unwrap();
    assert_eq!(hits.len(), 1, "exact whole-run CJK query should match");
    assert_eq!(hits[0].path, "c.md");

    // 部分串（不同 token）不命中——记录当前限制。
    let partial = idx.search("公园散步", 10).unwrap();
    assert!(partial.is_empty(), "partial CJK runs do NOT match with default tokenizer (documented limitation)");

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
