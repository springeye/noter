//! Desktop Tantivy backend (local disk index).
//!
//! # Schema
//! - `path`:  `STRING | STORED` — document primary key. Uses the non-tokenized
//!   STRING type so `delete_term` can delete/deduplicate by exact term
//!   (tokenized fields cannot be deleted precisely).
//! - `title`: `TEXT | STORED` — tokenized full-text index + stored (results need the title displayed).
//! - `body`:  `TEXT | STORED` — tokenized full-text index + stored (SnippetGenerator
//!   builds fragments from the stored field).
//!
//! # CJK tokenization (uni-gram)
//! Custom [`CjkUnigramTokenizer`] (implementing the tantivy-tokenizer-api
//! `Tokenizer` trait): consecutive CJK characters produce **single-character**
//! tokens (uni-gram); Latin text is still aggregated from consecutive
//! alphanumerics into words and lowercased; all other characters are treated
//! as separators. Indexing (the schema tokenizer of the title/body fields) and
//! the query side share the same tokenization logic.
//!
//! At single-character granularity, Chinese substring queries naturally recall:
//! a two-character query splits into one term per character, and a document
//! containing that phrase hits both terms. Uni-gram is chosen over bi-gram because:
//! recall is comparable, but bi-gram doubles the index term count, and under
//! AND semantics overlapping bi-grams (each pair of adjacent characters as a
//! term) require every cross-character-boundary term to hit, which is more fragile.
//!
//! # Multi-word query semantics (AND)
//! The query is grouped by whitespace; every token within each group must
//! (Must) hit (each token may hit either the title or the body field), and
//! groups are Must relative to each other. That is, a query like "foo bar"
//! requires all tokens of both groups to appear, with consistent behavior for
//! Chinese and Latin (Latin is tightened from OR to AND, trading recall for
//! precision that better matches note-search intuition; relevance ranking is
//! still scored by BM25).
//!
//! Note: changing index tokenization rules makes old indexes incompatible and
//! requires a rebuild (we are in the development phase; the index directory is
//! generated alongside the data directory, no migration).
//!
//! # Commit strategy
//! - Auto-commit after every [`COMMIT_EVERY_DOCS`] accumulated documents (incremental indexing).
//! - `flush()` commits explicitly.
//! - `search()` reloads the reader first so committed changes are visible;
//!   uncommitted pending documents are not searchable.

use std::path::Path;

use tantivy::collector::TopDocs;
use tantivy::query::{BooleanQuery, Occur, Query, TermQuery};
use tantivy::schema::{
    Field, IndexRecordOption, Schema, STORED, TextOptions, TextFieldIndexing, STRING, Value,
};
use tantivy::snippet::SnippetGenerator;
use tantivy::tokenizer::{TextAnalyzer, Token, TokenStream as TantivyTokenStream, Tokenizer};
use tantivy::{doc, Index, IndexReader, IndexWriter, ReloadPolicy, TantivyDocument, Term};

use crate::{SearchError, SearchHit, SearchIndex};

/// Auto-commit after this many accumulated index operations.
const COMMIT_EVERY_DOCS: usize = 64;
/// IndexWriter memory budget (50 MB, the order of magnitude of the official example default).
const WRITER_MEMORY_BUDGET: usize = 50_000_000;

pub struct TantivyIndex {
    index: Index,
    writer: IndexWriter,
    reader: IndexReader,
    schema: Schema,
    field_path: Field,
    field_title: Field,
    field_body: Field,
    /// Query tokenizer (matches the indexed fields' default tokenization so query terms are split by the same rules).
    query_analyzer: TextAnalyzer,
    /// Index operations count since the last commit.
    pending_ops: usize,
}

