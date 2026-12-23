# Realtime Collaboration (Multi-User Note Editing) — Implementation Assessment

Status: assessment for product decision · Date: 2026-12-23 · Scope: M2 feature evaluation only (no code changes)

## 1. Current-State Constraints

The existing sync design (ADR-0002) imposes four hard constraints on any realtime collaboration route:

| Constraint | Detail | Implication for collab |
|---|---|---|
| File-level sync granularity | Three-way diff of whole-file snapshots (`diff(local, remote, base)`), hash metadata index in PG | Two users editing the same note concurrently almost always produce a conflict; the "keep both as `.conflict.md`" policy is safe but makes simultaneous editing unusable, not just awkward |
| SSE is signal-only | Server pushes "something changed" signals; content is always pulled by the client | Adding presence/cursor/keystroke broadcast requires a new push channel (SSE content or WebSocket); the current SSE cannot carry any collaborative payload |
| No row-level/section-level locking | Server has no concept of an "open editing session" on a note | Any concurrent-edit story must invent a session/lock model on the server that does not exist today |
| Offline-first file model | Desktop keeps a real file copy; Web uses an IndexedDB copy; the file IS the data (ADR-0003) | Any collab format that is not plain Markdown (e.g. CRDT binary) breaks the "open the folder in any editor" guarantee, or requires a lossy conversion step |

Additional ecosystem constraint: the UI framework is rune (non-DOM, GPU-rendered) on both desktop and wasm. Collaboration UI (presence cursors, avatars, toasts) must be built in rune, with no third-party editor component to lean on; the M1 editor is a source+preview split pane, not a text-field-accurate model — cursor-position mapping is nontrivial.

## 2. Route Comparison

### Route A — Quasi-realtime on the existing protocol (short-poll / SSE-triggered whole-file pull + conflict prompt)

Mechanics: keep ADR-0002 exactly as-is; reduce debounce, optionally add "editing this note → higher sync cadence", and surface a non-blocking "another user is editing this note / has changed it since you opened it" prompt (based on the hash index the server already has). No data model change.

- Workload estimate: S — roughly 1–2 weeks (backend already sufficient; work is UI: foreign-change banner, conflict-file UX polish, per-note sync cadence).
- Invasiveness: minimal. Server: zero or near-zero. Sync engine: zero. Pure client UX on top.
- Risks: none technically. Users still cannot type at the same time meaningfully; concurrent typing → `.conflict.md` pairs, which non-technical users resolve badly (hand-merging Markdown).
- Markdown fidelity: perfect (files are never transformed).
- Ceiling: this is "awareness + safe merging", not co-editing. Fine for 2 users who mostly work at different times; bad for a working session.

### Route B — CRDT (yrs / automerge)

Mechanics: each collaborative note is backed by a CRDT document (Yjs/Yrs or Automerge). Clients exchange updates through a server room (WebSocket or SSE+submit); the server merges/persists. The editor must operate on the CRDT text object.

- Rust ecosystem maturity: yrs is active, used by major Yjs tooling ports; automerge-rs exists but its wasm footprint and API churn are heavier. Both are production-credible in 2026, but integration with a custom (non-DOM) editor is entirely on us — no `y-prosemirror`-style glue exists for rune.
- Workload estimate: L — 4–8+ weeks. Breakdown: WebSocket rooms + update relay/persistence on server (1–2w), CRDT↔editor integration in rune with cursor mapping (2–4w), storage sync layer (1–2w).
- Invasiveness: high. New transport (WebSocket) alongside SSE; new server room/session state; a second persistence representation of note content; client-side a parallel "document model" that must reconcile with the file copy and the sync engine.
- Risks: (1) **Markdown⇄CRDT conversion is the core unsolved problem here.** Plain Markdown files are the data carrier (ADR-0003); a CRDT doc is not a file. Options are all bad: keep note content permanently inside a CRDT (breaks the file model, breaks "any editor can read it", pollutes the vault with binary or sidecar files); or convert Markdown⇄CRDT on open/save (loses CRDT identity across sessions — every reopen rebuilds item IDs, so stable references, anchors, and cross-session merge history break; concurrent edits made against different conversions can duplicate content instead of merging). Non-lossy, identity-preserving round-trips of Markdown through a CRDT are not solvable with existing crates out of the box; this is a research-flavored risk, not just implementation.
- Markdown fidelity: at risk. Even the best conversion can't preserve formatting idiosyncrasies (alternative list markers, HTML blocks, arbitrary YAML) through a structured doc model.
- Verdict: technically the "real" answer for concurrent typing, but its cost profile conflicts with the whole product's file-first identity. Only justifiable if realtime co-editing is a headline feature AND the file-purity guarantee is consciously relaxed for notes that opt into collab.

### Route C — OT (server-authoritative operation serialization)

Mechanics: clients send operations (insert/delete at position N), server serializes and rebroadcasts transformed ops; server keeps the op log and the authoritative document.

