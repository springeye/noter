# ADR-0002: File-Level Snapshot Comparison Sync Protocol

Status: Accepted · Date: 2026-12-22

## Background

noter's data carrier is plain Markdown files (see ADR-0003), which must sync between both ends (desktop/Web) and the server. Candidate routes include OT/CRDT realtime collaboration, change-cursor protocols, and snapshot comparison. M1 does no realtime collaboration, and both ends must share the same sync logic (the sync engine is a standalone crate), so the protocol must be simple enough to express the full comparison and conflict semantics within one crate.

## Decision

Adopt the **file-level snapshot comparison** protocol:

- Three-parameter diff: `diff(local, remote, base)` — using the server-persisted base version as the reference, perform a three-way comparison of the local and remote snapshots to produce the upload/download/conflict lists. The server maintains a hash metadata index in PostgreSQL (path/hash/mtime/size); requests carry only the change list, never the full content.
- Realtime: SSE pushes only **change signals** (a user's vault changed, triggering the client to compare and pull); note content never travels the push channel.
- Conflicts: when local and remote changes are both detected, **keep both versions**, writing the remote copy to `xxx.conflict.md` for the user to resolve manually — **never lose data**.
- Triggers: debounced auto-upload on edit + SSE signal + forced sync on startup/window focus + manual button.

Comparison and conflict logic is consolidated in the sync-engine crate, shared by client and server.

## Consequences

- The protocol and implementation are both simple and work offline (local file copy / IndexedDB copy serves as the offline working set); the Tantivy index is incrementally rebuilt after sync.
- Keeping both conflict versions means conflicts briefly pollute the note tree; the UI needs to surface and provide entry points for `.conflict.md` files.
- Content doesn't ride on SSE, so a lost signal doesn't hurt correctness (the next comparison catches up), but realtime-ness depends on the signal + debounce cadence.
- If realtime collaboration is needed later, the protocol must evolve into the change-cursor protocol planned for M2, with a new ADR at that point.

## Alternatives

- **CRDT/OT (e.g. Automerge)**: strong realtime collaboration, but couples poorly with the "files are the data" model and uses unreadable binary formats — too much complexity for M1.
- **Change-cursor protocol**: finer-grained increments, but the server must maintain an operation log; the M1 payoff is disproportionate (scheduled for M2).
- **Git-style storage backend**: higher mental burden for non-technical users and higher implementation complexity.
