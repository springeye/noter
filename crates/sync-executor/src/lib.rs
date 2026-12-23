//! End-to-end sync executor: glues the pure diff engine ([`noter_sync_engine`]),
//! a local [`noter_storage::StorageBackend`] and the HTTP [`noter_sync_client`]
//! into one `sync_once()` round-trip. This is the M1 sync-chain integration
//! layer: everything above it (UI, background workers) only sees a
//! [`SyncReport`].
//!
//! # Base snapshot
//!
//! The executor keeps the "last synced state" ([`FileSnapshot`] per live path)
//! and persists it to `.noter-base.json` at the storage root after every
//! successful sync. Trade-off versus a pure in-memory base:
//!
//! - *Persisted (chosen)*: a crash/power loss between syncs must not make the
//!   next run treat every file as new (that would mass-conflict against the
//!   server, which diffs with an empty base). A tiny JSON read at startup buys
//!   correct one-sided-change detection across restarts.
//! - *In-memory cache*: the file is read once at [`SyncExecutor::attach`] and
//!   kept in `self.base`; `sync_once` never re-reads it mid-flight.
//!
//! The base file itself is excluded from local snapshots and from pushes.
//!
//! # Why diff runs locally, not just on the server
//!
//! The server's pull endpoint diffs the client snapshot against its store with
//! an *empty* base, so every hash mismatch is flagged as a conflict — it cannot
//! tell "client changed" from "both changed". The executor therefore treats the
//! pull response as raw material (`to_pull` = remote content, `to_delete` =
//! remotely deleted) and reconstructs a remote view, then runs the authoritative
//! [`noter_sync_engine::diff`] against `base`. Only `diff` decides Pull /
//! Push / Delete / Conflict, so one-sided changes never turn into conflicts.
//!
//! # Round-trip ([`SyncExecutor::sync_once`])
//!
//! ```text
//! scan local ──> client.pull(local hashes)
//!                     │ (transport/API error → abort, base untouched)
//!                     ▼
//! rebuild remote view ──> engine::diff(local, remote, base)
//!                     │
//!      ┌──────────────┼───────────────┬──────────────┐
//!      ▼              ▼               ▼              ▼
//!  PullNew:      DeleteLocal:    Conflict:     DeleteRemote:
//!  write local   soft-delete     keep both     queue tombstone
//!  (hash         (DiskBackend    versions
//!  verified)     → .trash)
//!                     │
//!                     ▼
//!  re-scan local ──> push everything whose hash differs from base
//!                    (+ queued tombstones) ──> server may reject per entry
//!                     │ (any failure → abort, base untouched: safe re-push)
//!                     ▼
//!  new base = final local scan ──> persist .noter-base.json ──> SyncReport
//! ```
//!
//! # Conflict materialization (never lose data)
//!
//! - Both modified: local version stays at the original path, the server copy
//!   is written next to it as `<stem>.conflict-N.md` (numbered to avoid
//!   overwriting earlier conflict copies). Both files are then pushed, so the
//!   server keeps both versions too and the next sync is clean.
//! - Local modified + remote deleted: the original file survives untouched and
//!   is pushed; the deleted server (base) content is not recoverable from the
//!   wire (the server serves no tombstone bodies), so only the conflict is
//!   counted. Nothing silently disappears locally.
//! - Local deleted + remote modified: the server copy is restored at the
//!   original path (the local deletion is the losing side's user action; the
//!   surviving content is preserved) and pushed back.
//!
//! # Idempotence
//!
//! `base` is only persisted after pull *and* push both succeeded. Any failure
//! leaves the previous base in place, so the next run conservatively re-diffs
//! and re-pushes — pushes are upserts, retries are safe.

