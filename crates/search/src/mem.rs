//! Portable in-memory search backend (wasm-capable).
//!
//! Substring matching over normalized (lowercase-folded) text; the snippet
//! takes roughly 40 characters before and after the hit in the body. To keep
//! byte offsets safe after case folding, the snippet is taken from the folded
//! text (the hit fragment may display as lowercase) — an intentional trade-off.

use std::collections::HashMap;

use crate::{SearchError, SearchHit, SearchIndex};

/// Number of context characters around the hit in a snippet.
const SNIPPET_CONTEXT_CHARS: usize = 40;

#[derive(Default)]
pub struct MemSearch {
    /// path -> (title, body); the body is stored in folded lowercase form.
    docs: HashMap<String, (String, String)>,
}

/// Case-folding normalization (per char, avoiding string slicing on multibyte boundaries).
fn normalize(text: &str) -> String {
    text.to_lowercase()
}

fn make_snippet(lower_body: &str, needle: &str) -> String {
    let Some(pos) = lower_body.find(needle) else {
        return String::new();
    };
    let chars: Vec<char> = lower_body.chars().collect();
    let needle_len = needle.chars().count();
    // Case folding can change byte lengths, so byte offsets must first be converted
    // to char offsets, then sliced by char, ensuring multibyte characters (CJK) are not cut in half.
    let hit = lower_body[..pos].chars().count();
    let start = hit.saturating_sub(SNIPPET_CONTEXT_CHARS);
    let end = (hit + needle_len + SNIPPET_CONTEXT_CHARS).min(chars.len());
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.extend(&chars[start..end]);
    if end < chars.len() {
        out.push('…');
    }
    out
}

fn count_occurrences(haystack: &str, needle: &str) -> usize {
    if needle.is_empty() {
        return 0;
    }
    haystack.matches(needle).count()
}

impl MemSearch {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SearchIndex for MemSearch {
    fn index_doc(&mut self, path: &str, title: &str, body: &str) -> Result<(), SearchError> {
        self.docs
            .insert(path.to_string(), (title.to_string(), normalize(body)));
        Ok(())
    }

    fn remove_doc(&mut self, path: &str) -> Result<(), SearchError> {
        self.docs.remove(path);
        Ok(())
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, SearchError> {
        let needle = normalize(query);
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let mut hits: Vec<SearchHit> = self
            .docs
            .iter()
            .filter_map(|(path, (title, lower_body))| {
                let in_title = normalize(title).contains(&needle);
                let in_body = lower_body.contains(&needle);
                if !(in_title || in_body) {
                    return None;
                }
                // Heuristic score: body hit count is primary; title hits are weighted.
                let mut score = count_occurrences(lower_body, &needle) as f32;
                if in_title {
                    score += 10.0;
                }
                Some(SearchHit {
                    path: path.clone(),
                    title: title.clone(),
                    score,
                    snippet: make_snippet(lower_body, &needle),
                })
            })
            .collect();
        hits.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        hits.truncate(limit);
        Ok(hits)
    }

    fn flush(&mut self) -> Result<(), SearchError> {
        Ok(()) // Purely in-memory, nothing to persist
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_and_search_substring() {
        let mut idx = MemSearch::new();
        idx.index_doc("a.md", "Rust Notes", "The quick brown fox").unwrap();
        idx.index_doc("b.md", "Cookbook", "红狐狸 Fox 的食谱").unwrap();
        // Case folding + substring matching.
        let hits = idx.search("Quick", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "a.md");
        assert!(hits[0].snippet.contains("quick"));
    }

    #[test]
    fn chinese_substring_search() {
        let mut idx = MemSearch::new();
        // Place the hit in the middle of a long body to verify the 40-char context + ellipses.
        idx.index_doc("c.md", "日记", &format!("{}公园{}", "前".repeat(50), "后".repeat(50)))
            .unwrap();
        let hits = idx.search("公园", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains("公园"));
        assert!(hits[0].snippet.starts_with("…"));
        assert!(hits[0].snippet.ends_with("…"));
        // Short body: a substring (not the whole text) still matches.
        idx.index_doc("d.md", "随笔", "今天天气很好，我们去公园散步。").unwrap();
        assert_eq!(idx.search("散步", 10).unwrap().len(), 1);
    }

    #[test]
    fn remove_then_not_searchable() {
        let mut idx = MemSearch::new();
        idx.index_doc("a.md", "T", "body text").unwrap();
        assert_eq!(idx.search("body", 10).unwrap().len(), 1);
        idx.remove_doc("a.md").unwrap();
        assert_eq!(idx.search("body", 10).unwrap().len(), 0);
        // Removing a non-existent path succeeds silently.
        idx.remove_doc("missing.md").unwrap();
    }

    #[test]
    fn update_same_path_dedups() {
        let mut idx = MemSearch::new();
        idx.index_doc("a.md", "V1", "first version content").unwrap();
        idx.index_doc("a.md", "V2", "second version content").unwrap();
        assert_eq!(idx.search("first version", 10).unwrap().len(), 0);
        let hits = idx.search("second version", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "V2");
    }

    #[test]
    fn empty_query_returns_nothing() {
        let mut idx = MemSearch::new();
        idx.index_doc("a.md", "T", "hello").unwrap();
        assert_eq!(idx.search("", 10).unwrap().len(), 0);
    }

    #[test]
    fn limit_respected_and_sorted() {
        let mut idx = MemSearch::new();
        for i in 0..5 {
            idx.index_doc(&format!("{i}.md"), "T", "needle repeated once").unwrap();
        }
        idx.index_doc("top.md", "needle title", "unrelated").unwrap();
        let hits = idx.search("needle", 3).unwrap();
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].path, "top.md"); // Title weighting should rank it first
    }
}
