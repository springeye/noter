# WYSIWYG Markdown Editor on Rune — Implementation Path Assessment

M2 evaluation, document-only (no code changes). Based on: `docs/design.md`, the noter
app shell (`crates/app/src/lib.rs`), and the pinned Rune source under `.verify/rune/`
(`docs/api-index.md`, `crates/rune-edit`, `crates/rune-text-types/src/block.rs`,
`crates/rune-kit-core/src/markdown.rs`, `crates/rune-markdown`).

## 1. Current Baseline

### noter today (M1)

- Editor pane: a plain single `text_input` bound to a `TextEdit` in app state via
  `editor_lens()`; changes are observed through `TextEdit::content_revision()` and
  written back with a debounced writer thread.
- Preview pane: the same text is parsed by `noter-markdown` (comrak-style block/inline
  tree) and rendered as styled Rune elements (`render_blocks`), rebuilt on revision
  change.
- Layout: source + preview split pane, switchable to single pane. This matches the M1
  boundary in `docs/design.md`; WYSIWYG is explicitly deferred to M2.

### Rune text capabilities (verified against the pinned source)

What Rune gives us today:

- **Editing model (`rune-edit`)**: `TextEdit` with rich text marks
  (`Bold / Italic / Underline / Strike / Code / Link / Pill / Color`), undo history,
  multi-caret, IME, drag-and-drop text, HTML import/export (`from_html_with_images`,
  `to_html_with_images`), and a JSON edit-history codec.
- **Block model (`rune-text-types::Block`)**: the rich `text_input` already supports
  `Paragraph / Bullet(level) / Numbered(level) / Quote / Code / Heading(level) / Rule`.
  `El::indent_with_tab`, `El::code_block_style` (gutter line numbers, padding,
  spacing), `El::rich_style` (palette for inline marks and blocks) operate on this.
- **Inline atomic embeds**: `Mark::Pill` — caret steps over it, delete takes it whole;
  renderable as a chip or a replaced inline image (`pill_inline_image`). Inline only;
  there is **no block-level widget embedding** in `text_input`.
- **Display-only overlays**: `El::spans` / `El::decorations` (paint-only styled byte
  ranges, e.g. syntax highlighting), `El::line_fills` (full-width fills / left bars for
  code backgrounds), and — importantly — **`El::conceal(ranges)`**: hides byte ranges of
  the field's text without removing them from the authored string. This is the
  primitive a "markers disappear while typing" mode is built from.
- **Caret / selection**: full field caret & selection (colors, style, blink, drag
  selection), `El::on_input_selection` (anchor/focus change callback),
  `El::on_edit` binding, `El::reveal_caret_on_focus`, `Tx::select_all_text`,
  `Tx::text_selection` for selectable (read-only) text, and `El::selection_group`
  which unifies selection **across multiple selectable texts** (read-only
  cross-element selection; the editable equivalent does not exist).
- **Read-only Markdown rendering (`rune-kit-core::Markdown`)**: a mature streaming,
  cached, syntax-highlighted renderer (headings, GFM tables, task lists with
  `Markdown::on_task`, quotes, code fences, Mermaid, math). Not editable, but
  production-grade for the preview side.

Gaps relative to a true Markdown WYSIWYG:

- No Markdown ⇄ rich-`TextEdit` round-trip converter in Rune (rune-kit `Markdown` is
  render-only; `rune-edit` speaks HTML, not Markdown).
- No per-range font-size/face changes inside `text_input` (spans are paint-only), so a
  heading cannot visually become a large heading inside the field.
- No block-level embedded widgets (image blocks, Mermaid blocks, table widgets).
- No editable cross-block cursor model beyond the single field (which itself handles
  blocks fine inside one `text_input`).
- Tables are not an editable block type.

## 2. Route Comparison

### Route A — Rich TextEdit enhancement (Rune-native, aligned with upstream)

Build noter's WYSIWYG on Rune's own rich `text_input`: maintain the note as a
`TextEdit` with rich marks + `Block`s, and write a Markdown ⇄ rich-document adapter in
noter (comrak AST on one side, `TextEdit::from_parts` + marks + blocks on the other).

- **Work estimate**: adapter + round-trip fidelity tests ~15–25 person-days; missing
  pieces (image blocks, tables, per-block font styling) are upstream work — waiting or
  lobbying upstream, not implementable in noter.
- **Risks**: round-trip fidelity (Markdown constructs with no rich equivalent, e.g.
  nested emphasis edge cases, raw HTML, reference definitions); upstream API churn
  (apps pin `dev` revs, so churn is absorbed but semantics may move); block-level
  widgets and font-size styling depend on upstream priorities we do not control.
- **Upstream relation**: best possible alignment — everything we need is on the same
  axis Rune is already evolving (`Block` model, pills, HTML round-trip). Gaps we hit
  become upstream issues, not forks.
- **Milestones**: M2-A1 adapter + heading/list/quote/code WYSIWYG on the existing
  rich `text_input`; M2-A2 image-as-pill inline; M2-A3 tables & block widgets once
  (if) upstream lands them.

