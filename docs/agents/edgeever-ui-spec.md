# EdgeEver UI Specification (audited from `.verify-edgeever/`)

Audited read-only against the shallow clone at `.verify-edgeever/` (commit HEAD at audit time, 2026-12-23).
All values below are quoted from source paths. Items that could not be located in source are marked **unknown**.
Scope: `apps/web/src` (React + Tailwind v4 + shadcn/ui + Radix; the Electron desktop app `apps/desktop` hosts this same web UI). Tailwind v4 theme is declared in CSS via `@theme inline`, not a `tailwind.config` file.

---

## 1. Design tokens

Primary source: `apps/web/src/styles/globals/theme-tokens.css` (light `:root` block L287–400, dark `:root.dark` block L411–504). Pane colors live in the same file; workspace shell usage in `apps/web/src/styles/globals/workspace-shell.css`.

### 1.1 Workspace pane surfaces (hex, both themes)

| Token | Light | Dark |
|---|---|---|
| `--workspace-canvas` (app background) | `#eef0f2` | `#121315` |
| `--workspace-sidebar` (column 1) | `#ebedf0` | `#17181a` |
| `--workspace-memo-list` (column 2) | `#f5f6f7` | `#1d1e20` |
| `--workspace-editor` (column 3) | `#fcfcfd` | `#222325` |
| `--workspace-divider` | `#e3e5e8` | `#323437` |
| `--workspace-memo-divider` (list row separators) | `#e8eaed` | `#383a3d` |
| `--workspace-selection` (list selected row) | `#e4e7ea` | `#333638` |
| `--workspace-sidebar-selection` (tree selected row; scoped over sidebar) | `#dde0e5` | `#333638` |
| `--workspace-hover` | `color-mix(in srgb, sidebar 40%, white)` | `color-mix(in srgb, sidebar 90%, white)` |

### 1.2 shadcn semantic tokens (HSL triplets, `--background` etc.)

| Token | Light | Dark |
|---|---|---|
| `--background` | `0 0% 96%` | `0 0% 7%` |
| `--foreground` | `213 13% 16%` | `0 0% 87%` |
| `--card` / `--popover` | `0 0% 100%` / `0 0% 100%` | `0 0% 12%` / `0 0% 13%` |
| `--primary` | `213 13% 16%` (dark charcoal) | `0 0% 92%` |
| `--secondary` | `0 0% 96%` | `0 0% 18%` |
| `--muted` | `0 0% 95%` | `0 0% 18%` |
| `--muted-foreground` | `0 0% 40%` | `0 0% 63%` |
| `--accent` | `210 16% 89%` | `0 0% 18%` |
| `--destructive` | `0 84.2% 60.2%` | `0 72% 51%` |
| `--border` / `--input` | `0 0% 88%` | `0 0% 23%` |
| `--ring` | `213 12% 24%` | `0 0% 75%` |

### 1.3 Brand green (single-use)

`--brand-green: #16a06e` (hover `#12845b` light / `#24b986` dark; full 50–950 ramp in theme-tokens.css L293–309 and L485–503). Per the cloned repo's own brand rule (`.verify-edgeever/AGENTS.md` 品牌视觉规范), brand green is used **only** for the "New note" primary button (`.edgeever-create-memo-icon`, gradient `135deg #36d98e → #12c578`, `workspace-shell.css` L129–136); every other control is neutral charcoal/slate.

### 1.4 Text colors (Tailwind slate scale, redefined as RGB triplets)

Light: slate-950 `36 41 47`, slate-900 `42 48 55`, slate-800 `54 60 68`, slate-700 `64 64 64`, slate-600 `82 82 82`, slate-500 `115 115 115`, slate-400 `166 166 166` … Dark: inverted (slate-500 `161 161 161`, slate-950 `244 244 244`). UI text reads `text-slate-950` (primary), `text-slate-700` (rows), `text-slate-500` (secondary), `text-slate-400` (tertiary/timestamps).

### 1.5 Radius / spacing / type / shadow

