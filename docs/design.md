# noter Design Consensus

## Positioning

A notes + Todo app built on anomalyco/rune (a Rust UI framework with in-house GPU rendering + Taffy layout), with one Rust codebase covering desktop (Windows/macOS/Linux) and Web (wasm32 + WebGPU, CPU-render fallback for older browsers). Project codename: noter.

## Data Model

- Plain Markdown files; the directory structure is the multi-level folder tree
- Todo = Markdown task checkboxes (`- [ ]` / `- [x]`), with a vault-wide aggregated view (comrak task-list AST)
- Delete = soft delete into the `.trash/` directory, auto-purged after 30 days

## Sync (In-house Server API, no WebDAV/S3)

- Protocol: file-level snapshot comparison + a server-persisted hash metadata index (PostgreSQL); requests only carry the change list
- Realtime: SSE pushes change signals that trigger client-side comparison pulls; content is never pushed
- Triggers: debounced auto-upload on edit + SSE signal + forced sync on startup/window focus + manual button
- Conflicts: keep both versions as `xxx.conflict.md` for the user to resolve manually; never lose data
- Offline: desktop keeps a local file copy; Web achieves file-copy-level offline via IndexedDB
- Storage backend trait: three implementations — local disk / in-memory / IndexedDB — with the sync engine reused on both ends

## Server

- Rust (Axum + PostgreSQL + sqlx); two delivery forms: official hosting and self-hosting via Docker Compose
- Accounts: email + password (argon2), JWT; Web uses httpOnly+SameSite cookies, desktop uses the keyring crate to access the OS credential store
- Storage: files live on the server's disk; PG stores only accounts + metadata (path/hash/mtime/size)
- The sync engine is a standalone crate shared by client and server for comparison/conflict logic

## AI Features (M1)

- Inline: rewrite/continue/summarize/translate on selection + slash commands; sidebar chat (quoting the current note / vault-wide retrieval context)
- Providers: BYOK multi-provider (OpenAI-compatible protocol + Anthropic + local Ollama), keys stored in the OS credential store; official hosted proxy in M2
- ACP (Agent Client Protocol): noter acts as a host integrating external AI agents — advanced capability

## Plugin System (M2)

- WASM sandbox (wasmtime/extism); M1 only reserves command/panel extension points
- Restricted capability model: declarative permission list in the manifest; UI extension points + content read/write + event subscription; all network access goes through the host proxy
- Theme plugins are one of the standard plugin types (see Theming)

## Theming

- Theme = a bundle of design tokens; all UI consumes semantic tokens, hardcoded colors are forbidden (implement this from day one of M1)
- Built-in in M1: light / dark / follow system
- M2 theme plugins: a WASM plugin declares a token override table (no code logic), must pass accessibility validation (contrast 4.5:1, etc.)
- Note: Rune has no browser CSS; the token table is a Rust/WASM-side data structure — the CSS variables in the HTML prototypes are only an equivalent expression for the design phase

## Technology Choices

| Layer | Choice |
|---|---|
| UI | Rune + rune-kit, platform-default renderer (Metal/wgpu/WebGPU) |
| Markdown parsing | comrak (GFM compatible) |
| Editor | Source + preview split pane (switchable to single pane); WYSIWYG in M2 |
| Full-text search | Client-side local Tantivy index (searchable offline, incrementally rebuilt after sync), included in M1 |
| Networking | reqwest + reqwest-eventsource; Web via a wasm compatibility layer |
| Serialization | serde / serde_json; file hashing with blake3 |

## Settings Page (full set of eight groups in M1)

Appearance / Editor / Sync / Account / AI / Plugins (placeholder) / Shortcuts / About

## UI Design Assets

- `design-system/noter/MASTER.md` — design spec (Minimalism & Swiss, warm ink #78716C + amber #D97706, Inter, three-column App Shell, density step 7)
- Design mockups `workspace.html`, `todos.html`, `login.html` — interactive HTML prototypes (review-approved)

## M1 Boundary Summary

- **M1** = multi-level folders + Markdown editor (split pane) + Todo aggregation + accounts + in-house sync API (incl. SSE + full-text search + AI inline/chat + full settings) + desktop/Web
- **M2** = iOS/Android, WYSIWYG, plugin system (WASM + theme plugins), official hosted AI proxy, realtime collaboration, change-cursor protocol, OAuth/magic links, enhanced Web offline

## Risks That Must Be Validated Before Implementation

- Maturity of Rune's wasm/WebGPU target (prerequisite of the Web route; the rendering smoke test is the first thing to do)
- Risk of early Rune API changes
- Version and wasm compatibility of each crate (comrak/Tantivy/keyring/reqwest-eventsource/blake3) not yet verified
