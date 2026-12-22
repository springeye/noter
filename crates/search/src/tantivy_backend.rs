//! 桌面 Tantivy 后端（本地磁盘索引）。
//!
//! # Schema
//! - `path`:  `STRING | STORED` —— 文档主键。用不分词的 STRING 以便
//!   `delete_term` 按精确 term 删除/去重（分词字段无法精确删）。
//! - `title`: `TEXT | STORED` —— 分词全文索引 + 存储（结果需展示标题）。
//! - `body`:  `TEXT | STORED` —— 分词全文索引 + 存储（SnippetGenerator
//!   从存储字段生成片段）。
//!
//! # 中文分词（CJK uni-gram）
//! 自定义 [`CjkUnigramTokenizer`]（tantivy-tokenizer-api `Tokenizer` trait）：
//! 连续 CJK 字符按**单字**产出 token（uni-gram）；西文仍按连续字母数字
//! 聚合成词并小写化；其余字符视为分隔符。索引（title/body 字段的
//! schema tokenizer）与查询侧共用同一套分词逻辑。
//!
//! 单字粒度下，中文子串查询天然可召回：查询「笔记」切为 `笔`+`记`
//! 两个 term，文档含「笔记」则两 term 均命中。选 uni-gram 而非 bi-gram：
//! 召回相当但 bi-gram 索引 term 数翻倍，且 AND 语义下重叠 bi-gram
//! （公园+园散+散步）要求跨字边界 term 全命中，更脆弱。
//!
//! # 查询多词语义（AND）
//! 查询按空白分组；每组内所有 token 必须（Must）命中（每个 token 在
//! title 或 body 任一字段命中即可），组与组之间也是 Must。即「会议 记录」
//! 要求两组 token 全部出现，中英文行为一致（西文从 OR 收紧为 AND，
//! 换来更符合笔记搜索直觉的精确率；相关性排序仍由 BM25 打分）。
//!
//! 注意：索引分词规则变更后旧索引不兼容，需重建索引（当前处于开发期，
//! 索引目录随数据目录生成，不做迁移）。
//!
//! # Commit 策略
//! - 每累计 [`COMMIT_EVERY_DOCS`] 个文档自动 commit（增量索引）。
//! - `flush()` 显式 commit。
//! - `search()` 前 reload reader，保证已 commit 的变更可见；未 commit 的
//!   挂起文档不可搜。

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

/// 每累积多少个索引操作后自动 commit。
const COMMIT_EVERY_DOCS: usize = 64;
/// IndexWriter 内存预算（50 MB，官方示例默认量级）。
const WRITER_MEMORY_BUDGET: usize = 50_000_000;

pub struct TantivyIndex {
    index: Index,
    writer: IndexWriter,
    reader: IndexReader,
    schema: Schema,
    field_path: Field,
    field_title: Field,
    field_body: Field,
    /// 查询分词器（与索引字段默认分词一致，保证查询项按同样规则切分）。
    query_analyzer: TextAnalyzer,
    /// 自上次 commit 以来的索引操作计数。
    pending_ops: usize,
}

impl TantivyIndex {
    /// 打开（或创建）`dir` 下的索引。
    pub fn open(dir: &Path) -> Result<Self, SearchError> {
        let mut schema_builder = Schema::builder();
        // title/body 都挂自定义 CJK uni-gram 分词器（索引与查询共用）。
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
        // 无论新旧索引都必须注册分词器，schema 中按名字引用；同时保证
        // SnippetGenerator 内部从 index.tokenizers() 取分词器时能取到。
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

    /// 查询分组分词 + AND 语义构造 title/body 布尔查询：
    /// - 先按空白把查询切组；
    /// - 每组用与索引相同的分词器切 token，组内每个 token 构造
    ///   `Must(Should[title-term, body-term])`（任一字段命中即可）；
    /// - 组与组之间 Must，即「会议 记录」要求两组 token 全部出现。
    /// 相比 QueryParser，这样对用户输入中的特殊字符天然免疫。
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
        // 更新 = 按主键删旧 + 加新（同一 commit 内删除对先前同 commit 添加也生效，
        // 保证不产生重复结果）。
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
        // 保证看到最新已提交内容。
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

// 抑制未直接使用字段的 lint（schema 保留在 self 上供后续扩展）。
impl TantivyIndex {
    /// 暴露 schema（调试/测试用）。
    pub fn schema(&self) -> &Schema {
        &self.schema
    }
    /// 暴露 Index（供调用方自建高级查询）。
    pub fn index(&self) -> &Index {
        &self.index
    }
}

/// 自定义分词器在 index.tokenizers() / schema 中注册的名字。
pub const CJK_UNIGRAM_TOKENIZER: &str = "noter_cjk_unigram";

/// 判断是否 CJK 表意文字/假名/谚文（按码点范围，够用即可，不追求完备）。
fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x3400..=0x4DBF          // CJK 扩展 A
            | 0x4E00..=0x9FFF    // CJK 基本
            | 0xF900..=0xFAFF    // CJK 兼容表意
            | 0x20000..=0x2EBEF  // CJK 扩展 B..F
            | 0x3040..=0x30FF    // 平假名 + 片假名
            | 0xAC00..=0xD7AF    // 谚文音节
    )
}

/// CJK uni-gram 分词器：
/// - 每个 CJK 字符产出单字 token（uni-gram，位置连续递增）；
/// - 非 CJK 的连续字母数字字符聚合为一个词并小写化；
/// - 其余字符（标点、空白等）视为分隔符。
///
/// 选 uni-gram 而非 bi-gram：子串召回能力相当，但 bi-gram 索引 term
/// 数量翻倍，且 AND 语义下重叠 bi-gram 要求跨字边界 term 全命中，更脆弱。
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

/// 物化好的 token 序列流（分词一次性完成，流只做迭代）。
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

/// 把文本按 uni-gram 规则切成 token 序列（含字节偏移与位置）。
fn tokenize_into(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut position = 0usize;
    let mut run: Option<(usize, usize)> = None; // 非 CJK 字母数字 run 的 (起始, 结束) 字节偏移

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
        // 0..3 笔, 3..6 记, 6..9 abc（每汉字 3 字节）
        assert_eq!(got, [(0, 3, "笔".to_string()), (3, 6, "记".to_string()), (6, 9, "abc".to_string())]);
    }
}