//! # Change cursor (incremental pull)
//!
//! After every successful sync the executor also persists the server's
//! `max_seq` as a change cursor (same file as the base snapshot). Once a
//! cursor exists, subsequent rounds send `since_seq` on pull: the server
//! returns only the changed paths instead of diffing the whole snapshot set.
//! The local `diff` against `base` still runs on the result, so an
//! uncommitted local edit to a remotely-changed file still becomes a
//! conflict (or a clean push) instead of being overwritten — the cursor
//! only narrows what crosses the wire, never the decision logic.
//!
//! - Server response without `max_seq` (old server): the executor drops the
//!   cursor and falls back to full snapshot mode from the next round on.
//! - Any failure: base and cursor stay untouched (same semantics as base),
//!   so the next run repeats the incremental pull from the same seq —
//!   change-log reads are idempotent.
//!
//! # Performance
//!
//! Snapshot mode costs O(library) per pull: the server scans every
//! `file_meta` row and the client sends its whole snapshot. Cursor mode
//! costs O(changes since last sync) on both sides: the server reads only
//! the new `changes` rows and the response carries only those paths. For a
//! library of N files with C changes between syncs, a round drops from
//! O(N) metadata rows + O(N) snapshot hashes on the wire to O(C); with a
//! few thousand notes and a handful of edits per day that is the
//! difference between scanning the whole store and touching a dozen rows.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use noter_storage::StorageBackend;
use noter_sync_client::{Error as ClientError, PullSnapshot, PushEntry, ToPull};
use noter_sync_engine::{diff, Action, FileSnapshot};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Where the persisted base snapshot lives, relative to the storage root.
pub const BASE_FILE: &str = ".noter-base.json";

/// Everything that can go wrong in a sync round.
#[derive(Debug, Error)]
pub enum SyncError {
    #[error(transparent)]
    Storage(#[from] noter_storage::StorageError),
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("hash mismatch for {0}: server content does not match its hash")]
    HashMismatch(String),
    #[error("server rejected push of {0}: {1}")]
    PushRejected(String, String),
    #[error("base snapshot is corrupted: {0}")]
    BaseCorrupted(String),
}

/// Counters for one completed [`SyncExecutor::sync_once`] round.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Remote-only or remotely-changed files downloaded and written locally.
    pub pulled: usize,
    /// Local new/modified files uploaded (conflict copies included).
    pub pushed: usize,
    /// Files deleted locally because the remote deleted them.
    pub deleted_local: usize,
    /// Local deletions propagated to the remote as tombstones.
    pub deleted_remote: usize,
    /// Paths where both sides diverged (incl. delete-vs-modify); both
    /// surviving versions were preserved.
    pub conflicts: usize,
    /// Local paths whose content was written from remote content this
    /// round: clean pulls and server copies restored after a conflict
    /// (materialized conflict copies ride along their original path's
    /// conflict entry, not here). Pure UI-awareness addition; ordering
    /// follows the diff actions.
    pub pulled_paths: Vec<String>,
}

/// Wire shape of the persisted base snapshot (inside the `base` field of the
/// v2 base file).
#[derive(Debug, Serialize, Deserialize)]
struct BaseEntry {
    path: String,
    hash: String,
    mtime: u64,
}

/// Wire shape of the persisted base file (v2): the base snapshot plus the
/// change cursor. Legacy files (a bare array of [`BaseEntry`]) are accepted
/// on read (cursor = none) and upgraded on the next save.
#[derive(Debug, Serialize, Deserialize)]
struct BaseFile {
    base: Vec<BaseEntry>,
    #[serde(default)]
    cursor: Option<i64>,
}

/// Glues a local [`StorageBackend`], a [`noter_sync_client::SyncClient`] and
/// the persisted base snapshot into an executable sync loop.
pub struct SyncExecutor<S: StorageBackend> {
    storage: S,
    client: noter_sync_client::SyncClient,
    base: Vec<FileSnapshot>,
    /// Highest server change seq already applied (change-cursor protocol).
    /// `None` = no cursor yet: pulls run in full snapshot mode.
    cursor: Option<i64>,
}

impl<S: StorageBackend> SyncExecutor<S> {
    /// Attach to a storage backend and client, loading the persisted base
    /// snapshot (`.noter-base.json`) if present. A missing base means "first
    /// sync ever": every local file is new, every remote file gets pulled.
    pub async fn attach(storage: S, client: noter_sync_client::SyncClient) -> Result<Self, SyncError> {
        let (loaded_base, loaded_cursor) = load_base(&storage).await?;
        Ok(Self { storage, client, base: loaded_base, cursor: loaded_cursor })
    }