- Radius: `--radius: 0.5rem`; `--radius-lg = var(--radius)`, `md = radius−2px`, `sm = radius−4px`; mobile sheet `10px` (theme-tokens.css L9–16). In practice: tree/list rows and buttons `rounded-md` (6px), memo cards `rounded-lg` (8px), create-note container `rounded-xl`, pills `rounded-full`.
- Shadows: `--shadow-panel: 0 1px 2px rgb(42 48 55/0.05), 0 16px 40px rgb(42 48 55/0.07)`; `--shadow-sm: 0 1px 2px 0 rgb(0 0 0/0.05)`. Dropdowns/menus `shadow-md`; mobile memo cards `0 4px 16px rgba(15,23,42,0.045)`.
- Spacing scale is Tailwind default (4px base). Fixed density knobs: `--spacing-mobile-control: 36px`, `--spacing-mobile-touch: 44px`, `--spacing-mobile-fab: 52px`, `--spacing-mobile-bottom-nav: 52px`.
- Fonts: UI `--font-sans: -apple-system, BlinkMacSystemFont, "Segoe UI", Inter, ui-sans-serif, system-ui, sans-serif`; mono `--font-mono: "JetBrains Mono", "Fira Code", ui-monospace, …`.
- Type hierarchy (observed classes): page title `text-sm font-semibold leading-5` (`lib/workspace-ui.ts` `WORKSPACE_PAGE_TITLE_CLASSNAME`); editor title input `text-sm sm:text-base font-semibold` (`MemoTitleInput.tsx`); body text `text-xs` (12px) in tree/list/menus; memo card title `text-[14px]` preview / `text-[13.5px]` compact, `font-semibold tracking-[-0.012em]`; memo excerpt `text-xs leading-relaxed`.

---

## 2. Three-pane layout

Sources: `workspace-shell.css` L67–269, `lib/app-preferences.ts` L23–34, `hooks/useWorkspacePaneResize.ts`, `components/WorkspaceApp.tsx` L754, 815–821.

- Grid (≥1024px, all three panes): `grid-template-columns: var(--notebook-sidebar-width) var(--memo-list-width) minmax(0,1fr)`. Variants: `--single-right` (sidebar + 1fr), `--memo-and-editor` (list + 1fr), `--focus` (single 1fr).
- Sidebar width: default **240px**, min **180px**, max **420px** (`DEFAULT/MIN/MAX_NOTEBOOK_SIDEBAR_WIDTH_PX`); CSS fallback `clamp(180px, 17vw, 260px)`. Collapsed (rail) width: **56px** (`3.5rem`, `--sidebar-collapsed` class). Persisted in localStorage key `edgeever.notebookSidebarWidth`.
- Memo list width: default **360px**, min **300px**, max **800px**; clamped so editor keeps ≥ **640px** (`MIN_EDITOR_WIDTH_PX`); max shrinks to viewport minus sidebar minus 640. Key `edgeever.memoListWidth`.
- Both columns are drag-resizable: 6px-wide hotspots (`w-1.5` = 6px, `cursor-col-resize`, hover `bg-slate-300/70`) implemented in `components/workspace/WorkspaceSidebarAndList.tsx` L271, L453; pointer-drag logic in `useWorkspacePaneResize.ts`. Editor is not directly resizable (absorbs remainder). No double-click reset for sidebar; memo list has a reset-to-default action.
- Collapse: sidebar collapses to the 56px icon rail via a footer button (`SidebarCollapseButton`, `ChevronsLeft/Right` icon) with a keyboard shortcut label; there is no automatic width threshold collapse.
- Dividers: 1px borders colored `--workspace-divider`; no drop shadows between panes; body background `--workspace-canvas`.

## 3. Sidebar (notebook tree)

Source: `components/NotebookPane.tsx`, `components/NotebookTreeItem.tsx`, `components/notebook-pane/SidebarPrimitives.tsx`.

**Top area (desktop, expanded):**
1. Secondary shortcuts nav: grid of icon buttons `grid-cols-2 sm:grid-cols-3 lg:grid-cols-5`, `gap-0.5 px-2 py-1`, border-b — Tags / Assets / Templates / Plugins / Trash (trash has hover-revealed "Empty trash" flyout).
2. Create-note split button: container `rounded-xl border shadow-[0_4px_12px_rgba(15,23,42,0.05)] h-10`, left segment = 28px round brand-green gradient circle with Plus icon + label `text-xs font-semibold text-slate-950` ("New note"); right segment "More types" `ChevronDown` opens `w-60` dropdown of note kinds. Rail mode: 32px round green FAB + separate grid icon button.
3. Nav buttons: "All notes" (`LayoutList`), plugin entries, optional "Shared with me" (`Users`). Row: `h-9 rounded-md px-3 gap-3 text-xs font-medium`, active `bg-[--workspace-sidebar-selection] text-slate-950`, hover `bg-slate-50`.
4. Tree section header: label row with Notebook icon + "Notebooks", collapsible; right side hover-revealed 24px icon buttons: New notebook (`BookPlus`) and sort (`ArrowDownWideNarrow`, dropdown `w-36` with checkbox items: name asc/desc, note count, custom).
5. No search box in the sidebar itself (search lives in the memo list header); **unknown** if a sidebar filter exists elsewhere.

