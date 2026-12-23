# noter

[![CI](https://github.com/springeye/noter/actions/workflows/ci.yml/badge.svg)](https://github.com/springeye/noter/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT_OR_Apache--2.0-blue.svg)](#license)
[![Rust](https://img.shields.io/badge/rust-stable-orange.svg)](https://www.rust-lang.org)
![Platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Web-lightgrey.svg)

Notes + todos, stored as plain Markdown files, with self-hosted sync — fully
free and open source, no paid tiers, no feature gates. Built on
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
- **Markdown editing + preview** — split-pane editor with live-rendered preview (task-list checkboxes, tables, code blocks) and a formatting toolbar (headings, bold/italic/strike, code, lists, links, tables).
- **Todo aggregation** — every `- [ ]` task across all notes is collected into a single view, grouped by source file, with completion counts.
- **Theming** — light/dark theme packs plus a user-selectable accent color (8 presets), applied app-wide.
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
| `NOTER_LOCK_TTL` | `30` | server startup (`AppState::new`) | Edit-session lock heartbeat TTL in seconds; a lock with no heartbeat for this long is treated as expired (lazy checks on acquire/heartbeat/release/push/active) |
| `NOTER_AI_PROVIDER` | unset | server startup (`AppState::new`) | Hosted AI upstream protocol: `openai` (OpenAI-compatible), `anthropic`, or `ollama`. Unset (or missing model) disables `/api/ai/chat` with `501 {error: "hosted ai not configured"}` |
| `NOTER_AI_BASE_URL` | provider default | server startup (`AppState::new`) | Hosted AI upstream endpoint override (e.g. `https://api.deepseek.com/v1`) |
| `NOTER_AI_MODEL` | unset | server startup (`AppState::new`) | Model name as known to the upstream provider (required together with `NOTER_AI_PROVIDER`) |
| `NOTER_AI_API_KEY` | unset | server startup (`AppState::new`) | API key of the official instance's upstream account (server-side only, never sent to clients); not needed for `ollama` |
| `NOTER_AI_RATE_LIMIT` | `10` | server startup (`AppState::new`) | Max AI requests per user per 60s fixed window; excess requests get `429 {error}` |
| `NOTER_AI_MAX_TOKENS` | `1024` | server startup (`AppState::new`) | Hard cap for a request's `max_tokens` (and the default when omitted); larger values are clamped |
| `NOTER_CORS_ORIGINS` | unset | server startup (`run()`) | CORS origin policy for cross-origin Web clients — see "CORS" below |
| `NOTER_GITHUB_CLIENT_ID` | unset | server startup (`AppState::new`) | GitHub OAuth app client id; all three `NOTER_GITHUB_*` vars must be set or `/api/auth/github` returns `501 {error: "github oauth not configured"}` |
| `NOTER_GITHUB_SECRET` | unset | server startup (`AppState::new`) | GitHub OAuth app client secret |
| `NOTER_GITHUB_REDIRECT_URL` | unset | server startup (`AppState::new`) | Frontend URL GitHub redirects back to; also the base of the post-login redirect (`<url>#token=<jwt>`) |
| `DATABASE_URL` | — | `#[sqlx::test]` (tests only) | Base connection string for the throwaway per-test databases; the server itself never reads it |

`.env` mirrors the `NOTER_*` vars for local dev (gitignored). The server does
NOT load `.env` itself; set the vars in the environment or pass them inline.

#### CORS (cross-origin Web clients)

When a wasm/Web client calls the API from the browser across origins, CORS
must be configured via the `NOTER_CORS_ORIGINS` environment variable:

| Value | Behavior |
|---|---|
| unset | Development default: all origins allowed (a WARNING is logged at startup) |
| empty string | CORS headers fully disabled |
| comma-separated list | Only the listed origins are allowed, e.g. `"http://localhost:8080,https://noter.example.com"` |

Allowed request headers: `Authorization`, `Content-Type`. Allowed methods:
`GET`, `POST`, `OPTIONS`. Always set an explicit origin list in production.

### Self-hosted deployment (Docker Compose)

Three steps with `sh`:

```sh
# 1. Create a .env file next to docker-compose.yml:
#      POSTGRES_PASSWORD=<strong-password>
#      NOTER_JWT_SECRET=<random-64-hex>      # e.g. openssl rand -hex 32
#      NOTER_CORS_ORIGINS=https://noter.example.com
#
# 2. Build and start:
docker compose up -d --build

# 3. Health check:
curl http://127.0.0.1:18080/healthz
```

The `NOTER_*` variables are the same ones listed in the environment-variable
table above; Docker Compose passes them in via `.env` (note: the server itself
still does not read `.env` — compose injects them into the container). The
`POSTGRES_PASSWORD` variable is used only by `docker-compose.yml` to provision
PostgreSQL. For backups, upgrades, and reverse-proxy TLS termination, see
`docs/deploy.md`.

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

### API overview (iteration 2 wire contract)

All error responses share the uniform body `{ "error": "..." }`; protected
endpoints require an `Authorization: Bearer <token>` header. All `hash`
values are lowercase blake3 hex; `content_base64` is standard base64.

| Endpoint | Request | Success response | Failure |
|---|---|---|---|
| `GET /healthz` | — | `200` `"ok"` | — |
| `POST /api/auth/register` | `{email, password}` (password ≥ 8 chars) | `201 {id, email}` | `400 {error}` invalid email / password too short; `409 {error}` email already registered |
| `POST /api/auth/login` | `{email, password}` | `200 {token}` (JWT HS256, valid 7 days) | `401 {error}` |
| `GET /api/auth/me` | Bearer | `200 {id, email}` | `401 {error}` |
| `GET /api/auth/github` | — | `302` to GitHub authorize page (requires the three `NOTER_GITHUB_*` vars) | `501 {error}` when OAuth is not configured |
| `GET /api/auth/github/callback?code=...` | — | `302` to `<NOTER_GITHUB_REDIRECT_URL>#token=<jwt>`; frontend reads the token from the URL fragment | `400 {error}` bad GitHub exchange / no usable email; `501 {error}` not configured |
| `POST /api/sync/push` | Bearer + array of changes `[{path, hash, size, content_base64, deleted, session_id?}]` (`session_id` optional: the editing-session id used to claim an edit-session lock) | `200 [{path, ok, reason?}]` (`reason` present only when `ok:false`) | `401 {error}`; over rate limit `429 {error}`; server fault `500 {error}` |
| `POST /api/sync/pull` | Bearer + `{snapshots: [{path, hash}]}` | `200 {to_pull: [{path, hash, size, content_base64}], to_delete: [path], conflicts: [path]}` | same as above |
| `GET /api/sync/sse` | Bearer | `200` `text/event-stream`; one `event: changed` is broadcast after each push is persisted, and one `event: lock_changed` (JSON `{change, path, holder_email}`; `change`: `acquired`/`released`/`expired`) per lock acquire/release/expiry (signal-only payloads, no replay) | `401 {error}` |
| `POST /api/ai/chat` | Bearer + `{messages: [{role, content}], max_tokens?, temperature?, stream?}` (`role`: `system`/`user`/`assistant`) | `200 {content}` — forwarded via the hosted provider account (`NOTER_AI_*`) | `400 {error}` empty messages or `stream: true`; `401 {error}`; `429 {error}` over `NOTER_AI_RATE_LIMIT`; `501 {error: "hosted ai not configured"}` when `NOTER_AI_PROVIDER`/`NOTER_AI_MODEL` are unset; upstream errors are passed through with the upstream status (wrapped as `upstream ai error: ...`) |
| `POST /api/locks/acquire` | Bearer + `{path, session_id?}` | `200 {path, holder_email}` (also the renewal path when the caller already holds the lock via the same `session_id`; refreshes the heartbeat) | `400 {error}` invalid path; `409 {error, holder_email}` a live lock is held by another editing session; `401 {error}` |
| `POST /api/locks/heartbeat` | Bearer + `{path, session_id?}` | `200 {path}` | `400 {error}` invalid path; `409 {error, holder_email?}` no live lock held by this session (expired or foreign lock); `401 {error}` |
| `POST /api/locks/release` | Bearer + `{path, session_id?}` | `200 {path}` (idempotent when no live lock exists) | `400 {error}` invalid path; `409 {error, holder_email}` a live lock is held by another editing session; `401 {error}` |
| `GET /api/locks/active` | Bearer | `200 {locks: [{path, session_id, last_heartbeat}]}` — the caller's own live locks (expired ones are pruned on sight) | `401 {error}` |

Edit-session locks (route D phase 1) are held per (vault user, path) with a
30s heartbeat TTL (`NOTER_LOCK_TTL`). While a lock is live, pushes for that
path are rejected with reason `locked by <email>` unless the push entry
carries the holder's `session_id` — the holder's successful push releases the
lock (writing = giving up the editing right). Lock state is in-memory
(single-instance deployment) and lost on restart, which is safe: a lost lock
can always be re-acquired; durable persistence is left for a future iteration.
Expiry is lazy (no background sweeper): expired locks are pruned whenever a
competing lock operation touches them.

Behavior details:

- **push**: each entry is validated for path safety (absolute paths / `..`
  are rejected), then the blake3 hash and size are checked before the file
  is written to disk and `file_meta` updated. A failed entry does not affect
  other entries in the same request (returns `ok:false` + reason).
  With `deleted: true`, `content_base64` is not required; the disk file is
  removed and the metadata flagged. Two server-side limits also apply: an
  entry larger than `NOTER_MAX_FILE_SIZE` (default 5 MB) is rejected with
  `ok:false`; each user may send at most `NOTER_RATE_LIMIT` (default 60)
  push requests per 60-second fixed window, and an exceeding request
  returns `429 {error}` as a whole.
- **pull**: `diff` from the sync engine is invoked with an empty base —
  server-only paths → `to_pull` (with content); hash differs on both sides
  → `conflicts`. See `docs/adr/ADR-0002` for conflict semantics: paths in
  `conflicts` appear **both** in `conflicts` and in `to_pull` (with the
  server version's content), so the client materializes the server version
  as `xxx.conflict.md` (the local version keeps its original name); both
  versions coexist and no data is ever lost.
  Client-only paths are not returned (the client pushes them itself).
- **SSE**: payloads are signals only; reconnections are not replayed — the
  client should do a full pull-and-diff instead.
- **hosted AI proxy** (`/api/ai/chat`): users without a BYOK key call the
  AI through the server's own upstream account (`NOTER_AI_*` above). The
  upstream protocol implementations are reused from the `crates/ai` crate;
  `max_tokens` is clamped to `NOTER_AI_MAX_TOKENS` (default 1024), the
  request body is capped at 256 KB, and each user gets at most
  `NOTER_AI_RATE_LIMIT` (default 10) requests per 60-second fixed window.
  Streaming (`stream: true`) is not supported yet. The hosted key is only
  held server-side and never exposed in responses.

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
