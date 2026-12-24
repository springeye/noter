# Noter Backlog

Known TODOs and upstream gaps, organized by category. Each entry includes its source and an impact assessment. Nothing here is scheduled; pick items from this list when planning.

## Known Gaps (upstream rune)

| Item | Source | Impact |
|------|--------|--------|
| No favicon/head-meta injection API in rune at pinned rev `02cee232` → browser tab shows 404 favicon | Web smoke test | Cosmetic; a broken favicon request appears in the console on every page load. Blocks a fully polished web release until rune adds a head-injection API. |
| No app-controlled runtime label override for shortcuts. (`Chord::label_on` exists in rune — `rune-el/src/input/chord.rs:379` — but it only switches per `KeyPlatform`, not per app/locale choice) | Shortcuts iteration; reconciled 2026-12-24 | Limits locale-aware shortcut labels beyond what platform detection gives. Low severity today; blocks free i18n of shortcut hints. |

## Deferred app features (settings wiring audit 2026-12-24)

| Item | Source | Impact |
|------|--------|--------|
| Shortcut rebinding in the Settings → Shortcuts tab | Settings wiring audit 2026-12-24: tab is display-only with a note ("Shortcuts are fixed in this version. Rebinding is planned."); the old interactive-looking hover rows were replaced with static info rows | Users cannot remap keys; the tab now states this explicitly instead of implying clickable rows. |
| AI provider selection (OpenAI-compatible / Anthropic / Ollama) | Settings wiring audit 2026-12-24: `Settings.ai_provider` has no runtime consumer (AI calls use only `ai_base_url` / `ai_model` / key), so the select row was removed from the AI tab; the field stays in `Settings` for `.noter-settings.json` compatibility | Choosing a provider had no effect; the misleading control is gone until multi-provider routing is implemented. |

## UX polish

| Item | Source | Impact |
|------|--------|--------|
| Toolbar button hit-rate anomaly in web test (first click at same coordinate missed); needs manual desktop verification | WASM browser test | Possible pointer-event ordering issue; if reproducible on desktop it degrades basic UI reliability. Needs verification before triage. |
| Serif heading stack falls back to SimSun on stock Windows; SimSun ships a Regular weight only, so semibold/bold headings render synthetically bold. Machines with Source Han Serif SC / Noto Serif CJK SC installed get true weights. **Scoped down (this batch): serif is now used only for the editor's large title (22px/700, `heading()` at `lib.rs` editor title) — list cards, empty-state and settings titles reverted to sans, per the ≥16px-only policy; the SimSun synthetic-bold artifact is negligible at that size, so the residual impact is small** | paper-workspace revamp | Typography gap on default Windows installs, now limited to the editor title. Possible future fix: bundle a subsetted serif, or fetch proper weights on demand. |

## Deferred storage APIs

| Item | Source | Impact |
|------|--------|--------|
| IndexedDB trash keeps only latest deletion version (disk keeps `.N` versions) — behavioral difference documented | idb backend | Known backend asymmetry, already documented. Acceptable for now; revisit if multi-version restore in trash is ever productized. Note: per-path permanent delete (`purge_path`) is implemented on both backends (2026-12-24); on idb it removes the single (latest) trash record. |

## Deferred product items (see docs/design.md M2)

Out of scope until the M2 milestone per `docs/design.md` (the M1/M2 boundary there is authoritative):

- Mobile (iOS/Android)
- WYSIWYG editor — **delivered ahead of schedule** as the route-C pseudo-WYSIWYG markdown decorations (phases 1+2, see CHANGELOG); the setting lives in settings (`Settings.wysiwyg`, wired at `lib.rs:6194`). Remaining M2 ambition: full structural (block-level) editing beyond the decoration approach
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
| **Hover spin**: a single posted `WM_MOUSEMOVE` onto the running noter window leaves it spinning at 100% of one core forever (main thread never sleeps); idle CPU is 0. Attributed to the f220049 motion batch by the lead session; headless tests prove the motion usage itself is convergent — the spin lives in the rune-host Windows event loop | Lead session reproduction, 2026-12-23 | Core interaction reliability: any hover pegs a core and matches earlier "frozen / clicks do nothing" reports |
| **deferred by decision** — Clicks dead after maximize/restore via the native titlebar button (Windows); drag-resize is unaffected and a programmatic maximize (`MoveWindow`/`ShowWindow`) does not reproduce; restart recovers; process stays alive with no panic | User-reported desktop session, 2026-12-23 | Core interaction reliability: after toggling maximize/restore once, the whole window stops responding to clicks until relaunch. Blocking for daily desktop use. |

