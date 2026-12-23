# Noter Backlog

Known TODOs and upstream gaps, organized by category. Each entry includes its source and an impact assessment. Nothing here is scheduled; pick items from this list when planning.

## Known Gaps (upstream rune)

| Item | Source | Impact |
|------|--------|--------|
| No favicon/head-meta injection API in rune at pinned rev `02cee232` → browser tab shows 404 favicon | Web smoke test | Cosmetic; a broken favicon request appears in the console on every page load. Blocks a fully polished web release until rune adds a head-injection API. |
| No runtime label switch for shortcuts (`Chord::label_on` possible upgrade) | Shortcuts iteration | Limits dynamic rebinding/labeling of shortcuts (e.g. locale-aware or profile-dependent labels). Low severity today; blocks future i18n of shortcut hints. |

## UX polish

| Item | Source | Impact |
|------|--------|--------|
| Toolbar button hit-rate anomaly in web test (first click at same coordinate missed); needs manual desktop verification | WASM browser test | Possible pointer-event ordering issue; if reproducible on desktop it degrades basic UI reliability. Needs verification before triage. |
| Editor text field has no accessible name (rune debug a11y warning) — add `El::label`/`labelled_by` | Smoke run | Accessibility gap: screen readers can't announce the editor. Should be fixed before any a11y milestone. |
| Ctrl+K unbound (no search box yet); path search panel is a future milestone | Shortcuts iteration | Feature gap, not a bug. Search is a core workflow for a notes app; higher priority than most polish items. |
| Language selector is a placeholder (no i18n runtime) | Settings page | UI affordance exists but does nothing; confusing if shipped. Either hide it or wire i18n. |
| Tab width option placeholder | Settings page | Same pattern as above; minor. |
| Sync interval option placeholder | Settings page | Same pattern as above; becomes relevant once sync interval is configurable in the engine. |

## Deferred storage APIs

| Item | Source | Impact |
|------|--------|--------|
| DiskBackend lacks per-path permanent delete from trash (only purge-all); single-item hard delete deferred | Trash UI | Users cannot selectively hard-delete a single trashed note on disk backend; data-retention hygiene gap. Medium priority. |
| IndexedDB trash keeps only latest deletion version (disk keeps `.N` versions) — behavioral difference documented | idb backend | Known backend asymmetry, already documented. Acceptable for now; revisit if multi-version restore in trash is ever productized. |

## Deferred product items (see docs/design.md M2)

Out of scope until the M2 milestone per `docs/design.md` (the M1/M2 boundary there is authoritative):

- Mobile (iOS/Android)
- WYSIWYG editor
- WASM plugin runtime (plugin-api crate scaffolded)
- Hosted AI proxy
- Change-cursor sync protocol
- OAuth / magic-link login
- Real-time collaboration
- Web offline enhancements beyond file-copy level

These are tracked here as reminders only; they must not leak into M1 work.

## Operational

| Item | Source | Impact |
|------|--------|--------|
| SECURITY.md contact email is a placeholder — replace | Repo audit | Reporters cannot reach a real inbox for security disclosures; must be fixed before any public release. |
| CHANGELOG v0.1.0 tag not yet created; Discussions not yet enabled (issue template references it) | Repo audit | Issue template links to a nonexistent Discussions tab; tag needed for release tooling. Low effort, do before first release. |
| CORS browser-side cross-port behavior not yet empirically verified (desktop path verified; wasm demo makes no API calls) | Web test | Unverified assumption in the deployment story. If CORS is misconfigured, the web client can't reach the server; needs a live cross-port test once the web demo calls the API. |

## Bug investigations (open)

| Item | Source | Impact |
|------|--------|--------|
| Clicks dead after maximize/restore via the native titlebar button (Windows); drag-resize is unaffected and a programmatic maximize (`MoveWindow`/`ShowWindow`) does not reproduce; restart recovers; process stays alive with no panic | User-reported desktop session, 2026-12-23 | Core interaction reliability: after toggling maximize/restore once, the whole window stops responding to clicks until relaunch. Blocking for daily desktop use. |

### Maximize/restore click-freeze — investigation notes (2026-12-23)

Static audit of the pinned rune rev (`02cee232`), read-only; no dynamic debugging was run.

What was ruled out or narrowed down:

- `WM_SIZE` handling in `rune-window/src/win32/wndproc.rs` always emits `WindowEvent::Resized` for `SIZE_MAXIMIZED` / `SIZE_RESTORED`, the same event path a drag resize uses — so the resize event itself reaches the runtime on the broken path too.
- The synchronized drag-resize machine (`rune-host/src/window/win32/resize_sync/`) only runs inside the `WM_ENTERSIZEMOVE` modal loop, which a maximize toggle does not enter; it is unrelated.
- The maximize button lives in rune's host-drawn chrome (`rune-host/src/window/chrome.rs` -> `toggle_maximized` -> `Window::set_maximized`, a window-flags update deferred to the event-loop thread). The click that triggers it is an ordinary client click on a rune-drawn element, with `SetCapture` taken on button-down (`rune-window/src/win32/pointer.rs`).

Leading hypotheses (unconfirmed):

1. Pointer press/capture bookkeeping is left inconsistent when the window moves/resizes under the cursor between `WM_LBUTTONDOWN` and `WM_LBUTTONUP` of the titlebar-button click itself. This fits all three observations: a drag resize involves no click pair on the window content, a programmatic maximize involves no click at all, and only the button path breaks.
2. A single-shot resize (maximize emits one `WM_SIZE`, unlike a drag's continuous stream) may leave hit-test/interaction geometry stale (interaction stamps keyed on `hit_geom_gen` + `nodes_gen` + `hover_paused`), so clicks test against pre-maximize rects. Would also explain "visually maximized but clicks do nothing".
3. Per-monitor DPI refit on maximize (`should_refit_maximized_on_dpi_change`) if the maximized monitor differs in scale factor.

Suggested next steps (rune side, needs a live desktop session):

- Log `WM_LBUTTONDOWN`/`WM_LBUTTONUP`, `capture_count`, and `GetCapture()` around a titlebar maximize toggle; compare the pointer-event stream before/after.
- Check whether the very first click after the toggle is eaten once (a stuck press pair) or all clicks are dead (stale hit-test geometry / hover paused).
- Test with the keyboard maximize shortcut instead of the button to separate the click-pair hypothesis from the resize hypothesis.

App-layer status: no viable workaround found in `crates/app` — noter uses a plain `AppSpec` and has no access to window pointer state or the interaction cache; the `poll` hook cannot reset runtime input state. Recorded here pending a rune-side fix.
