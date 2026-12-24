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
- Markdown editor toolbar: 13 buttons between the editor head and the body — H1/H2, bold/italic/strike/inline-code toggles that wrap or unwrap the selection, fenced code block, quote, bullet/ordered/task list toggles, link insertion, and a GFM table template
- Accent color picker in Settings (8 presets plus the built-in default, each with light/dark variants passing the 3:1 contrast gate); the chosen accent is applied app-wide on top of theme packs and persists across restarts
- Anchored popup menus: context menus (tree directories, list cards, trash cards) and the New-note dropdown use rune's real anchored `popup_menu` API; a two-step delete confirm re-opens the menu at the same anchor. Wasm keeps the centered-card fallback (native popups are desktop-only in rune)
- SVG toolbar icons: 11 toolbar buttons draw self-drawn 16×16 restricted-SVG icons, replacing the tofu-prone text glyphs (including the table button); H1/H2 stay ASCII wordmarks
- Real checkbox widgets in the Tasks view (rune-kit `Checkbox` with accent-mapped colors), toggling the underlying `- [ ]`/`- [x]` markdown through the programmatic edit path
- Themed popup menus: `PopupMenuStyle` is wired to the app's theme tokens
- Live sidebar and list-pane search: the search fields are real text inputs with case-insensitive live filtering (tree rows by label, notes by title); the fake open-search buttons are gone and Ctrl+K keeps its overlay semantics
- Notebook creation entry points: the All Notes root row gained a right-click "New notebook" menu item, and ghost directories gained the sub-notebook menu item
- Per-item permanent delete: the trash context menu gains a destructive "Delete permanently" action (two-step anchored confirmation, native popup and wasm fallback alike); `DiskBackend.purge_path` removes a trashed entry with all of its `.N` versions and prunes emptied directories, `IndexedDbBackend` deletes its single latest record; empty-trash is unchanged

### Changed

- Window-level keyboard shortcuts; todo row toggle restricted to the checkbox hit area
- Binary target renamed to `noter` to avoid a `noter_app.pdb` collision
- CI: strip the app member and the rune dependency in CI; app-check job switched to a depth-1 clone; workspace-resolution workarounds with blobless clone fixed the pinned rune checkout
- Layout matched to the EdgeEver reference geometry: sidebar and list columns widened to 305 px (~1:1:3+ against the editor), tightened sidebar header spacing, 17 px/700 list titles with count subtitles, pill-shaped search fields, edge-to-edge cards with full-row selection bars
- Unified row hover: rows share an accent-tinted hover (7%, the same hue family as the 14% selection tint) across tree rows, list cards, outline and todo rows
- Motion polish: hover transitions on interactive chrome and a pulsing opacity loop on the syncing status dot (held at full opacity under Reduce Motion)
- "Paper workspace" visual direction: the built-in light/dark themes move off the EdgeEver-derived cold-charcoal palette to a warm paper canvas (#FAF8F3 light) with ink-colored text and a single warm amber accent reserved for the New-note primary button; selection uses a soft light-amber fill with a 3 px left color bar, overlays are borderless with hairline separation, corner radii are tightened to 4-6 px, sort/segmented controls are toned down to neutral ink, the filter input becomes a sunken borderless field, cards use an airy density with content-driven heights (single-line when no excerpt), completed checklist markers switch from green to a neutral secondary color, all hardcoded colors in `lib.rs` are eliminated (everything goes through tokens), and the full WCAG contrast gate passes
- Serif titles: window and pane headings use a serif CSS stack (Source Han Serif SC → Noto Serif CJK SC → SimSun → Georgia → serif), loading DirectWrite-installed fonts on demand with a sans fallback on wasm and zero bundled fonts

### Fixed

- Sync client: push response deserialization aligned with the server wire contract
- The All Notes tree root row rendered with an empty label (blank highlighted row with only the count badge); it now shows "All notes"
- The sidebar search box was a fake button that opened the Ctrl+K panel instead of accepting text; it is now a real input
- The new-notebook and rename overlays had zero layout height and were invisible/unclickable; they now use the fullscreen-backdrop + centered-card layout with autofocus, Enter and ESC
- Creating a nested notebook left the parent chain collapsed, hiding the new node; the whole parent chain now expands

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