### Route B — Self-built block editor (Notion/Obsidian model)

Treat the document as a list of blocks, each block its own widget; noter owns the block
model, the cross-block cursor/selection, drag-reorder, and per-block rendering.

- **Work estimate**: 60–100+ person-days for a usable core (block model, cross-block
  caret and selection, keyboard nav, undo across blocks, IME at block boundaries),
  before tables/images/advanced blocks. This is the highest-cost route by a wide
  margin.
- **Risks**: reimplementing what `rune-edit` already solves (undo, IME, selection,
  a11y) inside a custom model; perpetual maintenance drag against Rune's own editing
  stack; a11y parity with Rune's native field machinery would have to be rebuilt.
  `El::selection_group` covers read-only cross-element selection only — the editable
  equivalent is exactly the hard part we would have to write.
- **Upstream relation**: adversarial. We would own a parallel editing stack while
  Rune evolves its own; divergence cost grows every release.
- **Milestones**: not recommended to start; if ever, only after Route A is proven
  insufficient by a shipped product, not on paper.

### Route C — Hybrid pseudo-WYSIWYG (source field + live overlay)

Keep the plain source `text_input` as the single source of truth, and add live
decorations: incremental Markdown parse on each revision → `El::conceal` the syntax
markers when the caret is outside them, `El::spans` for inline emphasis/link/code
coloring, `El::line_fills` + `El::code_block_style`-style fills for fences. Preview
stays available for full-fidelity rendering (headings at real sizes, tables, Mermaid).

- **Work estimate**: 15–25 person-days: incremental re-decoration on edit, caret-aware
  marker reveal (conceal only away from the caret, as VS Code / Obsidian source mode
  does), link click handling, task-checkbox toggling in place.
- **Risks**: styling ceiling — spans cannot change font size or face, so headings stay
  body-sized with only color/weight-ish paint effects; conceal needs careful
  caret-adjacency logic to avoid a "jumping" field; performance on very large notes
  needs incremental parsing (Rune's markdown cache/streaming ideas are a reference,
  but the decoration diff is ours). Low architectural risk: everything uses documented,
  stable Rune APIs today.
- **Upstream relation**: neutral-to-positive; consumes stable APIs, and benefits if
  upstream later adds per-range styling (which would let C graduate toward A).
- **Milestones**: M2-C1 live inline styling + conceal markers; M2-C2 checkbox toggling
  + link handling + heading weight/tint styling; M2-C3 incremental parse for large
  notes.

## 3. Recommendation

**Ship Route C first, bet on Route A long-term, do not start Route B.**

Reasons:

1. **Risk-adjusted value**: C delivers the perceptible 80% of WYSIWYG (markers fade
   away, syntax is colored live, checkboxes toggle in place) in ~3–5 weeks using only
   today's stable Rune APIs (`conceal`, `spans`, `line_fills`, `on_input_selection`),
   with no fidelity or upstream-timing risk.
2. **A is the correct end state but is gated upstream**: Rune's rich `text_input`
   already has the right block model and inline marks; what's missing (Markdown
   round-trip, per-range font styling, block widgets, editable tables) is upstream
   roadmap, not noter work. C and A are compatible: the caret-aware conceal/styling
   layer we build for C ports directly onto a rich field when upstream closes the
   gaps, and the comrak adapter is incremental work we can start in parallel as a
   pure library with tests.
3. **B is a trap**: it re-implements `rune-edit`'s solved problems (undo, IME,
   selection, a11y) at the highest cost, and fights Rune's direction. `El::selection_group`
   being read-only-only confirms cross-element *editable* editing is not a Rune
   primitive today.

Concrete plan sketch (non-binding, for the M2 planning discussion):

| Step | Route | Content | Rough size |
|---|---|---|---|
| 1 | C | Incremental parse + spans/line_fills styling on the existing source field | ~5–8 d |
| 2 | C | Caret-aware `conceal` of markers, checkbox toggle, link activation | ~8–12 d |
| 3 | A | Standalone comrak ⇄ rich-`TextEdit` adapter crate with round-trip tests (no UI) | ~8–12 d |
| 4 | A | Switch the editor to the rich field once the adapter holds; fold C's styling in | ~8–10 d |
| 5 | — | Track upstream for per-range styling / block widgets / tables; file issues as we hit gaps | ongoing |

## 4. Confidence & Unverified Points

- API surface above was read from the pinned `.verify/rune` source and generated
  `docs/api-index.md` on 2026-12-23; Rune is fast-moving, re-verify before planning
  sprints.
- Not verified by experiment: `conceal` behavior/performance on a large live-edited
  field, and whether spans compose acceptably with `text_input` caret rendering at
  scale. Both are de-risked by step 1 of the plan being small.
- No search was made of Rune's upstream issue tracker for a Markdown round-trip plan;
  "gated upstream" reflects the pinned source only.
