# noter

Note + Todo app on [Rune](https://github.com/anomalyco/rune) (Rust GPU UI), one
codebase for desktop (Windows/macOS/Linux) and Web (wasm32 + WebGPU). See
`docs/design.md` for the design consensus. This workspace is currently the
skeleton: boundaries and compile gates only, no business logic yet.

## Workspace layout

| Crate | Role |
|---|---|
| `crates/app` | Rune UI app shell (three-pane App Shell placeholder). Builds for desktop (`main.rs` bin) and wasm32 (`cdylib` + `wasm-bindgen` start). |
| `crates/storage` | `StorageBackend` async trait (list/read/write/delete/stat) + in-memory implementation. Desktop uses a disk backend later; web gets IndexedDB; both behind the same trait. |
| `crates/sync-engine` | Pure snapshot comparison core shared by clients and server: `FileSnapshot` (path + blake3 hash + mtime), `diff()` producing PushNew / PullNew / Conflict. No I/O. |
| `crates/server` | Axum server skeleton. `/healthz` live; `auth` / `sync` / `storage` modules are placeholders. |

Dependency flow: `server` will embed `sync-engine`; `app` uses `storage` +
`sync-engine`; none of the logic crates depend on Rune, so both UI targets and
the server reuse them.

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
