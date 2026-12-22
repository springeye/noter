## Description

<!-- What does this PR change and why? Reference related issues, e.g., "Fixes #123". -->

## How was this tested?

<!-- Describe the verification you ran. -->

- [ ] `cargo check --workspace` passes with no new warnings
- [ ] `cargo test -p noter-storage -p noter-sync-engine` passes
- [ ] `cargo test -p noter-server` passes (noter-pg container running)
- [ ] Server smoke test: `cargo run -p noter-server` + `curl http://127.0.0.1:18080/healthz` (process killed afterwards)

## Checklist

- [ ] Commit messages follow Conventional Commits (`feat:`, `fix:`, `docs:`, `ci:`, `chore:`, ...)
- [ ] No credentials or secrets hardcoded (env vars only)
- [ ] Sync conflict policy respected (both versions kept as `.conflict.md`; `Action` semantics in `crates/sync-engine` unchanged)
- [ ] Docs updated where behavior changed (`docs/design.md` for design changes, `CHANGELOG.md` under `[Unreleased]`)
- [ ] No leftover test processes or GUI windows
