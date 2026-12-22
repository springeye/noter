# Contributing to noter

Thank you for your interest in contributing to **noter**, a notes + Todo app
built on the Rune workspace UI. This document explains how to set up your
environment, run the checks, and submit contributions.

## Project overview

- Design consensus: [`docs/design.md`](docs/design.md) (the M1/M2 milestone
  boundary defined there is authoritative)
- UI specification: [`design-system/noter/MASTER.md`](design-system/noter/MASTER.md)
- Deployment: [`docs/deploy.md`](docs/deploy.md)
- General usage and architecture: [`README.md`](README.md)
- Glossary: [`GLOSSARY.md`](GLOSSARY.md); architecture decisions live in `docs/adr/`

## Setting up your environment

Follow the build instructions in [`README.md`](README.md); for running the
server locally or via containers, see [`docs/deploy.md`](docs/deploy.md).

Short version (Windows PowerShell, repo root as working directory):

1. Install a stable Rust toolchain and Docker.
2. Start PostgreSQL for server tests:
   ```
   docker run -d --name noter-pg -p 127.0.0.1:15432:5432 postgres:16-alpine
   ```
   (If the container already exists: `docker start noter-pg`.)
3. Build: `cargo check --workspace`

## Running checks and tests

The following gates should pass before you submit a PR:

| Task            | Command                                            |
|-----------------|----------------------------------------------------|
| Full check      | `cargo check --workspace`                          |
| Unit tests      | `cargo test -p noter-storage -p noter-sync-engine` |
| Server tests    | `cargo test -p noter-server` (needs the noter-pg container running) |
| Server smoke    | `cargo run -p noter-server`, then `curl http://127.0.0.1:18080/healthz` |
| Web (wasm) build| See `docs/deploy.md` / README                      |

Notes:

- `cargo check --workspace` must be warning-clean (warnings owned by the
  vendored Rune workspace copy under `.verify/` are tolerated).
- After smoke-testing the server, stop the process. Do not leave stray
  processes or GUI windows behind.

## Pull request guidelines

- Commit messages follow the English **Conventional Commits** convention:
  `feat:`, `fix:`, `docs:`, `ci:`, `chore:`, `refactor:`, `test:`, `perf:`.
- One logical change per PR; keep diffs focused.
- Fill in the PR template, including how you tested the change.
- Never lose user data: the sync conflict policy requires keeping both
  versions as `.conflict.md` — do not change the `Action` semantics in
  `crates/sync-engine` unless the design docs are updated first.
- Do not hardcode credentials; secrets (argon2 hashes, JWT secret) come from
  environment variables.

## Filing issues

- **Search first**: before opening a new issue, search
  [existing issues](https://github.com/springeye/noter/issues) to avoid
  duplicates.
- Use the provided templates: **Bug report** or **Feature request**
  (`.github/ISSUE_TEMPLATE/`).
- Include reproducible steps, expected vs. actual behavior, and your
  environment (OS, browser, build commit) for bugs.
- New issues are triaged with labels such as `needs-triage`, `needs-info`,
  `ready-for-agent`, `ready-for-human`, `wontfix`.

## Code of conduct

By participating in this project you agree to abide by our
[Code of Conduct](CODE_OF_CONDUCT.md).