impl TantivyIndex {
    /// Opens (or creates) the index under `dir`.
    pub fn open(dir: &Path) -> Result<Self, SearchError> {
        let mut schema_builder = Schema::builder();
        // Attach the custom CJK uni-gram tokenizer to title/body (shared by indexing and queries).
        let text_opts = || {
            TextOptions::default()
                .set_indexing_options(
                    TextFieldIndexing::default()
                        .set_tokenizer(CJK_UNIGRAM_TOKENIZER)
                        .set_index_option(IndexRecordOption::WithFreqsAndPositions),
                )
                .set_stored()
        };
        let field_path = schema_builder.add_text_field("path", STRING | STORED);
        let field_title = schema_builder.add_text_field("title", text_opts());
        let field_body = schema_builder.add_text_field("body", text_opts());
        let schema = schema_builder.build();

        let index = if dir.join("meta.json").exists() {
            Index::open_in_dir(dir).map_err(|e| SearchError::Backend(e.to_string()))?
        } else {
            std::fs::create_dir_all(dir)?;
            Index::create_in_dir(dir, schema.clone()).map_err(|e| SearchError::Backend(e.to_string()))?
        };
        // The tokenizer must be registered whether the index is new or old, since the schema
        // references it by name; this also ensures SnippetGenerator finds it when it
        // internally fetches tokenizers from index.tokenizers().
        index
            .tokenizers()
            .register(CJK_UNIGRAM_TOKENIZER, CjkUnigramTokenizer);

        let query_analyzer = TextAnalyzer::builder(CjkUnigramTokenizer).build();
        let writer = index
            .writer(WRITER_MEMORY_BUDGET)
            .map_err(|e| SearchError::Backend(e.to_string()))?;
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()
            .map_err(|e: tantivy::TantivyError| SearchError::Backend(e.to_string()))?;

        Ok(Self {
            index,
            writer,
            reader,
            schema,
            field_path,
            field_title,
            field_body,
            query_analyzer,
            pending_ops: 0,
        })
    }

    fn maybe_commit(&mut self) -> Result<(), SearchError> {
        self.pending_ops += 1;
        if self.pending_ops >= COMMIT_EVERY_DOCS {
            self.flush_inner()?;
        }
        Ok(())
    }

    fn flush_inner(&mut self) -> Result<(), SearchError> {
        if self.pending_ops > 0 {
            self.writer
                .commit()
                .map_err(|e| SearchError::Backend(e.to_string()))?;
            self.pending_ops = 0;
        }
        Ok(())
    }

    /// Builds a title/body boolean query with per-group tokenization and AND semantics:
    /// - first split the query into groups by whitespace;
    /// - tokenize each group with the same tokenizer as the index; every token in
    ///   a group becomes `Must(Should[title-term, body-term])` (either field hitting is enough);
    /// - groups are Must relative to each other, i.e. "foo bar" requires all tokens of both groups.
    /// Compared to QueryParser, this is naturally immune to special characters in user input.
    fn build_query(&self, query: &str) -> Box<dyn Query> {
        let mut analyzer = self.query_analyzer.clone();
        let mut group_clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        for group in query.split_whitespace() {
            let mut tokens = Vec::new();
            let mut stream = analyzer.token_stream(group);
            while stream.advance() {
                tokens.push(stream.token().text.clone());
            }
            if tokens.is_empty() {
                continue;
            }
            let mut token_clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
            for t in &tokens {
                let term_title = Term::from_field_text(self.field_title, t);
                let term_body = Term::from_field_text(self.field_body, t);
                let either_field = Box::new(BooleanQuery::new(vec![
                    (Occur::Should, Box::new(TermQuery::new(term_title, IndexRecordOption::WithFreqsAndPositions)) as Box<dyn Query>),
                    (Occur::Should, Box::new(TermQuery::new(term_body, IndexRecordOption::WithFreqsAndPositions)) as Box<dyn Query>),
                ]));
                token_clauses.push((Occur::Must, either_field));
            }
            group_clauses.push((Occur::Must, Box::new(BooleanQuery::new(token_clauses))));
        }
        Box::new(BooleanQuery::new(group_clauses))
    }
}

