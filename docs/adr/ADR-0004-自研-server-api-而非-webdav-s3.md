# ADR-0004: In-House Server API Instead of WebDAV/S3

Status: Accepted · Date: 2026-12-22

## Background

The user's original requirement was "notes + Todo + multi-device sync," initially imagined as direct compatibility with WebDAV (to hook into existing cloud drives like Jianguoyun) or object storage (S3), saving the effort of building a server. But the requirement evolved during discussion: what the user actually wants is an **out-of-the-box sync experience** — sign in and sync, multi-device realtime change awareness, automatic conflict detection, offline availability — not "provide a storage protocol any client can mount."

## Decision

Build an in-house Server API (Rust: Axum + PostgreSQL + sqlx); do not reuse WebDAV/S3:

- The protocol is tailored to noter's data model (file-level snapshot comparison + SSE change signals, see ADR-0002) with a server-persisted hash metadata index.
- Two delivery forms: official hosting + self-hosting via Docker Compose.
- Accounts: email + password (argon2) + JWT; Web uses httpOnly+SameSite cookies, desktop uses keyring to access the OS credential store.
- BYOK AI follows the same reasoning: rather than conforming to a unified gateway protocol, support multiple providers directly (OpenAI-compatible protocol + Anthropic + local Ollama) with keys in the OS credential store — the same principle of "user experience first, tailor to actual needs" instead of adopting an off-the-shelf generic protocol.

## Consequences

- The experience is fully controllable: SSE realtime-ness, conflict detection, offline copies, and full-text search integration can all be designed as needed.
- The cost is having to build and operate the server (hosted + self-hosted dual forms), and the multi-device ecosystem is locked inside the noter client with no interop with other apps.
- Users' existing WebDAV cloud-drive assets cannot serve directly as a noter backend; if needed in the future, they could become an "import/export adapter" rather than a sync backend, with a new ADR at that point.
- Server and client share the sync-engine crate; comparison/conflict logic is maintained in a single place.

## Alternatives

- **WebDAV**: plenty of existing services, but no change notifications (polling only), no metadata index, missing conflict semantics (overwrite or client-side guess) — low experience ceiling.
- **S3 object storage**: object- rather than file-tree-oriented semantics; directories/atomic renames/listing are costly, and likewise no realtime signals.
- **CouchDB/PouchDB-style replication protocol**: introduces a whole document-database mindset, conflicting with the plain-Markdown file model (ADR-0003).