- Workload estimate: L–XL — 6–10+ weeks. A correct OT implementation (transform functions, composition, server rewinding for late-joining clients, tombstones) is notoriously subtle; ecosystem support in Rust is thin (no maintained, battle-tested generic OT crate comparable to yrs/automerge; ShareJS/ot.js are JS).
- Invasiveness: highest. Server becomes stateful per document (op log, history, compaction); client must replicate the transform engine exactly; sync engine and file model both need a new document layer.
- Risks: correctness (transform bugs corrupt documents — the classic OT failure mode), and the same Markdown⇄structured-doc problem as Route B, plus operational burden (op-log storage growth, compaction). One wrong transform can silently lose user text, violating the project's "never lose data" principle — CRDTs merge without transformation and fail safer.
- Markdown fidelity: same issues as B.
- Verdict: strictly dominated by B for this codebase (B has mature Rust crates; C does not). Rule out.

### Route D — Edit-session room lock + presence/cursor broadcast

Mechanics: a client may take an exclusive "editing lock" on a note (per session, heartbeated, auto-expired). While locked: the holder edits normally against the file protocol; other clients in the note see "X is editing (read-only or follow mode)" plus a live cursor/presence broadcast over a new push channel. On release/timeout, the note syncs normally; contention falls back to the existing conflict flow. Optionally allow lock takeover after timeout.

- Workload estimate: M — 2–4 weeks. Server: session registry + heartbeat + broadcast channel (SSE can carry small presence payloads, or add WebSocket — SSE is likely sufficient for presence alone). Client: presence UI in rune, lock request/refresh/release logic, read-only mode for non-holders.
- Invasiveness: moderate. Server gains a small stateful component (first statefulness in the server, but bounded: in-memory + best-effort persistence); sync engine untouched; file model untouched; ADR-0003 intact.
- Risks: lock UX (deadlocks on lost connections → needs heartbeat/timeout discipline), presence over SSE needs the connection model extended (still far less than full CRDT relay). Concurrent writing while locked is prevented by UX, not by the data model — a stale/wrong client can still conflict, so the `.conflict.md` path remains the safety net (it already exists).
- Markdown fidelity: perfect (files are never transformed).
- Verdict: best fidelity/cost ratio. Delivers "we don't type over each other" + live presence, the actual user need in a notes app, without touching the file-first core.

## 3. Summary Table

| | A quasi-realtime | B CRDT | C OT | D room lock |
|---|---|---|---|---|
| Effort | S (1–2w) | L (4–8w+) | L–XL (6–10w+) | M (2–4w) |
| Server invasiveness | none | high (WS rooms, new persistence) | highest (stateful op log) | moderate (session registry) |
| Sync-engine/client invasiveness | none | high | highest | low |
| Concurrent typing | ✗ (conflict files) | ✓ | ✓ | ✗ (serialized by lock) |
| Markdown file fidelity | perfect | at risk / hard problem | at risk | perfect |
| Data-loss risk | low (conflict-keep-both) | low | transform bugs can corrupt | low (existing conflict net) |
| Key risk | UX of manual merging | Markdown⇄CRDT round-trip | correctness, no Rust ecosystem | lock lifecycle UX |

## 4. Recommendation (Phased)

1. **Phase 1 — Route A (now/early M2):** foreign-change awareness + conflict UX polish. Cheap, zero protocol risk, and it is a prerequisite for D anyway (presence needs the "who changed what" awareness layer).
2. **Phase 2 — Route D:** room lock + presence/cursor broadcast. Covers the realistic notes-app scenario (small teams, occasional simultaneous editing) while keeping ADR-0003 fully intact. Write a new ADR when starting (per ADR-0002's consequence note).
3. **Phase 3 — Route B, conditional:** only if product evidence shows users need true simultaneous typing (not just turn-taking). If pursued, prefer yrs over automerge, scope it to notes that opt into collaboration (sidecar CRDT state next to the file, plain `.md` remains the exported/merged view), and prototype the Markdown⇄CRDT round-trip first as a spike before committing. Route C is not recommended in any phase.

## 5. Decisions Required from Product (before scheduling)

1. **Expected concurrent-editing profile:** how many users per note (2? 10?), and how often truly simultaneous (typical: rare). This decides whether D is enough or B is needed.
2. **Is offline collaboration required?** CRDT supports offline merge; A/D degrade offline to the existing conflict flow. If offline co-editing is a requirement, B becomes the only route that satisfies it — and the file-model compromise must be accepted.
3. **Paying boundary:** ~~which tier gets realtime presence (A), room-lock editing (D), CRDT co-editing (B)? A natural ladder: A free, D paid, B team-plan-only (B also has real server bandwidth/state costs).~~ **Decision 2026-12-23: fully free and open source — route A/D/B all free, no paid tiers, no feature gates.** Server bandwidth/state costs of B are a self-hosting concern, not a licensing one.
4. **File-purity trade-off:** is "every note is a plain readable `.md`" (ADR-0003) negotiable for opt-in collaborative notes? This is the single biggest architectural decision gating B.
5. **Self-hosting parity:** Docker self-host must ship the same collab stack (WebSocket relay / session registry); confirm that is in scope, since it raises self-host deployment complexity. **Confirmed 2026-12-23 under the fully-free/open-source decision: self-hosting includes the full collaboration stack — it is part of this project's open-source offering, not a paid-tier exclusion.**
