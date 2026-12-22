//! noter-search: M1 全文搜索层。
//!
//! 双后端设计（见 docs/design.md）：
//! - 桌面：`TantivyIndex`（本地磁盘索引，feature `tantivy`，默认开启）。
//! - Web/wasm：`MemSearch`（纯内存子串匹配的便携回退，无文件系统依赖）。
//!
//! 统一抽象是 [`SearchIndex`] trait；[`for_target()`] 按编译目标自动选择后端。
//!
//! # 中文搜索现状与限制
//! - `TantivyIndex` 目前使用 tantivy 默认 `SimpleTokenizer`：连续的 CJK 字符
//!   会被切成**整段单 token**（不按字/uni-gram 切分）。因此中文查询只有与
//!   索引时的整段词形完全一致才能命中；中文子串匹配不受支持。引入按字
//!   分词 / uni-gram tokenizer 属于后续优化（见 README 注释与本模块 TODO）。
//! - `MemSearch` 提供大小写折叠后的**子串匹配**，中文子串查询有保证；
//!   wasm 端的中文搜索体验由它兜底。

pub mod mem;
#[cfg(all(feature = "tantivy", not(target_arch = "wasm32")))]
pub mod tantivy_backend;

use std::path::Path;

use thiserror::Error;

/// 单条搜索结果。
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    /// 文档唯一路径（调用方的主键）。
    pub path: String,
    /// 文档标题。
    pub title: String,
    /// BM25（Tantivy）或启发式（MemSearch）相关性得分，越大越相关。
    pub score: f32,
    /// 命中上下文摘要（Tantivy: SnippetGenerator 片段；MemSearch: 命中词前后各 40 字符）。
    pub snippet: String,
}

#[derive(Debug, Error)]
pub enum SearchError {
    #[error("index backend error: {0}")]
    Backend(String),
    #[error("index directory error: {0}")]
    Io(#[from] std::io::Error),
}

/// 全文搜索索引的统一接口（同步 API）。
///
/// `path` 是文档主键：对同一 `path` 重复 `index_doc` 等价于更新（旧版本
/// 先删后加，不会产生重复结果）；`remove_doc` 后文档立即不可搜（对
/// Tantivy 后端指 flush/commit 之后；`search` 内部会 reload 最新提交）。
pub trait SearchIndex: Send + Sync {
    /// 索引（新增或更新）一个文档。
    fn index_doc(&mut self, path: &str, title: &str, body: &str) -> Result<(), SearchError>;
    /// 从索引中删除一个文档。不存在时静默成功。
    fn remove_doc(&mut self, path: &str) -> Result<(), SearchError>;
    /// 搜索，按相关性降序返回至多 `limit` 条。
    fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, SearchError>;
    /// 显式提交/持久化挂起的索引变更。`search` 只能看到已 flush 的内容。
    fn flush(&mut self) -> Result<(), SearchError>;
}

/// 按编译目标选择搜索后端：
/// - `wasm32`：[`MemSearch`]（便携回退）。
/// - 桌面 + feature `tantivy`：[`tantivy_backend::TantivyIndex`]（`index_dir` 为索引目录）。
/// - 桌面但关闭 feature：退化为 [`MemSearch`]。
pub fn for_target(index_dir: &Path) -> Result<Box<dyn SearchIndex>, SearchError> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = index_dir;
        Ok(Box::new(mem::MemSearch::new()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        #[cfg(feature = "tantivy")]
        {
            return Ok(Box::new(tantivy_backend::TantivyIndex::open(index_dir)?));
        }
        #[cfg(not(feature = "tantivy"))]
        {
            let _ = index_dir;
            Ok(Box::new(mem::MemSearch::new()))
        }
    }
}

#[cfg(all(test, feature = "tantivy", not(target_arch = "wasm32")))]
mod tantivy_tests;