**Tree row (`NotebookTreeItem`):**
- Row: `h-9 rounded-md px-2 gap-1 text-xs transition-all duration-200`, indent `paddingLeft: 8 + depth*14 px` (no hierarchy guide lines).
- Expand arrow: `ChevronDown h-4 w-4`, rotates `-90°` when closed, inside a `h-6 w-5` button; leaf rows render a matching spacer. 
- Content: notebook icon/color chip (`NotebookAppearanceContent`, per-notebook color), public `Globe` badge, note count `tabular-nums text-slate-400` (parent rows show "direct/total" split when descendant-notes pref off).
- Selected: `bg-[--workspace-sidebar-selection] font-medium text-slate-950`; hover: `bg-slate-50`; count turns `text-slate-500` on hover.
- Row actions: `MoreHorizontal` 24px button, `hidden group-hover:flex` (always visible on touch); opens `w-44` motion menu (`absolute right-0 top-8`, `rounded-md border bg-card p-1 shadow-lg`).
- Context menu (`ContextMenuContent w-48`), order: New sub-notebook (`Plus`) → Import Markdown (`FileUp`) → Rename (`Pencil`) → Copy ID (`Copy`, disabled while pending sync) → Appearance (`Palette`) → Hide/show from All notes (`Eye`/`EyeOff`) → Share (`Share2`) → separator → Delete (`Trash2`, `text-rose-700`; inbox shows a disabled hint instead). Same order in the ⋯ menu.
- New notebook interaction: opens a dialog (rename-style overlay; `onCreateNotebook(parentId)` then dialog) — **exact dialog styling in `WorkspaceDialogs.tsx`, not line-audited**.
- Drag & drop: rows draggable; drop indicator = 3px `bg-slate-400 rounded-full animate-pulse` line at top/bottom (before/after) or `ring-2 ring-slate-300` + `bg-slate-100` for "inside"; hovering a closed parent with children for **520ms** auto-expands it (`NOTEBOOK_DRAG_EXPAND_DELAY_MS`); sidebar auto-scrolls near edges (56px edge zone, max 18px/frame). Dropping memos onto a notebook moves them. Custom order sets sort mode to "custom".
- Keyboard: ArrowUp/Down move focus, ArrowRight/Left expand/collapse, `*` expands siblings, Home/End jump.
- Footer: profile row (`CircleUserRound h-9` + text-xs) with update-dot badge, collapse button, and (web only) a Downloads dropdown. Collapsed rail: `w`-narrow icon column, green FAB on top, nav icons with right-side tooltips, profile + expand at bottom.

## 4. Note list (memo list)

Sources: `components/MemoListPane.tsx`, `memo-list/MemoListHeader.tsx`, `components/MemoCard.tsx`, `lib/memo-list-virtual.ts` (referenced), `lib/app-preferences.ts`.

**Header** (`MemoListHeader`, desktop `lg:py-3 px-4`):
- Title block: back chevron (in trash/shared/tag scopes) + page title (`text-sm font-semibold`), subtitle line `text-xs text-slate-500`: context label · "N notes" (shows `visible / total` when filtered).
- Search box: full-width pill, `h-9` (36px, `--spacing-mobile-control`; `rounded-md` on desktop, `rounded-full` on mobile), background `color-mix(sidebar 62%, memo-list)` (active: 78%), transparent border until focused/active → `--workspace-divider`; `Search` icon + input `text-sm`, clear `X` button; Esc clears.
- Right controls: ⋯ menu (`w-52`) with: Select notes, Filter submenu, Sort submenu (updated desc/asc, created, etc.), View submenu (Preview list / Compact list), optional "hide row pages", "show description" (compact), manual Sync, Empty trash (trash view). All items `h-9 text-xs`.
- Active-constraint banner: `rounded-md bg-slate-100 px-3 py-1.5 text-xs` showing search/filter result count + Reset.