    /// The current base snapshot (last synced state), in-memory copy.
    pub fn base(&self) -> &[FileSnapshot] {
        &self.base
    }

    /// The persisted change cursor (highest applied server change seq).
    /// `None` = full snapshot mode on the next sync.
    pub fn cursor(&self) -> Option<i64> {
        self.cursor
    }

    /// Run one full sync round. On any error the base snapshot is left
    /// untouched so the next run conservatively retries (see crate docs).
    pub async fn sync_once(&mut self) -> Result<SyncReport, SyncError> {
        let report = self.sync_inner().await?;
        Ok(report)
    }

    async fn sync_inner(&mut self) -> Result<SyncReport, SyncError> {
        let mut report = SyncReport::default();

        // 1. Local snapshot (base file excluded).
        let local = self.snapshot_local().await?;

        // 2. Pull: remote content + deletions + conflict flags. With a
        //    cursor the pull is incremental (server returns only changes
        //    after the cursor); without, full snapshot mode. Transport or
        //    API failure aborts here with the base untouched.
        let snapshots = local
            .iter()
            .map(|s| PullSnapshot { path: s.path.clone(), hash: s.hash.clone() })
            .collect();
        let resp = match self.cursor {
            Some(seq) => {
                let resp = self.client.pull_since(snapshots, seq).await?;
                if resp.max_seq.is_none() {
                    // Server predates the cursor protocol: it answered with a
                    // full snapshot diff anyway, so the round is still
                    // correct — but drop the cursor (permanent fallback to
                    // snapshot mode) since there is nothing to advance to.
                    self.cursor = None;
                }
                resp
            }
            None => self.client.pull(snapshots).await?,
        };

        // Remote content by path. Conflicting paths also ride in `to_pull`.
        let remote_content: BTreeMap<&str, &ToPull> =
            resp.to_pull.iter().map(|tp| (tp.path.as_str(), tp)).collect();
        let deleted_remote: std::collections::BTreeSet<&str> =
            resp.to_delete.iter().map(String::as_str).collect();

        // 3. Reconstruct the remote snapshot view for the authoritative local
        //    diff: pulled/deleted paths carry the server's truth; every other
        //    local path is assumed to match remotely (the server did not
        //    mention it, so client and server agree). Paths known only to the
        //    server arrive inside `to_pull`.
        let mut remote_paths: std::collections::BTreeSet<String> =
            local.iter().map(|s| s.path.clone()).collect();
        remote_paths.extend(resp.to_pull.iter().map(|tp| tp.path.clone()));
        let local_by_path: BTreeMap<&str, &FileSnapshot> =
            local.iter().map(|s| (s.path.as_str(), s)).collect();

        let mut remote_view: Vec<FileSnapshot> = Vec::new();
        for path in &remote_paths {
            if let Some(tp) = remote_content.get(path.as_str()) {
                // Server copy (new remotely, or riding along a conflict).
                remote_view.push(FileSnapshot {
                    path: tp.path.clone(),
                    hash: tp.hash.clone(),
                    mtime: 0,
                });
            } else if !deleted_remote.contains(path.as_str()) {
                // Unmentioned: assume remote matches local.
                if let Some(s) = local_by_path.get(path.as_str()) {
                    remote_view.push((*s).clone());
                }
            }
            // Paths in `to_delete` are absent remotely: omit them so `diff`
            // sees a remote deletion.
        }

        // 4. The authoritative decision.
        let actions = diff(&local, &remote_view, &self.base);

        let mut tombstones: Vec<PushEntry> = Vec::new();

        for action in actions {
            match action {
                Action::PullNew(s) => {
                    let tp = remote_content
                        .get(s.path.as_str())
                        .ok_or_else(|| SyncError::HashMismatch(s.path.clone()))?;
                    let content = tp.content()?;
                    if FileSnapshot::hash_content(&content) != tp.hash {
                        return Err(SyncError::HashMismatch(s.path.clone()));
                    }
                    self.storage.write(&s.path, &content).await?;
                    report.pulled += 1;
                    report.pulled_paths.push(s.path.clone());
                }
                Action::DeleteLocal(s) => {
                    // DiskBackend: soft delete into `.trash`; data recoverable.
                    self.storage.delete(&s.path).await?;
                    report.deleted_local += 1;
                }
                Action::DeleteRemote(s) => {
                    // Local deletion (s = base state) with the remote
                    // unchanged: propagate as a tombstone.
                    tombstones.push(PushEntry::tombstone(s.path.clone(), s.hash.clone()));
                    report.deleted_remote += 1;
                }
                Action::Conflict { path, .. } => {
                    let local_present = local_by_path.contains_key(path.as_str());
                    let server = remote_content.get(path.as_str());
                    match (local_present, server) {
                        // Both sides alive: keep local at the original name,
                        // materialize the server copy as a numbered conflict
                        // file. Both are pushed afterwards.
                        (true, Some(tp)) => {
                            let content = tp.content()?;
                            if FileSnapshot::hash_content(&content) != tp.hash {
                                return Err(SyncError::HashMismatch(path.clone()));
                            }
                            let listing = self.storage.list().await?;
                            let paths: std::collections::BTreeSet<&str> =
                                listing.iter().map(String::as_str).collect();
                            let name = next_conflict_path(&path, &paths);
                            self.storage.write(&name, &content).await?;
                            report.conflicts += 1;
                        }
                        // Local deleted, server modified: restore the server
                        // copy at the original path; nothing is lost.
                        (false, Some(tp)) => {
                            let content = tp.content()?;
                            if FileSnapshot::hash_content(&content) != tp.hash {
                                return Err(SyncError::HashMismatch(path.clone()));
                            }
                            self.storage.write(&path, &content).await?;
                            report.conflicts += 1;
                            // The server copy landed at the original path:
                            // an open editor should learn about it too.
                            report.pulled_paths.push(path.clone());
                        }
                        // Local modified, server deleted: the original file
                        // stays and is pushed; the deleted server content is
                        // not on the wire, so we surface the conflict count.
                        (true, None) => {
                            report.conflicts += 1;
                        }
                        (false, None) => {
                            // Both sides deleted the same base content: not a
                            // real divergence; nothing to preserve.
                        }
                    }
                }
                Action::PushNew(_) => {
                    // Handled by the final scan: every file whose hash differs
                    // from base is pushed below (this also covers conflict
                    // copies written just now).
                }
            }
        }

        // 5. Push: re-scan after all local writes. Upload everything that
        //    differs from base AND is not already on the server with the same
        //    hash (freshly pulled/restored files are already there), plus the
        //    queued tombstones.
        let final_local = self.snapshot_local().await?;
        let base_by_path: BTreeMap<&str, &str> =
            self.base.iter().map(|s| (s.path.as_str(), s.hash.as_str())).collect();

        let mut entries: Vec<PushEntry> = Vec::new();
        for s in &final_local {
            let differs_from_base = base_by_path.get(s.path.as_str()) != Some(&s.hash.as_str());
            let server_already_has = remote_content
                .get(s.path.as_str())
                .map(|tp| tp.hash == s.hash)
                .unwrap_or(false);
            if differs_from_base && !server_already_has {
                let content = self.storage.read(&s.path).await?;
                entries.push(PushEntry::file(s.path.clone(), s.hash.clone(), &content));
            }
        }
        report.pushed = entries.len();
        entries.extend(tombstones);

        if !entries.is_empty() {
            let results = self.client.push(entries).await?;
            for r in &results {
                if !r.ok {
                    return Err(SyncError::PushRejected(
                        r.path.clone(),
                        r.reason.clone().unwrap_or_else(|| "rejected".into()),
                    ));
                }
            }
        }

        // 6. Pull and push both succeeded: converge the base to the final
        //    local state and persist it, and advance the cursor to the
        //    server's max_seq (only when the server advertised one; snapshot
        //    mode against an old server leaves the cursor as-is — None).
        //    This is the only place base and cursor change.
        if resp.max_seq.is_some() {
            self.cursor = resp.max_seq;
        }
        save_base(&self.storage, &final_local, self.cursor).await?;
        self.base = final_local;

        Ok(report)
    }

