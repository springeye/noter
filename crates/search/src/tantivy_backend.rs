//! 桌面 Tantivy 后端（本地磁盘索引）。
//!
//! # Schema
//! - `path`:  `STRING | STORED` —— 文档主键。用不分词的 STRING 以便
//!   `delete_term` 按精确 term 删除/去重（分词字段无法精确删）。
//! - `title`: `TEXT | STORED` —— 分词全文索引 + 存储（结果需展示标题）。
//! - `body`:  `TEXT | STORED` —— 分词全文索引 + 存储（SnippetGenerator
//!   从存储字段生成片段）。
//!
//! # 中文分词限制
//! 使用 tantivy 默认 `SimpleTokenizer`：连续 CJK 字符被视为一个 token，
//! 不按字/uni-gram 切分。中文子串查询不受支持，仅整段词形匹配可命中。
//! 引入按字分词或 uni-gram tokenizer（tantivy-tokenizer-api 自定义
//! Tokenizer）属后续优化。
//!
//! # Commit 策略
//! - 每累计 [`COMMIT_EVERY_DOCS`] 个文档自动 commit（增量索引）。
//! - `flush()` 显式 commit。
//! - `search()` 前 reload reader，保证已 commit 的变更可见；未 commit 的
//!   挂起文档不可搜。

use std::path::Path;

use tantivy::collector::TopDocs;
use tantivy::query::{BooleanQuery, Query, TermQuery};
use tantivy::schema::{Field, IndexRecordOption, Schema, STORED, STRING, TEXT, Value};
use tantivy::snippet::SnippetGenerator;
use tantivy::tokenizer::TextAnalyzer;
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
        let field_path = schema_builder.add_text_field("path", STRING | STORED);
        let field_title = schema_builder.add_text_field("title", TEXT | STORED);
        let field_body = schema_builder.add_text_field("body", TEXT | STORED);
        let schema = schema_builder.build();

        let index = if dir.join("meta.json").exists() {
            Index::open_in_dir(dir).map_err(|e| SearchError::Backend(e.to_string()))?
        } else {
            std::fs::create_dir_all(dir)?;
            Index::create_in_dir(dir, schema.clone()).map_err(|e| SearchError::Backend(e.to_string()))?
        };

        let query_analyzer = index.tokenizer_for_field(field_body).map_err(|e| SearchError::Backend(e.to_string()))?;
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

    /// 用与字段相同的分词器把查询切成 term，构造 title/body 上的 OR 布尔查询。
    /// 相比 QueryParser，这样对用户输入中的特殊字符天然免疫。
    fn build_query(&self, query: &str) -> Box<dyn Query> {
        let mut tokens = Vec::new();
        // TextAnalyzer::token_stream 需要 &mut self，这里 clone 一份本地使用。
        let mut analyzer = self.query_analyzer.clone();
        let mut stream = analyzer.token_stream(query);
        while stream.advance() {
            tokens.push(stream.token().text.clone());
        }
        let mut clauses: Vec<(tantivy::query::Occur, Box<dyn Query>)> = Vec::new();
        for t in &tokens {
            let term_title = Term::from_field_text(self.field_title, t);
            let term_body = Term::from_field_text(self.field_body, t);
            clauses.push((
                tantivy::query::Occur::Should,
                Box::new(TermQuery::new(term_title, IndexRecordOption::WithFreqsAndPositions)),
            ));
            clauses.push((
                tantivy::query::Occur::Should,
                Box::new(TermQuery::new(term_body, IndexRecordOption::WithFreqsAndPositions)),
            ));
        }
        Box::new(BooleanQuery::new(clauses))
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
