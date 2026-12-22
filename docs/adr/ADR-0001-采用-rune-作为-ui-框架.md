# ADR-0001: Adopt Rune as the UI Framework

Status: Accepted · Date: 2026-12-22

## Background

noter needs a single Rust codebase to cover both desktop (Windows/macOS/Linux) and Web (wasm32 + WebGPU). UI framework selection is the first decision: candidates are Rune (anomalyco/rune, in-house GPU rendering + Taffy layout) and other Rust UI options. The feasibility of the Web route is the biggest risk point (see design.md "Risks That Must Be Validated Before Implementation"); a rendering smoke test must be done before committing to the choice.

## Decision

Adopt Rune + rune-kit as the sole UI framework, with the platform-default renderer (Metal/wgpu/WebGPU).

Based on the 2026-12-22 smoke test verdict (`.verify/VERDICT.md`, shallow clone at commit `02cee232`):

- The official `examples/web-hello` builds for wasm32-unknown-unknown, renders a complete interactive UI with real WebGPU in the browser, exposes the a11y tree, and shows no console errors.
- The official build script chain (cargo → wasm-bindgen → static site) is complete, documented, and builds with a single command.
- Not yet verified: the CPU fallback path when WebGPU is unavailable; deep testing of interactive input.

Dependency approach: Rune is brought in as a local path dependency (`.verify/rune` shallow clone, pinned to commit `02cee232`), without tracking upstream dev-branch changes, so builds stay reproducible; once Rune publishes a stable release, evaluate switching to a versioned dependency.

## Consequences

- One codebase covers both ends; the Web route's risk has been empirically ruled out.
- Pinning a single commit means early Rune API changes won't silently break builds, but upgrades require manually bumping the commit and regression testing.
- On Windows, `scripts/web-build.sh` must be run from Git Bash (plain `bash` resolves to WSL by default and fails); cargo git dependencies need a proxy.
- The wasm artifact is roughly 25 MB raw / 9.7 MB gzipped; evaluate `--size` / `--split` to shrink it before production.

## Alternatives

- **Tauri (web frontend)**: mature on desktop, but the Web side is effectively a pure web app — no shared Rust UI code.
- **egui / Dioxus / Slint**: constrained by immediate-mode mindset, CSR runtime size, and DSL bindings respectively; none has done a wasm GPU rendering smoke test, so maturity evidence is insufficient.