**List body**: scroll container `p-3 lg:px-2 lg:py-2`, virtualized (@tanstack/react-virtual). Two densities:
- Preview (default): card `min-h-[132px]`, padding `px-4 py-3.5`; desktop rows separated by 1px `--workspace-memo-divider` bottom border (class `edgeever-memo-divider`), `lg:my-0.5 lg:rounded-lg` with transparent borders (card look only on mobile/touch where `shadow-[0_4px_16px_rgba(15,23,42,0.045)]`).
- Compact: `min-h-[52px]` (44px without description), title row + optional one-line description; hover action buttons float `absolute right-1.5 top-1.5` on a white `rounded-md ring-1` chip.

**Card content (preview)**: title row `text-[14px] font-semibold text-slate-950` with amber pin star (`fill-amber-400`); excerpt `line-clamp-2 text-xs leading-relaxed text-slate-500 min-h-10`; meta row `mt-3.5 flex gap-2`: time (`text-xs text-slate-500`; "HH:MM" today, "Yesterday", else numeric date), connector badges, owner chip, first 3 tags as `#tag text-slate-400`. Compact: single 13.5px title line with time right-aligned, + optional `text-xs` line with summary (≥50% width) and up to 2 tags.
- Special types render icon + counts (diagram nodes/edges, table records/fields) instead of excerpt.

**Selection/hover**: selected → `bg-[--workspace-selection] border-[--workspace-divider]`; checked (selection mode) → `bg-slate-50 ring-1 ring-slate-200`; hover (desktop) → `bg-[--workspace-hover]`; transition `duration-200`. Selection checkbox appears when selection mode / Ctrl-hover: 24px round, checked = `bg-slate-700 text-white`. Ctrl/Cmd+click toggles, Shift+click range-selects, long-press (520ms, 14px tolerance) selects on touch.
- Hover actions (preview): right-side vertical stack (`mr-2 mt-3 flex-col`), ⋯ (context menu) + delete (`hover:bg-rose-50 hover:text-rose-700`); opacity 0 → 1 on row hover, `duration-200`.
- Empty state: dashed `border-slate-300 bg-card rounded-md px-4 py-9 text-center`, title `text-sm font-semibold`, description `text-xs max-w-[260px]`, "New note" solid button; copy (en): "From your notes to your ideas" / "No notes yet" + "Create a note first…" (packages/shared/src/i18n/en-US.ts L424, L2730).
- Drag: cards draggable to tree (desktop only), custom drag preview label; sort modes and density persisted in localStorage.

## 5. Editor

Sources: `components/EditorPane.tsx`, `editor/EditorPaneHeader.tsx`, `components/EditorToolbar.tsx`, `editor/EditorPaneCanvas.tsx`, `styles/globals/editor-prose.css`, `styles/globals/editor-code-mermaid.css`, `components/MemoEditorChromeDensity.ts`, `components/MemoTitleInput.tsx`, `lib/workspace-ui.ts`.

**Mode**: WYSIWYG (TipTap/ProseMirror) with an explicit Markdown source mode toggle — `EditorViewMode = "rich" | "markdown"`, cycled by the first toolbar button (`FileText` ↔ `FileCode2`) and a configurable shortcut; no separate "preview" mode (WYSIWYG is the preview). Mobile uses a plain-text editor fallback.

**Header** (border-b `--workspace-divider`, top row `min-h-12 sm:min-h-9`):
- Row 1: title input (`MemoTitleInput`: `px-2 py-1 text-sm sm:text-base font-semibold`, hover `bg-slate-100/60`, focus `ring-1` slate-300, maxLength 160) + metadata row (notebook select, tag picker; compact-to-icons under width pressure per `workspace-shell.css` metadata-density rules) + optional linked-table chip.
- Status cluster (absolute right): character count `text-xs text-slate-400`; save status chip (`text-xs font-medium`, icons: `LoaderCircle` saving / `CircleAlert` error / `Pencil` unsaved / `Check` saved); upload state chip; then icon buttons `h-8 w-8` (`text-slate-500`, hover `bg-slate-100`): reading-style dropdown, focus mode (+width menu), share (`Share2`/`Globe`), connector status, and **⋯ more menu** containing note search/replace, history, phone preview, WeChat copy, copy note ID, duplicate, open in new window, export Markdown/HTML/PDF, image share, save as template, delete.
- Toolbar row (`EditorToolbar`, border-t `--workspace-divider`, row `px-3 py-2 sm:px-4 sm:py-0.5`, buttons `h-8 w-8 rounded-md text-slate-500`, active `bg-slate-200/80 text-slate-900`, dividers between groups, overflow collapse with ChevronDown "show more"):

