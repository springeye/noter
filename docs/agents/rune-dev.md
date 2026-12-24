# Rune Framework Dev Guide (pinned rev `02cee232`)

Verified capabilities, traps, and testing recipes for developing against the rune framework
(source locked read-only in `.verify/rune/`, commit `02cee232`). Every claim below was checked
against the pinned source; the "Unverified-claim audit" section in `docs/BACKLOG.md` documents
six earlier "rune lacks X" claims that were overturned. **Before asserting "rune has no X",
search `.verify/rune` and cite a file path + line in the task report** (see Ground rules).

## A. Capability index (verified, with source paths)

### Anchored popup menus
- `Cx::popup_menu` (`crates/rune-el/src/popup_menu/mod.rs:98`, `popup_menu_erased` at :120):
  native anchored context menu with an `on_pick` callback receiving `Some(id)` on pick or
  `None` on dismissal.
- **Desktop only.** `popup_menu_supported()` (`crates/rune-shell/src/popup_menu/mod.rs:72`) is
  true only for win32/macOS shells. On wasm the callback receives `None` / the runtime falls
  back (`crates/rune-runtime/src/runtime/input/popup_fallback.rs`); noter uses a centered
  modal card as the wasm fallback (`crates/app/src/lib.rs`, `popup_menu_supported` gate).
- `PopupMenuStyle` (`crates/rune-el/src/popup_menu/style.rs:27–66`): `background`, `text`,
  `muted`, `separator`, `highlight`, `font_family`, `font_size`, `line_height`, `padding`,
  `corner_radius`, `item_corner_radius` are all configurable. Read the module header note:
  the style is consumed by the **web presenter**; the win32/macOS native presenters draw
  system menus and ignore it.

### Hover / press paint and motion (no view commits on pointer movement)
- `crates/rune-el/src/el/visuals/interaction.rs`: `hover_fill` (:41), `press_fill` (:53),
  `hover_border` (:65), `hover_brightness` (:108), `hover_scale` (:143), `press_scale` (:160).
- `crates/rune-el/src/el/visuals/motion.rs`: `hover_motion(enter, exit)` (:396),
  `press_motion(down, up)` (:439), `hover_motion_within` (:467) for subtree defaults.
- Do **not** wire `.on_hover_change` to state for visual feedback — that commits the full view
  on every hover transition. Paint-only `hover_*` / `press_*` is the intended path.

### SVG icons
- `el::icon(i: impl Into<IconSource>, size: f32)` (`crates/rune-el/src/el.rs:507`).
- `IconSource::Dynamic(OwnedIcon)` (`crates/rune-text-types/src/icon/mod.rs:386`);
  `OwnedIcon::from_restricted_svg(name, raw_svg)` (`crates/rune-text-types/src/icon/mod.rs:49`,
  via `rune-core/src/svg_sanitize/mod.rs:334` `admit_icon_svg`) validates a plain-geometry
  whitelist and rasterizes it. Full-document SVG also exists (`rune-image/src/svg.rs`).
- noter precedent: `crates/app/src/icons.rs` loads hand-drawn 16×16 restricted paths once and
  tints via `El::color`.

### rune-kit controls
- `Checkbox::new(checked).label(...).on_toggle(...)` with `indeterminate` and tokens
  (`crates/rune-kit-core/src/controls/checkbox.rs:18`).
- Full `Tree<S, T>` widget: expansion, `.checkboxes(...)`, `.leading(...)`, file-tree icons
  (`crates/rune-kit-core/src/tree/view.rs:577`, `tree/item.rs`, `tree/file_tree.rs`).

### Text editing
- `TextEdit` selection API (`crates/rune-edit/src/multi_caret.rs:157` `carets()`; `lib.rs`:
  `set_selection(anchor, focus)` :743, `insert` :764, `line_range` :775) — programmatic edits
  and selection control.
- Live input: `El::on_input_change(f: Fn(&mut S, &mut Tx))` (`crates/rune-el/src/el/input.rs:311`)
  fires per edit; `on_input_key` (:395) returns `bool` and can swallow keys (e.g. Enter).

### Misc
- Tooltips: `El::help(text)` (`crates/rune-el/src/el/help.rs:289`); shortcut keycaps via
  `Shortcut::keycaps()` / `menu_keycaps()` (`crates/rune-text-types/src/shortcuts/keys.rs:269–298`).
- Dashed borders: `border_dash(dash, gap)` / `border_dash_phase(phase)`
  (`crates/rune-el/src/el/visuals/paint.rs:101–107`).
- Looping animation: `LoopSpec` (`crates/rune-motion/src/looping.rs:40`) with `El::looping(...)`
  (opacity/slide loops; Reduce Motion handled by rune). Precedent: noter's pulsing sync dot.
