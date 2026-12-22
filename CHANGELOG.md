# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Plugin system: `plugin-api` crate with host-side extension points and a capability model (M2 groundwork)
- Plugin host: Wasmtime runtime host implementing the plugin ABI v1, replacing the scaffold `TestPluginHost`
- Real `AppHostApi` for plugins: `notes.read` / `notes.write` backed by `SaveCore` + `DiskBackend`
- Plugin `network.fetch` proxy with SSRF protection
- Theming system: design token table, theme packs, and contrast validation
- WYSIWYG editing (route C, phase 1): syntax decorations with conceal and span support
- WYSIWYG editing (route C, phase 2): font size handling, render cache, toggle setting, and `Ctrl+L` shortcut
- WYSIWYG feasibility assessment document (route C first, then A; route B skipped)
- Android: verified end-to-end build chain and a lite read/write notes shell
- Three-way configuration layering (desktop / android / wasm) via a `build.rs` target alias
- iOS build chain feasibility assessment (yellow light) and a macOS build script
- Docker Compose self-hosted deployment
- End-to-end smoke test example for the sync executor against a live server
- Open-source project files and enhanced README
- English translations of project docs, mockups, AGENTS.md, ADR slugs, triage-labels and domain docs, code comments, and UI strings
- `BACKLOG.md` documenting known gaps, UX polish, deferred APIs, M2 items, and ops notes

### Changed

- Window-level keyboard shortcuts; todo row toggle restricted to the checkbox hit area
- Binary target renamed to `noter` to avoid a `noter_app.pdb` collision
- CI: strip the app member and the rune dependency in CI; app-check job switched to a depth-1 clone; workspace-resolution workarounds with blobless clone fixed the pinned rune checkout

### Fixed

- Sync client: push response deserialization aligned with the server wire contract

## [0.1.0] - 2026-12-22

### Added

- Rune UI three-pane workspace (notes list / editor / detail)
- Todo aggregation view
- End-to-end sync engine with snapshot comparison and SSE (Server-Sent Events) push
- Account system: argon2 password hashing + JWT authentication
- Server hardening: CORS configuration and request rate limiting
- Full-text search with Chinese word segmentation
- BYOK (Bring Your Own Key) AI abstraction layer
- IndexedDB storage backend for the web client
- Docker deployment (`Dockerfile.server`, `docker-compose.yml`)
- Continuous integration workflow (GitHub Actions)

[Unreleased]: https://github.com/springeye/noter/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/springeye/noter/releases/tag/v0.1.0