    /// Snapshot the live local tree: every path except [`BASE_FILE`], with
    /// blake3 hashes (consistent with engine/server) and backend mtimes.
    async fn snapshot_local(&self) -> Result<Vec<FileSnapshot>, SyncError> {
        let listing = self.storage.list().await?;
        let mut snaps = Vec::with_capacity(listing.len());
        for path in listing {
            if path == BASE_FILE {
                continue;
            }
            let content = self.storage.read(&path).await?;
            let mtime = self.storage.stat(&path).await.map(|st| st.mtime).unwrap_or(0);
            snaps.push(FileSnapshot { path, hash: FileSnapshot::hash_content(&content), mtime });
        }
        // `list` is sorted by contract; keep it that way after filtering.
        snaps.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(snaps)
    }
}

/// Load the persisted base snapshot and cursor. Missing file → empty base,
/// no cursor (first sync). Legacy files (bare array of entries) decode with
/// no cursor; v2 files are the [`BaseFile`] object.
async fn load_base(storage: &impl StorageBackend) -> Result<(Vec<FileSnapshot>, Option<i64>), SyncError> {
    let bytes = match storage.read(BASE_FILE).await {
        Ok(bytes) => bytes,
        Err(noter_storage::StorageError::NotFound(_)) => return Ok((Vec::new(), None)),
        Err(e) => return Err(e.into()),
    };
    // v2 object first; fall back to the legacy bare-array shape.
    let (entries, cursor) = if let Ok(file) = serde_json::from_slice::<BaseFile>(&bytes) {
        (file.base, file.cursor)
    } else {
        let entries: Vec<BaseEntry> = serde_json::from_slice(&bytes)
            .map_err(|e| SyncError::BaseCorrupted(e.to_string()))?;
        (entries, None)
    };
    Ok((
        entries
            .into_iter()
            .map(|e| FileSnapshot { path: e.path, hash: e.hash, mtime: e.mtime })
            .collect(),
        cursor,
    ))
}

