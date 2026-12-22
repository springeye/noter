# ADR-0003: Plain Markdown Files as the Data Carrier

Status: Accepted · Date: 2026-12-22

## Background

noter is a notes + Todo app. The data carrier could be a dedicated database, a homegrown rich format, or plain files. noter's positioning (local-first, offline-capable, user owns the data, no lock-in) demands that users can read and write their data with any editor even without noter, and that Todo needs no separate task database.

## Decision

- **Plain Markdown files** are the sole data carrier — no homegrown format, no database wrapper.
- **The directory structure is the notes' multi-level folder tree**: nested folders map directly to hierarchy, with no extra index file as the structural source of truth (index/search are derivatives and can be rebuilt).
- **Todo = Markdown task checkboxes** (`- [ ]` / `- [x]`), parsed with comrak (GFM task-list AST); the vault-wide aggregated view is derived by scanning, and Todo has no independent storage.
- **Delete = soft delete**: move into the `.trash/` directory, auto-purged after 30 days; the sync protocol treats `.trash/` as a regular directory (see ADR-0002).

## Consequences

- Data is fully portable and can be managed with any editor/git; accidental deletions have a 30-day buffer.
- Todo aggregation, full-text search (Tantivy), and the like are derivative indexes over files; a consistency window where "the index lags behind the files" must be handled (incremental rebuild after sync).
- File-level source of truth naturally converges the sync protocol onto file-level snapshot comparison (ADR-0002).
- Rich content beyond Markdown (e.g. table layouts, custom blocks) is constrained by GFM; when extension is needed, prefer standard GFM/common dialects rather than homegrown syntax.
- Files in `.trash/` are excluded from Todo aggregation and full-text search results (the exclusion rule must be implemented explicitly).

## Alternatives

- **SQLite/embedded database**: strong queries, but the data becomes format-locked, contradicting the portability positioning.
- **Homegrown JSON/rich format**: same problem, plus no third-party editor can read or write it directly.
- **A separate Todo service/table**: splits Todo from notes, and the dual source of truth adds sync complexity.