### Hover spin — investigation notes (2026-12-23)

What was ruled out (headless `Runtime` tests, `crates/app/src/lib.rs` `hover_spin_tests`, all green —
`rt.animating()` settles to false within the curve durations in every scenario):

- Pure `hover_motion(enter, exit)` tweens (0.15 s / 0.18 s ease-out, the app's `hover_in`/`hover_out`): enter, row-to-row move, and exit all settle. The runtime's default no-motion exit (0.1 s tween, `.verify/rune/crates/rune-runtime/src/runtime/input/hover/flips.rs:194-198`) also settles.
- `press_scale` + `press_motion` + `hover_brightness` on the same element (the "New note" button stack).
- The real app `view` with `State::demo_state()`: hovering the tree section "+" affordance, an actual rune-kit Tree row (`find_by_role("treeitem", ...)` — the widget's own row hover + chevron motion), and the "New note" button all settle.
- The right-press context menu overlay (`.transition(Transition::scale(0.98))` + `.transition_motion(enter_in(), exit_out())`): open (enter tween) and dismiss (presence exit tween) both settle.
- The exact live-repro input coordinate: the posted `WM_MOUSEMOVE` had `lParam = 0`, i.e. pointer at window (0, 0) — hovering (0,0) and the top-bar pills near it settles.
- Runtime animating sources at rest: `anim_sources == 0`; retired paragraphs, virtual fill, caret blink and scroll-tell are all timer-paced, not spin sources.

Where the spin mechanism lives (rune-host, Windows only — the headless runtime has no message
queue, which is exactly why the reproduction could not be driven from noter's side):

1. `.verify/rune/crates/rune-host/src/window/win32/post_frame.rs:31` `input_waiting()` — `PeekMessageW(PM_NOREMOVE | PM_QS_INPUT | PM_QS_POSTMESSAGE)` over the whole thread queue (`hwnd = null`), keyboard + mouse ranges.
2. `.verify/rune/crates/rune-host/src/window/win32/post_frame_machine.rs:103-108` — while `input_waiting` is true, every `about_to_wait` turn returns `poll_again: true`.
3. `.verify/rune/crates/rune-host/src/window/handler/lifecycle.rs:162-165,298-299` — that `poll_again` maps to `animating`, which sets `ControlFlow::Poll`: the event loop never sleeps. This is the observed "100% single core, Running, no sleep" signature.

Leading hypothesis (unconfirmed): a posted mouse message lingers in the thread queue across turns —
e.g. routed to the second window of the two-window win32 structure (the `WS_EX_NOACTIVATE`
"Rune Event Target" helper, `.verify/rune/crates/rune-window/src/win32/event_loop.rs:464`) or
re-posted by a handler (`rune-window/src/win32/wndproc.rs:342` re-posts `WM_MOUSEMOVE` on
`HTCAPTION`) — so `input_waiting()` stays true every turn while the runtime itself is fully idle
(matching the headless green results and the live "animation settles but CPU never drops"
behavior).

Suggested next steps (rune side, needs a live desktop session):

- Log `input_waiting()` per turn together with the `msg.hwnd` / `msg.message` it peeks while posting one `WM_MOUSEMOVE`; confirm which HWND holds the message and whether it is ever dispatched.
- Compare the `post_frame_turn` `poll_again` stream against `ControlFlow` transitions around the injection.
- If it is the helper-window path, the fix is scoping `input_waiting()` to the app window's HWND (it currently scans `hwnd = null` = every window on the thread).

App-layer status: no viable workaround found in `crates/app` — the spin is in the host event loop,
not in runtime animation scheduling; the app's motion usage is proven convergent by
`hover_spin_tests`. Recorded here pending a rune-side fix.

Root cause refined (2026-12-23): the spin is caused by **stale messages left in the thread queue
by injection/screenshot tooling**, not by the user's real input. Real mouse input
(`SetCursorPos` + `mouse_event` with a `WindowFromPoint` process guard) was tested live and does
**not** trigger the spin; only posted messages (`PostMessage`) and PrintWindow's `WM_PRINT` do.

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

App-layer status: no viable workaround found in `crates/app` — noter uses a plain `AppSpec` and has no access to window pointer state or the interaction cache; the `poll` hook cannot reset runtime input state. Recorded here pending a rune-side fix. **Deferred by decision (2026-12-23): user chose not to pursue this for now.**

## Unverified-claim audit (2026-12-23)

Every "rune lacks X" claim made in past iterations was re-checked against the pinned rune source (`.verify/rune`, commit `02cee232`). Verdicts: **✅ = claim holds** (evidence cited), **❌ = claim was wrong** (real API given). Overall: most claims that survived were narrow and correct; several earlier claims had already been silently overturned in code, and one claim in this file was wrong.

### Audited claims

| # | Claim as stated | Verdict | Evidence |
|---|-----------------|---------|----------|
| 1 | "Rune has no SVG icon set; the brand mark approximates the mockup's book glyph" (`crates/app/src/lib.rs:3292`) | **❌ wrong** | Rune supports SVG icons end to end: `rune-el/src/el.rs:507` `pub fn icon(i: impl Into<IconSource>, size: f32) -> El`; `IconSource::Dynamic(OwnedIcon)` (`rune-text-types/src/icon/mod.rs:386`); `OwnedIcon::from_restricted_svg(name, raw_svg)` (same file, lines 47–63, 260–276) validates and rasterizes restricted icon SVGs; full document SVG rasterization also exists (`rune-image/src/svg.rs`). Icons can be colored via `icon_with`-style callbacks and animated (`el/visuals/motion.rs:506` `icon_rotation`). **Fixable**: replace text glyphs (book mark, ⊞ table button, • bullet, caret) with inline SVG `Icon`s. |
| 2 | "Rune has no dashed border" (`lib.rs:3411`, sign-in button) | **❌ wrong** | `rune-el/src/el/visuals/paint.rs:95–107`: `border_dash(dash, gap)` and `border_dash_phase(phase)` draw dashed borders natively. **Fixable**: use `.border_dash(4.0, 3.0)` on the muted box. |
| 3 | "Rune cannot animate the syncing dot (`pulse`): it stays solid" (`lib.rs:3349`) | **❌ wrong** | `rune-motion/src/scene/props.rs:87` `pub fn pulse<T: Animatable>(...)`; also `rune-fx/src/lib.rs:465` `Fx::pulse(PulseParams)`. **Fixed since audit**: the syncing chip's dot now animates via `El::looping(LoopSpec::opacity(...))` (lib.rs:3445). |
| 4 | Sidebar search "box" is a fake button because "rune text fields cannot filter the tree live" (`lib.rs:4102`, `4056`) | **❌ the stated reason is wrong; the workaround is a lazy approximation** | `El::on_input_change(f: Fn(&mut S, &mut Tx))` exists (`rune-el/src/el/input.rs:311`) — live per-edit callbacks are supported; the app already uses `text_input` elsewhere (`lib.rs:3423, 5294`). The tree can be filtered live from an `on_input_change` handler updating `State`. **Fixable**: make the search box a real `text_input(edit, ...)` that filters the tree as you type (or still opens Ctrl+K on Enter — both behaviors compose). |
| 5 | Tree rows: "rune rows have a single press surface, so the label text carries the selection press instead — an approximation" (`lib.rs:4191`) | **✅ holds for this construction** | Rune rows are plain `El` compositions; there is no built-in two-zone row API. However `rune-kit-core/src/tree/view.rs:577` provides a full `Tree<S, T>` widget with expansion, checkboxes (`.checkboxes(...)`, line 712), leading elements (`.leading(Checkbox...)`, `tree/item.rs:64`) and file-tree icons (`tree/file_tree.rs:39`). **Fixable (bigger)**: the hand-rolled sidebar tree could migrate to rune's `Tree` widget, which would also give native collapse glyphs. |
| 6 | Task rows are tinted `[ ]` glyphs; "rune has no strikethrough on editable-field spans" (`wysiwyg.rs:231`, `lib.rs:3991`) | **✅ holds** | Display fields support strikethrough (`rune-el/src/el/text/spans.rs:308–318` `Span::strike`), but the editable `text_input` path (`el/input.rs`) exposes no span-decoration API — only conceal. Strikethrough on editable lines is genuinely unavailable at this rev. **Blocked-with-evidence**; the tinted-glyph approximation stands. |
| 7 | WYSIWYG doc claims: "`text_input` exposes no per-range click handler (`El::on_link` needs `Link` spans, which the editable field does not take)" (`wysiwyg.rs:20`) | **✅ holds** | `input.rs` has only `on_input_paste/copy/key/change/selection` callbacks; no per-range click hook. Blocked-with-evidence. |
| 8 | "Rune does not expose the field's visible-line viewport to apps" (`wysiwyg.rs:16`) | **✅ holds (verified no such accessor exists)** | No viewport/visible-line accessor found in `el/input.rs` or `TextEdit` public surface. Blocked-with-evidence; full-document scan + cache remains the correct approach. |
| 9 | "Rune has no per-cell column alignment layout" for tables (`lib.rs:3165`) | **pending** | Rune's own markdown table renderer exists (`rune-kit-core/src/markdown/render/blocks.rs` and `markdown/table/`), and GFM alignment is standard there — the claim needs re-verification against `markdown/table/` before scheduling a fix. Not confirmed either way in this audit. |
| 10 | `PopupMenuStyle` customization | **✅ rich, ❌ past "limited" implication** | `rune-el/src/popup_menu/style.rs:27–66`: `background`, `text`, `muted`, `separator`, `highlight`, `font_family`, `font_size`, `line_height`, `padding`, `corner_radius`, `item_corner_radius` are all configurable. **Fixed since audit**: wired to the app's theme tokens via `theme_styled` (lib.rs:4702). Note the style module's own header: it is consumed by the **web presenter**; the win32/macOS native presenters draw system menus and ignore it — the wiring is kept so future styled presenters inherit the palette. |
| 11 | Real checkbox widget for task rows | **❌ exists, bypassed** | `rune-kit-core/src/controls/checkbox.rs:18–142`: `Checkbox::new(checked).label(...).on_toggle(...)` with `indeterminate`, `icon`, tokens (`CheckboxTokens`). Also first-class in the `Tree` widget (`.checkboxes()`). **Fixable**: replace tinted `[ ]` glyphs in the Tasks view with `Checkbox` (display lines can also use strikes via `Span::strike`). |
| 12 | Bottom docked/status bar API | **✅ holds (no dedicated API)** | No dock/status-bar widget in `rune-shell`, `rune-window`, `rune-el`, or `rune-kit-core` (searched `dock|panel|status.?bar` — only overlay/tray/popover hits). The app-drawn bottom bar remains the right approach. Blocked-with-evidence (nothing to fix; keep as is). |
| 13 | Tooltip / shortcut hints: `El::help`, keycaps, menu shortcut display | **✅ all exist (and are already used)** | `el/help.rs:86` (`Help::icon`), `help_keys` accepting `shortcut.keycaps()` (`help.rs:61`); `Shortcut::keycaps()` / `menu_keycaps()` / `menu_display()` (`shortcuts/keys.rs:269–298`, incl. macOS `⇧⌘S` compaction). Past claims that these were missing are **❌ wrong**; the app already benefits. |
| 14 | BACKLOG "Known Gaps": "No favicon/head-meta injection API in rune at pinned rev" | **✅ holds at this rev** | No head-injection/favicon API found in `rune-window/src/web` (searched `favicon|<head|head_meta` — zero hits in window web sources). Claim stands; stays blocked-with-evidence until rune adds it. |
| 15 | BACKLOG "Known Gaps": "No runtime label switch for shortcuts (`Chord::label_on` possible upgrade)" | **✅ holds as written** | `shortcuts/keys.rs` has `keycaps`/`menu_keycaps`/`menu_display` but no runtime re-labeling hook. Claim stands (minor). *Note (2026-12-24 reconciliation): `Chord::label_on` itself does exist (`rune-el/src/input/chord.rs:379`); the "Known Gaps" row was reworded accordingly — the gap is app-controlled override, not the API.* |

### High-risk findings from the audit

- **SVG icon support was wrongly declared absent** and drove a whole class of glyph approximations (brand mark, ⊞ table toolbar button with tofu risk, • bullet, caret glyphs, search glyphs). This is the largest fixable cluster; ⊞ (U+229E) is not in most UI fallback fonts and renders as tofu on Windows — replacing toolbar glyphs with real `Icon`s should be prioritized.
- **Checkbox, dashed borders, pulse animation, and live text filtering** were all available and bypassed. Each maps to a concrete user-visible gap. *(As of 2026-12-23 all four have been wired: real `Checkbox` in the Tasks view, `border_dash` on ghost rows, the pulsing sync dot, and live search inputs — commits `28b546d` and `7e2fc8a`.)*

## Lazy approximations (2026-12-23)

Inventory of shortcuts/approximations in `crates/app/src/lib.rs`, `wysiwyg.rs`, `theme.rs`, each with status.

| # | Approximation | Location | Status | Fix path |
|---|---------------|----------|--------|----------|
| 1 | Sidebar search box is a fake button that opens the Ctrl+K panel instead of a real input | `lib.rs:4056–4112` (`search_box`) | **fixed** | Now a real `text_input` with `on_input_change` live filtering: the sidebar box filters tree rows by label (`tree_filter`, lib.rs:4227) and the list pane filters notes by title; Ctrl+K keeps its overlay semantics (commit `28b546d`). |
| 2 | Task checkbox rendered as tinted `[ ]`/`[x]` glyph text, done lines muted instead of struck | `wysiwyg.rs:230–232`, Tasks view rows | **fixed (Tasks view); blocked-with-evidence (in editor)** | Tasks view now builds rune-kit's real `Checkbox` (accent fill / token border via `Kit.metrics.checkbox`), `on_toggle` rewrites `- [ ]` <-> `- [x]` through the existing `toggle_task` programmatic-edit path. The wysiwyg in-editor task line keeps the tinted glyph: it is a `text_input` span decoration (`spans`/`conceal`/`line_fills`), and decorations cannot host widgets or an `on_press` target — no rune API attaches interactive elements to editable-field spans. |
| 3 | Brand "book" mark is a text glyph approximating the mockup | `lib.rs:3292–3293` | **fixable** | Inline SVG via `OwnedIcon::from_restricted_svg` + `el::icon(...)` (audit #1). The toolbar already uses this pipeline (`crates/app/src/icons.rs`); the brand mark is the remaining glyph. |
| 4 | Toolbar buttons are text glyphs ("B", "I", "H1", "[ ]", **⊞ table with tofu risk**, "?" bullets) | `lib.rs` (`toolbar_button`, `icons.rs`) | **fixed** | All 11 non-heading buttons now draw SVG icons: hand-drawn 16×16 restricted-subset paths loaded once via `OwnedIcon::from_restricted_svg` and tinted by `El::color` (crates/app/src/icons.rs: bold, italic, strike, code, code-block, quote, bullet, ordered, task, link, table). H1/H2 stay pure-ASCII text glyphs (no heading icon in the kit set; ASCII is tofu-safe). The mojibake-prone bullets/table glyphs are gone. |
| 5 | Italic toggle on a `**bold**` selection produces `***` (bold-italic) rather than plain italic — `(true,true,_) => ("***","***")` in the wrap logic | `lib.rs:3038–3039` region (`toggle_wrap_marker` / `inline_text`) | **pending** | Behavior needs a product decision: pressing I on bold text turning `**x**` into `***x***` is arguably correct markdown, but pressing I twice doesn't cleanly return to bold-only. Needs a small spec note before fixing. |
| 6 | Wasm: popup menus fall back to a centered modal card (desktop uses native anchored `Tx::popup_menu`) | `lib.rs:30`, `4069–4072`, `4222` | **blocked-with-evidence** | `popup_menu_supported()` (`rune-shell/src/popup_menu/mod.rs:72`) is desktop-shell only (win32/macos); wasm genuinely lacks the native presenter. The modal fallback is the correct rune-supported pattern; only the *placement* differs. |
| 7 | Wasm: dates/clocks render as a dash (no system clock wired) | `lib.rs:874–908` (`fmt_date`/`fmt_clock` cfg-wasm) | **fixable** | Wire a wasm clock source (e.g. `js_sys::Date::now` via existing wasm glue) and compute unix seconds; the format functions are shared. |
| 8 | Plain-text character count walks parsed AST inline text only — "approximation without a shared markdown→plain text API in noter-markdown" | `lib.rs:913` (`plain_char_count`) | **pending** | Counts skip link text contexts/inline images consistently; acceptable today. A `noter-markdown` plain-text helper would make one canonical count; low priority. |
| 9 | Tree row press: whole-row press toggles expansion, label text carries selection — "an approximation" | `lib.rs:4191–4195` | **fixable (structural)** | Migrate sidebar tree to rune's `Tree` widget (`rune-kit-core/src/tree/view.rs:577`) which supports per-row leading + checkboxes + expansion natively (audit #5). Or accept as-is; current behavior matches EdgeEver reference. |
| 10 | Empty-directory ghost rows and "All notes" root label handled ad hoc in `build_tree` | `lib.rs:4180–4189` | **fixed (cosmetic)** | Ghost rows now draw a dashed token border (`El::border_dash(3.0, 3.0)`), replacing the transparency-only weakening. Root label unchanged (correct per EdgeEver spec). |
| 11 | Table cells: no per-cell column alignment — plain grid layout | `lib.rs:3165` | **pending** | See audit #9 — verify rune's own markdown table renderer capabilities first (`rune-kit-core/src/markdown/table/`). |
| 12 | Sync dot cannot pulse — kept solid | `lib.rs` (`sync_area`) | **fixed** | The syncing chip's dot runs `LoopSpec::opacity(1.6, 0, 1.0, 0.35)` via `El::looping` while a round is in flight; Reduce Motion holds it at full opacity (rune handles the gate). The stale "cannot animate" comment is gone. |
| 13 | Sign-in server field in a muted solid box instead of dashed border | `lib.rs:3411` | **fixable (trivial)** | `.border_dash(4.0, 3.0)` (audit #2). |
| 14 | AI chat: `/commands` live in a plain text input because "the multiline editor cannot intercept Enter" | `ai.rs:632` | **pending** | Needs verification against `on_input_key` (`el/input.rs:395`, returns `bool` — can swallow Enter). Possibly a wrong claim; re-check before scheduling. |

### CHANGELOG gaps — resolved (2026-12-23 wrap-up)

`CHANGELOG.md` [Unreleased] previously had no entries for these already-landed commits; all of them are now registered under Added/Changed/Fixed in this wrap-up:

- `f220049` feat(app): anchored popup menus, hover states, motion polish
- `135b8b0` feat(app): unified row hover tint and notebook entry points
- `30e4df8` feat(app): match EdgeEver layout geometry
- `3b848d5` feat(app): accent color picker in settings
- `7561dac` feat(app): markdown editor toolbar
- `e93c791` fix(app): show the All Notes label on the tree root row
- `272fba4` docs: audit lazy approximations and unverified rune claims (BACKLOG entries)
- `28b546d` fix(app): real search inputs and working notebook creation
- `7e2fc8a` feat(app): svg toolbar icons, checkbox tasks, themed popup style

### BACKLOG structure note

Sections above are retained as-is; the two new audit sections were appended rather than restructuring existing tables, so prior issue links and phrasing remain stable. The "Known Gaps" upstream table was audited in place (rows 14–15 above) rather than rewritten.

### Reconciled entries (2026-12-24)

Stale backlog rows were re-checked against the code and retired or reworded in place (not silently deleted — each records its verdict here):

- **Ctrl+K unbound (no search box yet)** — removed from "UX polish". Delivered: `ShortcutDef { label: "Ctrl+K", bound: true }` (`lib.rs:216`), the chord toggles the path-search panel (`lib.rs:290`), and the full search modal is implemented (`lib.rs:6645`); CHANGELOG [Unreleased] records "Live sidebar and list-pane search … Ctrl+K keeps its overlay semantics".
- **Language selector is a placeholder (no i18n runtime)** — removed. The selector writes `Settings.lang` (`lib.rs:4518–4525`) and every user-visible string resolves through `i18n::tr(lang)` at render time (`lib.rs:1955–1956`, `i18n.rs:808`): a real EN/ZH runtime dictionary, not a stub.
- **Tab width option placeholder** — removed. `Settings.tab_width` feeds `El::mono_tab_columns` on the editor's mono runs (`lib.rs:6252–6259`) and the markdown block renderer (`render_block`, `lib.rs:3695+`).
- **Sync interval option placeholder** — removed. `Settings.sync_interval` maps through `interval_secs` (`lib.rs:1261`) into the sync ticker's `AtomicU64` (`lib.rs:1867`, updated live at `lib.rs:3193`).
- **WYSIWYG editor (M2 deferred)** — kept in the deferred list but annotated as delivered ahead of schedule (route C phases 1+2 in CHANGELOG; `Settings.wysiwyg` wired at `lib.rs:6194`). `docs/design.md` still places WYSIWYG in M2, so the item was not deleted.
- **Shortcut runtime-label gap (Known Gaps row)** — reworded: `Chord::label_on` exists in rune (`rune-el/src/input/chord.rs:379`) and switches per `KeyPlatform`; the actual gap is app-controlled label override (locale choice), not a missing API.
- **Verified still valid, kept as-is**: favicon/head-meta upstream gap, toolbar hit-rate anomaly (still desktop-unverified), trash single-item hard delete (`Ctx::TrashItem` menu offers only restore, `lib.rs:5786–5788`; only whole-trash purge exists, `lib.rs:2638`), serif SimSun synthetic-bold gap, and the rest of the Operational/Bug sections. (The editor a11y label item is resolved — see below.)

### Editor a11y labels — resolved (2026-12-24)

The "Editor text field has no accessible name" item was fixed: all unnamed `text_input`s in `crates/app/src/lib.rs` now carry an `El::label` accessible name sourced from the i18n dictionary (`crates/app/src/i18n.rs`, EN/ZH), clearing the rune debug a11y warning ("text field has no accessible name"). Covered inputs and their label keys:

- Editor main input `editor-input` → `editor_input_label` ("Note editor" / 「笔记编辑器」), `lib.rs:6263`.
- Ctrl+K path-search input `search-input` → `search_input_label` ("Search notes" / 「搜索笔记」), `lib.rs:6690`.
- Sidebar notebook filter `search-tree-input` → `tree_filter_input_label` ("Filter notebooks" / 「筛选笔记本」), `lib.rs:5140`.
- List-pane filter `list-search-input` → `list_filter_input_label` ("Filter notes" / 「筛选笔记」), `lib.rs:5466`.
- Rename dialog input `rename-input` → `rename_input_label` ("New name" / 「新名称」), `lib.rs:6118`.
- New-notebook dialog input `mkdir-input` → `mkdir_input_label` ("Notebook name" / 「笔记本名称」), `lib.rs:6160`.

Verified: `cargo test -p noter-app` 73/73 green, `cargo check -p noter-app` and `--target wasm32-unknown-unknown` both warning-free for `crates/app` (remaining warnings are pre-existing `.verify/rune` ones).


### Desktop acceptance fixes: accent-derived interaction colors + settings readability (2026-12-24)

User desktop-acceptance feedback (two regression items + one readability request), fixed in this batch:

- **Interaction colors regress to accent tracking**: the earlier redesign had frozen selection / hover as fixed warm neutrals; the user expects them to follow the accent color (user preset included). 	heme.rs now derives both at the end of ffective_tokens (derive_interaction_colors), after accent overrides settle: hover = accent alpha 0.08 (light) / 0.10 (dark); selection = opaque accent tint, accent mixed 15% toward the page background (light) / 22% (dark). Verified against every accent preset: hover wash stays subtle over any pane surface and selection keeps the accent hue (OKLab dHue < 35 deg or chroma < 0.015), with text over a selected row at 6:1+ (dark) / 12:1+ (light). Tests rewritten: interaction_colors_follow_accent + interaction_colors_track_accent_override.
- **Server address row click-through**: input_row rows are real text inputs; the row body now carries on_press -> Tx::focus(input-key) so clicking anywhere on the row lands the caret in the field (pointer clicks draw no focus ring).
- **Explanatory lines are visually distinct from interactive rows**: new shared 
ote_row / 
ote_row_with_icon builders (settings.rs): 11 px secondary-colored text, compact min-height (28 px vs 64 px), one small info icon, NO hover wash or press affordance. All explanation/info rows converted: conflict policy, server hint, sync status, last-sync time, conflict-file list, plugins empty/note/error, login error, account status, AI key state, shortcuts list, about version/description. The conflict-policy copy now names the .conflict.md convention explicitly (EN/ZH).

Verified: cargo test -p noter-app 79/79 green; cargo check -p noter-app and --target wasm32-unknown-unknown both warning-free for crates/app (remaining warnings are pre-existing \.verify/rune\ ones). Not committed (lead session decides).