/// Serialize and persist the base snapshot and cursor at [`BASE_FILE`]
/// (v2 object shape). A rollback to a pre-cursor build would fail to parse
/// this shape and report `BaseCorrupted` — deleting the base file then
/// forces a clean full resync; no data is lost either way.
async fn save_base(
    storage: &impl StorageBackend,
    base: &[FileSnapshot],
    cursor: Option<i64>,
) -> Result<(), SyncError> {
    let file = BaseFile {
        base: base
            .iter()
            .map(|s| BaseEntry { path: s.path.clone(), hash: s.hash.clone(), mtime: s.mtime })
            .collect(),
        cursor,
    };
    let json = serde_json::to_vec_pretty(&file).expect("base snapshot serializes");
    storage.write(BASE_FILE, &json).await?;
    Ok(())
}

/// `notes/a.md` → `("notes/a", "md")`; extension-less `a` → `("a", None)`.
/// Only the final dot counts, and only when it is inside the last segment.
fn split_stem(path: &str) -> (String, Option<&str>) {
    let last_seg = path.rsplit('/').next().unwrap_or(path);
    match last_seg.rfind('.') {
        Some(dot) if dot > 0 => {
            let stem_end = path.len() - (last_seg.len() - dot);
            (path[..stem_end].to_string(), Some(&path[stem_end + 1..]))
        }
        _ => (path.to_string(), None),
    }
}

/// Pick `notes/a.conflict-N.md` with the smallest free `N`, given the set of
/// existing paths. Never overwrites an earlier conflict copy.
fn next_conflict_path(path: &str, existing: &std::collections::BTreeSet<&str>) -> String {
    let (stem, ext) = split_stem(path);
    for n in 1.. {
        let candidate = match &ext {
            Some(ext) => format!("{stem}.conflict-{n}.{ext}"),
            None => format!("{stem}.conflict-{n}"),
        };
        if !existing.contains(candidate.as_str()) {
            return candidate;
        }
    }
    unreachable!("loop always returns")
}
