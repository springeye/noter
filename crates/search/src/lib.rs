//! noter-search: the M1 full-text search layer.
//!
//! Dual-backend design (see docs/design.md):
//! - Desktop: `TantivyIndex` (local disk index, feature `tantivy`, enabled by default).
//! - Web/wasm: `MemSearch` (pure in-memory substring matching as the portable
//!   fallback, no filesystem dependency).
//!
//! The unified abstraction is the [`SearchIndex`] trait; [`for_target()`]
//! picks the backend automatically based on the compilation target.
//!
//! # CJK (Chinese) search
//! - `TantivyIndex` uses a custom CJK uni-gram tokenizer (`CjkUnigramTokenizer`):
//!   consecutive CJK characters are split per character, Latin text is split
//!   into words and lowercased; indexing and querying share the same tokenization
//!   rules, so Chinese substring queries can recall. Multi-word queries are
//!   grouped by whitespace with AND semantics both within and across groups
//!   (see the `tantivy_backend` module docs for details).
//! - `MemSearch` provides case-folded **substring matching**, guaranteeing
//!   Chinese substring queries; it backs the Chinese search experience on wasm.

pub mod mem;
#[cfg(all(feature = "tantivy", not(target_arch = "wasm32")))]
pub mod tantivy_backend;

use std::path::Path;

use thiserror::Error;

/// A single search result.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    /// Unique document path (the caller's primary key).
    pub path: String,
    /// Document title.
    pub title: String,
    /// Relevance score: BM25 (Tantivy) or heuristic (MemSearch); higher is more relevant.
    pub score: f32,
    /// Snippet of the hit context (Tantivy: SnippetGenerator fragment; MemSearch: ~40 chars around the hit).
    pub snippet: String,
}

#[derive(Debug, Error)]
pub enum SearchError {
    #[error("index backend error: {0}")]
    Backend(String),
    #[error("index directory error: {0}")]
    Io(#[from] std::io::Error),
}

/// Unified interface for full-text search indexes (synchronous API).
///
/// `path` is the document primary key: calling `index_doc` again with the same
/// `path` is equivalent to an update (the old version is deleted before the new
/// one is added, so no duplicate results are produced); after `remove_doc` the
/// document immediately becomes unsearchable (for the Tantivy backend this means
/// after flush/commit; `search` reloads the latest commit internally).
pub trait SearchIndex: Send + Sync {
    /// Indexes (adds or updates) a document.
    fn index_doc(&mut self, path: &str, title: &str, body: &str) -> Result<(), SearchError>;
    /// Removes a document from the index. Succeeds silently if it does not exist.
    fn remove_doc(&mut self, path: &str) -> Result<(), SearchError>;
    /// Searches, returning at most `limit` hits sorted by descending relevance.
    fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, SearchError>;
    /// Explicitly commits/persists pending index changes. `search` only sees flushed content.
    fn flush(&mut self) -> Result<(), SearchError>;
}

/// Picks a search backend by compilation target:
/// - `wasm32`: [`MemSearch`] (portable fallback).
/// - Desktop + feature `tantivy`: [`tantivy_backend::TantivyIndex`] (`index_dir` is the index directory).
/// - Desktop without the feature: degrades to [`MemSearch`].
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