| # | Button (icon) | Behavior |
|---|---|---|
| 1 | View toggle (FileText/FileCode2) | switch rich ↔ markdown source |
| 2 | Attachment (Paperclip) | file picker |
| 3 | Voice (Mic) | record & transcribe (rose when active) |
| 4 | External link (Link) | insert/edit URL link |
| 5 | Note link (Link2) | insert note reference |
| 6 | Math (Sigma) | inline/block formula dialog |
| 7 | Block style (Heading) | dropdown: Paragraph, H1–H6 (markdown mode: markdown theme picker, Palette icon) |
| 8–9 | Undo / Redo (Undo2/Redo2) | history |
| 10–13 | Bold / Italic / Strike / Inline code | inline marks |
| 14–16 | Bullet / Task / Ordered list (List/ListTodo/ListOrdered) | toggle; supports indent-wrap |
| 17 | Quote (Quote) | blockquote |
| 18 | Code block (SquareCode) | + language `Select w-32` when active |
| 19 | Mermaid (ChartNoAxesCombined) | insert mermaid code block |
| 20 | Whiteboard (PenTool) | embedded canvas |
| 21 | HR (Minus) | horizontal rule |
| 22 | Table (EditorTableMenu) | insert/edit table |

**Canvas** (`EditorPaneCanvas.tsx`): content column `max-width: var(--editor-content-max-width, 880px)` centered (`mx-auto`), reading gutter `px-[--editor-reading-gutter]` (1rem → 1.75rem → **6rem** at lg); optional outline drawer 300px (`--editor-outline-width`); focus mode constrains to `max-w-[1400px]` shell with per-width content max. Body typography (`editor-prose.css`): base `font-size: var(--editor-body-font-size, 1rem)`, `line-height: var(--editor-body-line-height, 1.65)`, `letter-spacing -0.005em`, paragraph spacing `--editor-paragraph-spacing: 0.35rem`, padding `8px 0 56px`; headings h1 `1.875em`, h2 `1.5em`, h3 `1.25em`, h4 `1.125em`, h5 `1.0625em`, h6 `1em`.
- Block styles: inline code = `bg #f3f4f6 rounded-4px padding 2px 6px font-weight 600, 0.875em`; pre/code block = `rounded-8px, border 1px slate-300/60, bg slate-50/75, padding 0.9rem 1rem` + floating copy button (top-right, `rounded-6px, 0.72rem`, blurred white); blockquote = **filled card** style `border-radius 8px, padding 0.75rem 1rem, bg #f3f5f7 (light) / white 5% (dark), no left bar`; task list = checkbox label + content grid, checked text dimmed; tables styled in `markdown-tables-dark.css` (dark-aware). Search highlights: `--search-match` yellow `rgb(254 240 138/.8)`, active amber (light) / brand-green tints (dark). Text selection `::selection = rgb(22 160 110/.18)` (light) / `.28` (dark).

## 6. Interaction checklist

- **Context menus**: tree row = section 3 list above; memo card = Open → Select → Pin/Unpin → Copy note ID → ⎯ → Move to notebook (submenu, indented by depth `12+depth*14px`) → Duplicate → ⎯ → Share → Notebook sites → Copy to WeChat → Export Markdown/HTML/PDF → Image share → Save as template → ⎯ → Delete (rose). Trash variant: Restore + Permanent delete only. Menu style: `rounded-md border bg-card py-1 shadow-md`, items `h-9 px-3 text-xs gap-2`.
- **Motion**: shared easings in `lib/motion.ts` — `contentEnter` opacity 0→1 + y 4→0, 150ms, ease `[0.22,1,0.36,1]`; `treeEnter` y −3→0, 160ms soft ease; `paneEnter` 180ms; `statusSettle` scale .88→1, 200ms; theme switch view-transition 180ms; tree rows and cards `transition-all duration-200`; arrow rotation 150ms ease-out; button hover colors 150–200ms; port/hover scale 1.12 @120ms (diagram only).
- **Tooltips**: shadcn Tooltip everywhere, `delayDuration=0`, project rule forbids native `title` (`.verify-edgeever/AGENTS.md`).
- **Drag**: notebook reordering (before/after/inside + 520ms auto-expand + edge auto-scroll); memo→notebook move with drag preview label; file drop onto list imports Markdown files; list memo drag desktop-only.
- **Keyboard (noter-relevant patterns)**: tree arrows/`*`/Home/End (section 3); list ArrowUp/Down navigation + Shift range select; Esc clears search; editor mode toggle shortcut configurable; window shortcuts in noter itself today: Ctrl+S/N/E/T/,/L/K (`crates/app/src/lib.rs` SHORTCUTS L151).
- **Long-press**: 520ms with 8ms vibration, 14px move tolerance (memo multi-select on touch).
- **Empty states**: list (section 4), trash ("No deleted notes" variants), shared-offline amber dashed banner; editor empty state component `editor/EditorPaneEmptyState.tsx` (**copy text not extracted**, unknown).