impl SearchIndex for TantivyIndex {
    fn index_doc(&mut self, path: &str, title: &str, body: &str) -> Result<(), SearchError> {
        // Update = delete the old version by primary key + add the new one (within the same
        // commit, a deletion also applies to earlier additions in that same commit,
        // guaranteeing no duplicate results).
        self.writer.delete_term(Term::from_field_text(self.field_path, path));
        let d = doc!(
            self.field_path => path,
            self.field_title => title,
            self.field_body => body,
        );
        self.writer
            .add_document(d)
            .map_err(|e| SearchError::Backend(e.to_string()))?;
        self.maybe_commit()
    }

    fn remove_doc(&mut self, path: &str) -> Result<(), SearchError> {
        self.writer.delete_term(Term::from_field_text(self.field_path, path));
        self.maybe_commit()
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, SearchError> {
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }
        // Make sure we see the latest committed content.
        self.reader.reload().map_err(|e| SearchError::Backend(e.to_string()))?;
        let searcher = self.reader.searcher();
        let q = self.build_query(query);
        let top = searcher
            .search(&*q, &TopDocs::with_limit(limit).order_by_score())
            .map_err(|e| SearchError::Backend(e.to_string()))?;

        let mut hits = Vec::with_capacity(top.len());
        let snippet_gen = SnippetGenerator::create(&searcher, &*q, self.field_body)
            .map_err(|e| SearchError::Backend(e.to_string()))?;
        for (score, addr) in top {
            let doc: TantivyDocument = searcher
                .doc::<TantivyDocument>(addr)
                .map_err(|e| SearchError::Backend(e.to_string()))?;
            let path = doc
                .get_first(self.field_path)
                .and_then(|f| f.as_str())
                .unwrap_or_default()
                .to_string();
            let title = doc
                .get_first(self.field_title)
                .and_then(|f| f.as_str())
                .unwrap_or_default()
                .to_string();
            let snippet = snippet_gen
                .snippet_from_doc(&doc)
                .fragment()
                .trim()
                .to_string();
            hits.push(SearchHit { path, title, score, snippet });
        }
        Ok(hits)
    }

    fn flush(&mut self) -> Result<(), SearchError> {
        self.flush_inner()
    }
}

// Silence the lint on fields not directly used (the schema stays on self for future extensions).
impl TantivyIndex {
    /// Exposes the schema (for debugging/tests).
    pub fn schema(&self) -> &Schema {
        &self.schema
    }
    /// Exposes the Index (for callers building advanced queries themselves).
    pub fn index(&self) -> &Index {
        &self.index
    }
}

/// The name under which the custom tokenizer is registered in index.tokenizers() / the schema.
pub const CJK_UNIGRAM_TOKENIZER: &str = "noter_cjk_unigram";

/// Whether the char is a CJK ideograph / kana / hangul (by code point ranges; sufficient here, not exhaustive).
fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x3400..=0x4DBF          // CJK Extension A
            | 0x4E00..=0x9FFF    // CJK Unified Ideographs
            | 0xF900..=0xFAFF    // CJK Compatibility Ideographs
            | 0x20000..=0x2EBEF  // CJK Extensions B..F
            | 0x3040..=0x30FF    // Hiragana + Katakana
            | 0xAC00..=0xD7AF    // Hangul syllables
    )
}

/// CJK uni-gram tokenizer:
/// - every CJK character produces a single-character token (uni-gram, positions increase continuously);
/// - consecutive non-CJK alphanumeric characters aggregate into one word, lowercased;
/// - all other characters (punctuation, whitespace, etc.) act as separators.
///
/// Uni-gram over bi-gram: substring recall is comparable, but bi-gram doubles
/// the index term count, and under AND semantics overlapping bi-grams require
/// every cross-character-boundary term to hit, which is more fragile.
#[derive(Clone, Default)]
pub struct CjkUnigramTokenizer;

impl Tokenizer for CjkUnigramTokenizer {
    type TokenStream<'a> = VecTokenStream<'a>;

