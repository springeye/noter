# noter

[![CI](https://github.com/springeye/noter/actions/workflows/ci.yml/badge.svg)](https://github.com/springeye/noter/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT_OR_Apache--2.0-blue.svg)](#license)
[![Rust](https://img.shields.io/badge/rust-stable-orange.svg)](https://www.rust-lang.org)
![Platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Web-lightgrey.svg)

Notes + todos, stored as plain Markdown files, with self-hosted sync. Built on
[Rune](https://github.com/anomalyco/rune) (Rust GPU UI) — one codebase for
desktop (Windows/macOS/Linux) and Web (wasm32 + WebGPU). See `docs/design.md`
for the design consensus and `docs/adr/` for architecture decisions.

## Screenshots

| Workspace (light) | Workspace (dark) |
|---|---|
| ![Workspace — light theme, split editor/preview](docs/screenshots/workspace.png) | ![Workspace — dark theme, split editor/preview](docs/screenshots/workspace-dark.png) |

| Todos | Login |
|---|---|
| ![All-notes todo aggregation view](docs/screenshots/todos.png) | ![Login with self-hosted server address](docs/screenshots/login.png) |

## Features

- **Nested folders** — multi-level directory tree with per-folder counts, search, and trash (restore / permanent delete).
- **Markdown editing + preview** — split-pane editor with live-rendered preview (task-list checkboxes, tables, code blocks).
- **Todo aggregation** — every `- [ ]` task across all notes is collected into a single view, grouped by source file, with completion counts.
- **Accounts** — email + password registration and login (argon2 hashing, JWT sessions).
- **Self-hosted sync API** — custom push/pull sync protocol over HTTP with **SSE** live-change notifications; run your own server, your data stays yours (plain files on server disk).
- **Conflict safety** — conflicting edits are never merged or lost: both versions are kept side by side (`note.md` + `note.conflict.md`).
- **Full-text search** — search note titles, paths and content, in English and Chinese.
- **BYOK AI abstraction** — bring-your-own-key AI assistant layer; the provider is pluggable and your key never leaves your config.
- **Offline-first** — desktop apps work fully offline against local files; the Web build persists in IndexedDB.
- **Cross-platform roadmap** — one Rust codebase targeting Windows, macOS, Linux and Web (wasm32 + WebGPU); mobile via Rune targets is on the roadmap.

## Quick Start

### From a release

Download the latest prebuilt binary for your operating system from the
[Releases](https://github.com/springeye/noter/releases) page, then point the
app at your own sync server (or run one — see below).

### From source

Prerequisites: **Rust stable** and **PostgreSQL** (for the sync server).

```pwsh
# 1. Clone
git clone https://github.com/springeye/noter
cd noter

# 2. Start PostgreSQL (docker compose alternative: docker-compose.yml)
docker run -d --name noter-pg -p 127.0.0.1:15432:5432 `
  -e POSTGRES_USER=noter -e POSTGRES_PASSWORD=noter -e POSTGRES_DB=noter `
  postgres:16-alpine

# 3. Run the sync server
$env:NOTER_DATABASE_URL='postgres://noter:noter@127.0.0.1:15432/noter'
cargo run -p noter-server    # health check: curl http://127.0.0.1:18080/healthz

# 4. Run the desktop app (new terminal)
cargo run -p noter-app
```

For the Web (wasm32) build, see the [Web build](#web-wasm32-build-for-the-app)
section below.

## Workspace layout

| Crate | Role |
|---|---|
| `crates/app` | Rune UI app shell (three-pane App Shell placeholder). Builds for desktop (`main.rs` bin) and wasm32 (`cdylib` + `wasm-bindgen` start). |
| `crates/storage` | `StorageBackend` async trait (list/read/write/delete/stat) + in-memory implementation. Desktop uses a disk backend later; web gets IndexedDB; both behind the same trait. |
| `crates/sync-engine` | Pure snapshot comparison core shared by clients and server: `FileSnapshot` (path + blake3 hash + mtime), `diff()` producing PushNew / PullNew / Conflict. No I/O. |
| `crates/server` | Axum server: accounts (argon2 + JWT), file sync API (push/pull/SSE), disk content store + PostgreSQL metadata index. See "Server" section below. |

Dependency flow: `server` will embed `sync-engine`; `app` uses `storage` +
`sync-engine`; none of the logic crates depend on Rune, so both UI targets and
the server reuse them.

## Server (crates/server)

Rust (Axum + PostgreSQL + sqlx). File contents live on server disk under
`data/<user_id>/<path>`; PostgreSQL holds accounts + per-file metadata
(path / blake3 hash / size / deleted flag). Snapshot comparison reuses the
pure `noter-sync-engine::diff` core. Schema is created idempotently at startup
(`CREATE TABLE IF NOT EXISTS`).

### Start PostgreSQL (docker)

```pwsh
docker run -d --name noter-pg -p 127.0.0.1:15432:5432 `
  -e POSTGRES_USER=noter -e POSTGRES_PASSWORD=noter -e POSTGRES_DB=noter `
  postgres:16-alpine
# later: docker start noter-pg
```

### Environment variables

All variables in one place. `Where read` says which binary parses it and when.

| Variable | Default | Where read | Purpose |
|---|---|---|---|
| `NOTER_DATABASE_URL` | `postgres://noter:noter@127.0.0.1:15432/noter` | server startup (`run()`) | PostgreSQL connection string; server exits with a clear error if unreachable |
| `NOTER_JWT_SECRET` | `noter-dev-secret-change-me` | server startup (`run()`) | JWT HS256 signing secret — set a real one in production |
| `NOTER_DATA_DIR` | `data` | server startup (`run()`) | Root directory for uploaded file contents |
| `NOTER_ADDR` | `127.0.0.1:18080` | server startup (`run()`) | Listen address |
| `NOTER_MAX_FILE_SIZE` | `5242880` (5 MB) | server startup (`AppState::new`) | Max accepted file size per push entry in bytes; larger files are rejected with `ok:false` + reason |
| `NOTER_RATE_LIMIT` | `60` | server startup (`AppState::new`) | Max push requests per user per 60s fixed window; excess requests get `429 {error}` |
| `NOTER_CORS_ORIGINS` | unset | server startup (`run()`) | CORS origin policy for cross-origin Web clients — see "CORS" below |
| `DATABASE_URL` | — | `#[sqlx::test]` (tests only) | Base connection string for the throwaway per-test databases; the server itself never reads it |

`.env` mirrors the `NOTER_*` vars for local dev (gitignored). The server does
NOT load `.env` itself; set the vars in the environment or pass them inline.

#### CORS（Web 端跨域调用）

wasm/Web 客户端经浏览器跨域访问 API 时需配置 CORS，通过环境变量
`NOTER_CORS_ORIGINS` 控制：

| 取值 | 行为 |
|---|---|
| 未设置 | 开发默认：允许所有 origin（启动时输出 WARNING） |
| 空字符串 | 完全关闭 CORS 头 |
| 逗号分隔列表 | 仅允许列出的 origin，如 `"http://localhost:8080,https://noter.example.com"` |

允许请求头：`Authorization`、`Content-Type`；允许方法：`GET`、`POST`、`OPTIONS`。
生产环境务必显式设置 origin 列表。

### Run

```pwsh
$env:NOTER_DATABASE_URL='postgres://noter:noter@127.0.0.1:15432/noter'
cargo run -p noter-server          # then: curl http://127.0.0.1:18080/healthz
```

### Tests

Integration tests need the noter-pg container running. `#[sqlx::test]` creates
one throwaway database per test against `DATABASE_URL` and drops it after.

```pwsh
$env:DATABASE_URL='postgres://noter:noter@127.0.0.1:15432/noter'
cargo test -p noter-server
```

### API 一览（iteration 2 wire contract）

所有错误响应统一为 `{ "error": "..." }`；受保护端点要求
`Authorization: Bearer <token>` 头。`hash` 均为 blake3 hex（小写），
`content_base64` 为标准 base64。

| 端点 | 请求 | 成功响应 | 失败 |
|---|---|---|---|
| `GET /healthz` | — | `200` `"ok"` | — |
| `POST /api/auth/register` | `{email, password}`（密码≥8位） | `201 {id, email}` | `400 {error}` 邮箱格式/密码过短；`409 {error}` 邮箱已注册 |
| `POST /api/auth/login` | `{email, password}` | `200 {token}`（JWT HS256，7天有效） | `401 {error}` |
| `GET /api/auth/me` | Bearer | `200 {id, email}` | `401 {error}` |
| `POST /api/sync/push` | Bearer + 变更清单数组 `[{path, hash, size, content_base64, deleted}]` | `200 [{path, ok, reason?}]`（reason 仅在 `ok:false` 时出现） | `401 {error}`；超出限流 `429 {error}`；服务端故障 `500 {error}` |
| `POST /api/sync/pull` | Bearer + `{snapshots: [{path, hash}]}` | `200 {to_pull: [{path, hash, size, content_base64}], to_delete: [path], conflicts: [path]}` | 同上 |
| `GET /api/sync/sse` | Bearer | `200` `text/event-stream`，每个 push 落库后广播一条 `event: changed`（内容仅信号，不补发） | `401 {error}` |

行为细节：

- **push**：逐条校验路径安全（拒绝绝对路径/`..`）、blake3 哈希与 size 一致后写盘
  并更新 `file_meta`，单条失败不影响其它条目（返回 `ok:false` + reason）。
  `deleted: true` 时无需 `content_base64`，删除磁盘文件并标记元数据。
  另有两道服务端限制：单文件超过 `NOTER_MAX_FILE_SIZE`（默认 5 MB）按
  `ok:false` 拒绝该条目；每用户每 60 秒固定窗口最多 `NOTER_RATE_LIMIT`
  （默认 60）次 push 请求，超限整个请求返回 `429 {error}`。
- **pull**：以空 base 调用 sync-engine `diff`——服务器独有 → `to_pull`（带内容）；
  两侧 hash 不同 → `conflicts`。冲突语义见 `docs/adr/ADR-0002`：
  `conflicts` 中的路径**同时**出现在 `to_pull`（带服务器版本内容），
  客户端据此把服务器版本物化为 `xxx.conflict.md`（本地版本保留原名），
  两版并存，绝不丢数据。
  客户端独有路径不返回（客户端自行 push）。
- **SSE**：内容只有信号；断线重连不补发，客户端全量 pull 比对即可。

### Tables

- `users(id BIGSERIAL PK, email TEXT UNIQUE NOT NULL, password_hash TEXT NOT NULL, created_at BIGINT NOT NULL)`
- `file_meta(id BIGSERIAL PK, user_id BIGINT NOT NULL REFERENCES users(id), path TEXT NOT NULL, hash TEXT NOT NULL, size BIGINT NOT NULL, deleted BOOLEAN NOT NULL DEFAULT FALSE, updated_at BIGINT NOT NULL, UNIQUE(user_id, path))`

## Rune dependency style

`rune` is a **local path dependency** (`path = ".verify/rune/crates/rune"`),
pinned to the verified shallow clone (commit `02cee232`, see
`.verify/VERDICT.md`). Chosen over a git dependency because:

- iteration is offline and instant (no re-fetch, no proxy needed for builds);
- the skeleton is validated against exactly the commit that passed the
  wasm/WebGPU rendering verdict.

When Rune ships a stable release, switch the workspace dependency to the git
rev — only `crates/app` consumes it.

## Commands

```pwsh
cargo check --workspace                     # desktop gate (all crates)
cargo test -p noter-storage -p noter-sync-engine
cargo run -p noter-server                   # then: curl http://127.0.0.1:18080/healthz
```

### Web (wasm32) build for the app

Requires `wasm32-unknown-unknown` (installed) + `wasm-bindgen-cli 0.2.130`
(matching the wasm-bindgen crate version resolved from rune; 0.2.129 was
replaced — the build script errors on mismatch). Use **Git Bash explicitly**
(`bash` resolves to WSL on this machine — known pitfall) and set the proxy
inside bash for cargo git fetches:

```pwsh
& "C:\Program Files\Git\bin\bash.exe" -lc 'export HTTP_PROXY=http://127.0.0.1:7897 HTTPS_PROXY=http://127.0.0.1:7897; scripts/web-build.sh noter-app --out target/web'
```

The official `scripts/web-build.sh` lives in the rune checkout
(`.verify/rune/scripts/web-build.sh`) and must be invoked from there (it loads
sibling helper `.mjs`/`.py` files) with this workspace as the working
directory. It locates the workspace via `cargo metadata`, so this works:

```pwsh
& "C:\Program Files\Git\bin\bash.exe" -lc 'export HTTP_PROXY=http://127.0.0.1:7897 HTTPS_PROXY=http://127.0.0.1:7897; cd /c/Users/cbuhacox/Desktop/workspaces/noter; /c/Users/cbuhacox/Desktop/workspaces/noter/.verify/rune/scripts/web-build.sh noter-app --out target/web'
```

```pwsh
cargo check -p noter-app --target wasm32-unknown-unknown
```

## Parallel build config

Both effective cargo config files (`C:/Users/develop/.cargo/config.toml` and
`$env:CARGO_HOME/config.toml`) set `[build] jobs = 24` (logical cores).
Workspace profiles set `codegen-units = 16` (dev and release) to keep
compilation parallel. sccache is not installed; installing it would further
speed up cold incremental builds.

## License

Dual-licensed under either of MIT or Apache-2.0 at your option — see [LICENSE](LICENSE).