- Exit transitions: `child_exit` / `child_exit_motion` / `child_exit_opacity_motion`
  (`crates/rune-el/src/el/child_exit.rs:17,44,71`).
- Motion springs/pulse: `pulse` (`crates/rune-motion/src/scene/props.rs:87`).

## B. Traps (each with source evidence)

1. **`TextStyle::lh()` is absolute points, not a multiplier.** `pub const fn lh(self,
   line_height: f32)` (`crates/rune-core/src/tok.rs:135`) sets the field directly; passing
   `1.2` gives a 1.2 pt line. Pass pt values (e.g. `16.0 * 1.4` if you want a ratio of size).
2. **`El::absolute(x, y)` positioning does not include block-flow rules.** Out-of-flow
   resolution walks **static ancestors** until the root, a non-static ancestor, or a
   `contain` boundary — see `resolves_here` (`crates/rune-layout/src/solver/oof.rs:69`,
   applied at :271 and :524). An absolute backdrop inside a flow row resolves against that
   row, not the window. Mount overlays at the root of the view tree (noter's
   `overlays_mount_at_the_root_without_hosts` test exists precisely for this).
3. **`.modal(true, ...)` intercepts input outside the modal element.** Focus-trap machinery
   (`crates/rune-el/src/el/focus/modal.rs:71–81`) blocks clicks/keys outside the marked
   subtree. A modal element that is *not* mounted at the root (e.g. inside an off-screen or
   collapsed container) silently swallows all input → looks like the app froze ("fake
   freeze"). Mount modal/floating layers at root level.
4. **Windows rune windows are NOACTIVATE / two-window structured.** The render surface is a
   separate `WS_EX_NOACTIVATE` "Rune Event Target" window (`crates/rune-window/src/win32/
   event_loop.rs:464`, `state.rs:543`) plus the app's host window. `SetForegroundWindow`-
   based foreground detection and activation assumptions break: the foreground window is
   often the render target, not the main window. Don't gate behavior on
   `GetForegroundWindow() == main_hwnd`.
5. **`popup_menu` is unavailable on wasm.** `popup_menu_supported()` is desktop-shell only
   (`crates/rune-shell/src/popup_menu/mod.rs:72`); the `on_pick` callback receives `None`
   there. Always keep a fallback path (noter uses a modal card).

## C. Headless testing (no GUI window)

Three tiers, cheapest first. Tests live in the `tests` module of `crates/app/src/lib.rs`;
run with `CARGO_TARGET_DIR=target-app` (see AGENTS.md commands).

### Tier 1 — headless input-driven runtime (`rune::Runtime` + input API)
`Runtime` exposes the full input surface without any window:
`pointer_move(x, y)`, `pointer_down(x, y)`, `pointer_up(x, y)`, `wheel(x, y, dy)`,
`hit_regions()` and friends (`crates/rune-runtime/src/runtime/input/api.rs:59,98–99,157,155`).
Combined with `rt.frame(t)` and `rt.update(|s, tx| ...)`, this gives interaction-level E2E
tests **and** animation convergence assertions with no GUI.

Reference patterns in rune itself:
- `crates/rune/tests/runtime_input.rs` (integration harness wiring),
- `crates/rune/tests/runtime_shim/root.rs` + `runtime_uses.rs` (how tests mount the runtime
  and modules),
- `crates/rune/tests/support/mod.rs:23–35` (click/drag helper built on `pointer_move/down/up`),
- many usage sites: `crates/rune/tests/integration/titlebar_action_compat.rs:22–34`,
  `crates/rune/src/input/window_event_tests.rs:537`.

### Tier 2 — `RUNE_GUI_TESTS=1` gui_harness suite
Real-window tests in `crates/rune/tests/gui_harness/` (windows accessibility, overlay soak,
wayland geometry, …) gated on `RUNE_GUI_TESTS` (`crates/rune/tests/harness_support/mod.rs:104`).
Skipped silently unless the env var is set. Use only when the behavior genuinely needs a
live window host; keep such tests in rune, not noter, where possible.

### Tier 3 — pure view-build assertions
Construct `rune::Runtime::new(state, view, (w, h), rune::Env::new(true, 1.0))`, drive
`frame(0.0)` + `update(...)`, and assert on `rt.elements()` keys/geometry. noter precedent:
`overlays_mount_at_the_root_without_hosts` (`crates/app/src/lib.rs:6147`) — mounts an
overlay, asserts element keys appear/disappear. Good for mount/unmount, key presence, and
layout-structure regressions.

### Recipe (noter)
```rust
// crates/app/src/lib.rs, tests module
let mut rt = rune::Runtime::new(State::demo_state(), view, (800.0, 600.0), rune::Env::new(true, 1.0));
rt.frame(0.0);
rt.pointer_move(100.0, 50.0);       // hover
rt.pointer_down(100.0, 50.0);       // press
rt.pointer_up(100.0, 50.0);         // release -> on_press handlers run
rt.frame(0.0);
// assert on state via rt.update / rt.elements(), or on animation settle via more frames
```
Run: `cargo test -p noter-app` style invocations with `CARGO_TARGET_DIR=target-app`
(match AGENTS.md conventions). No window is created; safe in CI.

### Automated UI inspection (measured 2026-12-24)

**Do not build agent-driven click automation on desktop.** PostMessage-injected clicks
(`WM_LBUTTON*`) are not accepted by rune (injected `WM_MOUSEMOVE` hover paint works, button
clicks do not fire); real mouse clicks that hit the window produce no observable UI state
change either; and the NOACTIVATE two-window design defeats `SetForegroundWindow`/foreground
detection (see Trap 4). `PrintWindow(PW_RENDERFULLCONTENT)` window capture still works and
remains usable for static visual checks.

**wasm in a real Chrome (verified 2026-12-24 PM).** Re-tested the release wasm (22MB, static
dir `target/web-inspect` + `python -m http.server`) in a real Chrome with an isolated
user-data-dir profile. Findings:

1. **The wasm build is not broken.** The app fully boots and renders in real Chrome — the
   three-pane UI, lists and editor all work.
2. **Startup is extremely slow.** Even on a local static server, page load to first paint is
   ~3-4 minutes (fonts are fetched only after the wasm download completes; server log
   timestamps confirm). The earlier "stuck at Loading >10 minutes" in the OpenCode embedded
   browser was the same slow startup amplified by background-tab throttling — not a platform bug.
3. **The Service Worker caches static assets.** Refreshing in the same profile produces no
   new requests in the server log (SW offline hits). Use a fresh `user-data-dir` to bypass.
4. Remaining caveats: `target/web-inspect` is a pre-redesign build — re-run wasm acceptance
   after rebuilding to see the new theme; click-driven in-browser inspection is still
   unverified (the window was closed mid-test) and can be re-tested later if needed.

**Reliable UI verification today =** ① headless runtime tests (animation convergence / state
assertions, section C above); ② `PrintWindow` screenshots checked statically; ③ human HITL
(user operates, agent audits screenshots).

## D. Ground rules

- **Never claim "rune lacks X" from memory.** `rg` `.verify/rune` first (start with
  `.verify/rune/docs/api-index.md` — a generated flat index of all public `El`/`Cx`/`Tx`/
  `App` methods; `rg <name> .verify/rune/docs/api-index.md`). Cite file path + line number in
  the task report. The BACKLOG audit found six such claims were wrong (SVG icons, dashed
  borders, pulse animation, live text filtering, checkbox, popup styling).
- **Graphical verification: prefer `PrintWindow` with `PW_RENDERFULLCONTENT`** (window-level
  capture). Full-screen screenshots get polluted by always-on-top floating windows (rune
  overlays are topmost tool windows on Windows — see `crates/rune-host/src/host/win32/
  overlay_window.rs:372–373`).
- **Input injection — know the risks, order your options.** Measured 2026-12-23: posted
  input messages (`PostMessage`/`SendMessage` `WM_KEY*`/`WM_LBUTTON*`/`WM_MOUSEMOVE`) and
  `PrintWindow`'s `WM_PRINT` leave lingering messages in the thread queue; rune-host's
  `input_waiting()` (`.verify/rune/crates/rune-host/src/window/win32/post_frame.rs:31`,
  `PeekMessageW` with `hwnd = null`) then sees "input waiting" every turn →
  `ControlFlow::Poll` forever → 100% single-core spin (see BACKLOG "Hover spin"). Real
  mouse input (`SetCursorPos` + `mouse_event`, guarded by a `WindowFromPoint` check that
  the point is still over the target window's process) was tested and does **not** trigger
  the spin. Preferred order: headless `Runtime` driving > real mouse with the process
  guard > `PostMessage` (keyboard only, or with full awareness of the spin risk). Avoid
  unguarded `SendInput`/cursor moves — they move the user's real cursor and race with focus.

## E. Known upstream issues

Tracked in `docs/BACKLOG.md` → **Bug investigations (open)**:

- Maximize/restore click-freeze on Windows (clicks dead after native titlebar maximize;
  deferred by decision 2026-12-23 — see BACKLOG for investigation notes and hypotheses).
- Hover idling investigation — see BACKLOG (placeholder; the lead session fills in the
  conclusion once fixed).
