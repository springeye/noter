# noter Agent Instructions

## Project
- Notes + Todo app built on anomalyco/rune; design consensus in `docs/design.md`; UI spec in `design-system/noter/MASTER.md`; prototypes in `design mockups/` (do not modify)
- `.verify/` is a rune shallow clone (local path dependency, pinned to commit 02cee232), already gitignored — never commit or delete it

## Commands (pwsh, working directory = repo root)
| Task | Command |
|------|---------|
| Full check | `cargo check --workspace` (only .verify/rune's own warnings are allowed) |
| Unit tests | `cargo test -p noter-storage -p noter-sync-engine` |
| server tests | `cargo test -p noter-server` (requires the noter-pg container to be running) |
| Start PG | `docker run -d --name noter-pg -p 127.0.0.1:15432:5432 postgres:16-alpine` (if the container exists, `docker start noter-pg`) |
| server smoke test | `cargo run -p noter-server`, then curl `http://127.0.0.1:18080/healthz`; kill the process after verifying |
| wasm build | From Git Bash: set HTTP_PROXY/HTTPS_PROXY=http://127.0.0.1:7897, then run `.verify/rune/scripts/web-build.sh noter-app --out target/web` (plain `bash` resolves to WSL; use bash.exe/Git Bash explicitly) |

## Build Environment (do not change; already configured)
- The cargo rsproxy mirror is written into two config.toml files (~/.cargo and $env:CARGO_HOME); GitHub goes through the 7897 proxy
- Parallel compilation: [build] jobs=24, profile codegen-units=16 — do not revert
- wasm32-unknown-unknown target + wasm-bindgen-cli 0.2.130 installed

## Git Discipline
- Never `git push` without the user's consent; the lead session performs local commits, subagents do not commit
- Commit messages: write the message as a UTF-8 file, then `git commit -F <file>`; verification is done by byte-level comparison only (`git cat-file commit HEAD` vs the file) — garbled CJK in the console is a code-page issue and does not indicate corruption
- Kill server/desktop processes right after use (verify with Get-Process); never leave GUI windows behind

## Key Conventions
- Sync conflict policy: keep both versions as .conflict.md and never lose data (do not break the Action semantics in crates/sync-engine)
- No hardcoded credentials/passwords: argon2 hashes and the JWT secret come from environment variables
- Check docs/design.md before any design change; the M1/M2 boundary there is authoritative

## Agent skills

### Issue tracker
Issues live in GitHub Issues (springeye/noter, gh CLI + 7897 proxy). See `docs/agents/issue-tracker.md`.

### Triage labels
Five default labels (needs-triage / needs-info / ready-for-agent / ready-for-human / wontfix); the label names are the role names. See `docs/agents/triage-labels.md`.

### Domain docs
single-context: root `GLOSSARY.md` + `docs/adr/`. See `docs/agents/domain.md`.

### rune framework guide
Verified rune capabilities, traps, and headless-testing recipes with source paths. See `docs/agents/rune-dev.md`.