## 7. noter alignment map (EdgeEver ↔ noter today ↔ change needed)

noter current state: `crates/app/src/lib.rs` (three-pane rune UI, token table in `crates/app/src/theme.rs`, warm-cream/amber theme, native popup menus, desktop-only context menus).

| EdgeEver region | noter today | Change needed |
|---|---|---|
| Neutral charcoal palette, 4 distinct pane surfaces | Warm cream `#FFFBEB` bg, single `card`, amber accent (`theme.rs` L55–91) | Replace builtin tokens with section 1.1/1.2 values; add per-pane surfaces (sidebar/list/editor/canvas) + selection/hover/divider tokens |
| Brand-green single-use accent | Amber accent used broadly (`tk.accent`) | Restrict accent usage to primary "New note" control; green `#16a06e` only there |
| Sidebar 240px (180–420) drag-resizable + 56px rail collapse | Fixed-width tree pane, no resize/collapse (`lib.rs` layout) | Add width drag handle + persisted width + icon-rail collapse state |
| Tree rows: h-9, 14px/level indent, chevron, count, hover ⋯ menu | `TreeRow` list with plain rows (`build_tree` L337) | Match row height/indent/hover-reveal actions; add per-row count badge |
| Tree context menu (8 items incl. appearance/share/copy ID) | Native menu: new/rename/delete only (`ctx_popup_menu` L4766) | Extend items (import, copy ID, appearance equivalent optional) or keep minimal; at minimum match order & delete-armed confirm |
| Create-note split button (green FAB + type dropdown) | New-note via shortcut/Ctrl+N | Add split button in sidebar top; single green primary action |
| Memo list: header w/ pill search, sort/filter/view menus, virtualized 132px/52px densities | `Card` list with title/summary/date, `ListSort` updated/title (L474) | Add pill search styling, density toggle, sort menu parity, divider+selection tokens, hover action buttons |
| Memo context menu (17 items, exports/share) | Card menu: open/rename/delete; trash restore | Add pin/duplicate/move/export parity as noter features mature; adopt item metrics (h-9, text-xs, rose destructive) |
| Editor: TipTap WYSIWYG + markdown toggle, toolbar 22 buttons | rune `TextEdit`-based editor, own toolbar | Map toolbar order/icons; adopt 880px centered column, heading scale, blockquote-filled/code-card/task-list styles from §5 |
| Editor header: title inline, metadata row, save-status chip, ⋯ menu | Title/updated shown above editor (`editor_title`/`editor_updated`) | Add inline editable title (160 cap), char count, save status chip, overflow ⋯ menu |
| Motion: 150–200ms enter/hover, arrow rotation | `hover_in/hover_out`, `enter_in/exit_out` anims (L51–77) | Align durations/easings to motion.ts values |
| Menus: styled Radix menus (card bg, h-9 items, shadow-md) | Native popup w/ PopupMenuStyle mapping (theme_styled L4813) | Keep native menus but map tokens to new palette; web renderer already themed |
| Empty states w/ dashed cards + CTA | Basic empty lists | Add dashed-card empty states with copy per §4/§6 |
| Divider/hover tokens per pane | Single `border` token | Add `--workspace-*` equivalents to TokenTable (new fields) |

Items marked unknown above: sidebar search existence; notebook-create dialog exact styling; editor empty-state copy; memo-list virtualizer constants (file referenced but not read: `lib/memo-list-virtual.ts`).