    fn token_stream<'a>(&'a mut self, text: &'a str) -> Self::TokenStream<'a> {
        VecTokenStream {
            tokens: tokenize_into(text),
            cursor: 0,
            _marker: std::marker::PhantomData,
        }
    }
}

/// A fully materialized token sequence stream (tokenization happens once; the stream only iterates).
pub struct VecTokenStream<'a> {
    tokens: Vec<Token>,
    cursor: usize,
    _marker: std::marker::PhantomData<&'a str>,
}

impl TantivyTokenStream for VecTokenStream<'_> {
    fn advance(&mut self) -> bool {
        if self.cursor < self.tokens.len() {
            self.cursor += 1;
            true
        } else {
            false
        }
    }

    fn token(&self) -> &Token {
        &self.tokens[self.cursor - 1]
    }

    fn token_mut(&mut self) -> &mut Token {
        &mut self.tokens[self.cursor - 1]
    }
}

/// Splits text into a token sequence per the uni-gram rules (with byte offsets and positions).
fn tokenize_into(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut position = 0usize;
    let mut run: Option<(usize, usize)> = None; // (start, end) byte offsets of a non-CJK alphanumeric run

    let flush_run = |tokens: &mut Vec<Token>,
                     position: &mut usize,
                     text: &str,
                     run: &mut Option<(usize, usize)>| {
        if let Some((from, to)) = run.take() {
            let mut token = Token::default();
            token.position = *position;
            *position += 1;
            token.offset_from = from;
            token.offset_to = to;
            token.text = text[from..to].to_lowercase();
            tokens.push(token);
        }
    };

    for (byte_idx, c) in text.char_indices() {
        if is_cjk(c) {
            flush_run(&mut tokens, &mut position, text, &mut run);
            let end = byte_idx + c.len_utf8();
            let mut token = Token::default();
            token.position = position;
            position += 1;
            token.offset_from = byte_idx;
            token.offset_to = end;
            token.text = c.to_string();
            tokens.push(token);
        } else if c.is_alphanumeric() {
            let end = byte_idx + c.len_utf8();
            match &mut run {
                Some((_, run_end)) => *run_end = end,
                None => run = Some((byte_idx, end)),
            }
        } else {
            flush_run(&mut tokens, &mut position, text, &mut run);
        }
    }
    flush_run(&mut tokens, &mut position, text, &mut run);
    tokens
}

#[cfg(test)]
mod tokenizer_tests {
    use super::*;

    fn tokens(text: &str) -> Vec<String> {
        let mut tok = CjkUnigramTokenizer;
        let mut out = Vec::new();
        let mut stream = tok.token_stream(text);
        while stream.advance() {
            out.push(stream.token().text.clone());
        }
        out
    }

    #[test]
    fn cjk_chars_become_unigrams() {
        assert_eq!(tokens("笔记应用").len(), 4);
        assert_eq!(tokens("笔记应用"), ["笔", "记", "应", "用"]);
    }

    #[test]
    fn latin_runs_stay_whole_and_lowercased() {
        assert_eq!(tokens("Hello World"), ["hello", "world"]);
    }

    #[test]
    fn mixed_cjk_latin_punct() {
        assert_eq!(tokens("使用Rust编写。"), ["使", "用", "rust", "编", "写"]);
    }

    #[test]
    fn offsets_are_byte_accurate() {
        let text = "笔记abc";
        let mut tok = CjkUnigramTokenizer;
        let mut stream = tok.token_stream(text);
        let mut got = Vec::new();
        while stream.advance() {
            let t = stream.token();
            got.push((t.offset_from, t.offset_to, t.text.clone()));
        }
        // 0..3, 3..6, 6..9 (each CJK char is 3 bytes)
        assert_eq!(got, [(0, 3, "笔".to_string()), (3, 6, "记".to_string()), (6, 9, "abc".to_string())]);
    }
}
