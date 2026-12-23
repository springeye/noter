//! Sync API: push (change list -> verify/write/notify), pull (snapshot diff
//! via the shared sync-engine core, or incremental via the change cursor),
//! SSE change signals.
//!
//! Wire contract (see README "API Overview"):
//! - push entry: {path, hash, size, content_base64, deleted}
//! - push result: {path, ok, reason?}   (reason only on reject, extra field)
//! - pull request: {snapshots: [{path, hash}], since_seq?}
//! - pull response: {to_pull: [{path, hash, size, content_base64}],
//!                   to_delete: [path], conflicts: [path],
//!                   max_seq?, changes?}
//!   Conflicting paths appear in BOTH `conflicts` and `to_pull`: the client
//!   downloads the server version, then materializes it as `xxx.conflict.md`
//!   (keeping its local version) instead of overwriting.
//!
//! # Change cursor (backward compatible)
//!
//! Every accepted write also appends one row to the `changes` table with a
//! monotonically increasing `seq`. Pull responses always carry `max_seq`
//! (the user's current highest change seq) so a client can persist it as its
//! cursor after the first (snapshot) sync. A pull request with `since_seq`
//! gets only the changes with `seq > since_seq`: upserts land in `to_pull`,
//! deletions in `to_delete`, `conflicts` stays empty (no server-side diff in
//! incremental mode — the client diffs locally against its base). Without
//! `since_seq` the endpoint behaves exactly as before (full snapshot
//! comparison), so old clients are unaffected. New response fields are
//! optional and unknown to old clients, which ignore them.

#![forbid(unsafe_code)]

use axum::{Json, extract::State, http::StatusCode, response::Sse};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use futures_core::Stream;
use noter_sync_engine::{Action, FileSnapshot, diff};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt as _;

use crate::storage::{self, sanitize_path};
use crate::{ApiError, SharedState, notify_changed, server_error};

/// One entry of a push change list.
#[derive(Debug, Deserialize)]
pub struct PushEntry {
    pub path: String,
    pub hash: String,
    pub size: u64,
    /// base64-encoded file content; required unless `deleted`.
    #[serde(default)]
    pub content_base64: Option<String>,
    #[serde(default)]
    pub deleted: bool,
    /// Optional editing-session id (route D locks): lets the lock holder's
    /// push claim its own lock (and thereby release it). Clients that never
    /// use locks omit it; old wire contracts are unaffected.
    #[serde(default)]
    pub session_id: String,
}

#[derive(Serialize)]
pub struct PushResult {
    pub path: String,
    pub ok: bool,
    /// Reject reason; omitted on accept (extension field beyond the contract).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl PushResult {
    fn accept(path: String) -> Self {
        Self { path, ok: true, reason: None }
    }
    fn reject(path: String, reason: impl Into<String>) -> Self {
        Self { path, ok: false, reason: Some(reason.into()) }
    }
}

/// One entry of the client's local snapshot for pull.
#[derive(Debug, Deserialize)]
pub struct PullEntry {
    pub path: String,
    pub hash: String,
}

#[derive(Debug, Deserialize)]
pub struct PullRequest {
    pub snapshots: Vec<PullEntry>,
    /// Highest change seq the client has already seen. When present, the
    /// response is incremental (only changes after this seq); when absent,
    /// the full snapshot comparison runs (legacy behavior).
    #[serde(default)]
    pub since_seq: Option<i64>,
}

#[derive(Serialize)]
pub struct ToPull {
    pub path: String,
    pub hash: String,
    pub size: u64,
    pub content_base64: String,
}

#[derive(Serialize)]
pub struct PullResponse {
    pub to_pull: Vec<ToPull>,
    pub to_delete: Vec<String>,
    /// Paths where local and server versions differ and the server version is
    /// not a clean update. Each path is ALSO present in `to_pull` so the
    /// client has the server copy for `xxx.conflict.md` materialization.
    pub conflicts: Vec<String>,
    /// The user's current highest change seq. Always present (new servers);
    /// optional so the struct documents that old servers omit it and clients
    /// must tolerate a missing field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_seq: Option<i64>,
    /// Change-log entries served in incremental mode (`since_seq` given):
    /// raw list, ordered by seq. Omitted in snapshot mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<ChangeEntry>>,
}

/// One change-log entry as served in incremental pull responses.
#[derive(Debug, Clone, Serialize)]
pub struct ChangeEntry {
    pub seq: i64,
    pub path: String,
    /// `"upsert"` or `"delete"`.
    pub op: String,
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Fixed-window push rate limit: at most `state.rate_limit` requests per
/// user per 60s window. Returns the 429 error when the budget is exhausted.
async fn check_push_rate(state: &SharedState, user_id: i64) -> Result<(), ApiError> {
    let mut counters = state.push_counters.lock().await;
    let now = now_secs() as u64;
    let window_start = now - (now % 60);
    let entry = counters.entry(user_id).or_insert((0, window_start));
    if entry.1 != window_start {
        *entry = (0, window_start);
    }
    entry.0 += 1;
    if entry.0 > state.rate_limit {
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            Json(serde_json::json!({
                "error": format!("rate limit exceeded: max {} push requests per minute", state.rate_limit)
            })),
        ));
    }
    Ok(())
}

/// POST /api/sync/push — verify each entry (blake3 hash + size + path safety),
/// persist content to disk, upsert file_meta, then broadcast one "changed"
/// signal to the user's SSE connections if anything was accepted.
pub async fn push(
    State(state): State<SharedState>,
    user: crate::auth::AuthUser,
    Json(changes): Json<Vec<PushEntry>>,
) -> Result<Json<Vec<PushResult>>, ApiError> {
    check_push_rate(&state, user.user_id).await?;

    let mut results = Vec::with_capacity(changes.len());
    let mut accepted = false;

    for entry in changes {
        let path = match sanitize_path(&entry.path) {
            Some(p) => p,
            None => {
                results.push(PushResult::reject(entry.path, "invalid path"));
                continue;
            }
        };

        // Edit-session lock gate: a live lock rejects the entry unless the
        // push carries the holder's session id; the holder's push releases
        // its lock (write = give up editing right).
        if let Some(reason) =
            crate::locks::push_gate(&state, user.user_id, &path, &entry.session_id).await
        {
            results.push(PushResult::reject(path, reason));
            continue;
        }

        if !entry.deleted && entry.size > state.max_file_size {
            results.push(PushResult::reject(
                entry.path,
                format!(
                    "file too large: {} bytes exceeds limit of {} bytes",
                    entry.size, state.max_file_size
                ),
            ));
            continue;
        }

        if entry.deleted {
            storage::delete_file(&state, user.user_id, &path).await;
            upsert_meta(&state, user.user_id, &path, &entry.hash, entry.size as i64, true)
                .await
                .map_err(|e| server_error(e))?;
            accepted = true;
            results.push(PushResult::accept(path));
            continue;
        }

        let Some(content_b64) = entry.content_base64.as_deref() else {
            results.push(PushResult::reject(path, "missing content_base64"));
            continue;
        };
        let content = match B64.decode(content_b64) {
            Ok(c) => c,
            Err(_) => {
                results.push(PushResult::reject(path, "content_base64 is not valid base64"));
                continue;
            }
        };
        if content.len() as u64 > state.max_file_size {
            results.push(PushResult::reject(
                path,
                format!(
                    "file too large: {} bytes exceeds limit of {} bytes",
                    content.len(),
                    state.max_file_size
                ),
            ));
            continue;
        }
        let actual_hash = FileSnapshot::hash_content(&content);
        if actual_hash != entry.hash {
            results.push(PushResult::reject(
                path,
                format!("hash mismatch: got {actual_hash}"),
            ));
            continue;
        }
        if content.len() as u64 != entry.size {
            results.push(PushResult::reject(
                path,
                format!("size mismatch: expected {}, got {}", entry.size, content.len()),
            ));
            continue;
        }

        storage::write_file(&state, user.user_id, &path, &content)
            .await
            .map_err(|e| server_error(e))?;
        upsert_meta(&state, user.user_id, &path, &entry.hash, entry.size as i64, false)
            .await
            .map_err(|e| server_error(e))?;
        accepted = true;
        results.push(PushResult::accept(path));
    }

    if accepted {
        notify_changed(&state, user.user_id);
    }
    Ok(Json(results))
}

/// Upsert file metadata and append one change-log row in a single
/// transaction, so the change seq is allocated exactly once per accepted
/// write and never without the metadata it describes.
async fn upsert_meta(
    state: &SharedState,
    user_id: i64,
    path: &str,
    hash: &str,
    size: i64,
    deleted: bool,
) -> sqlx::Result<()> {
    let op = if deleted { "delete" } else { "upsert" };
    let mut tx = state.pool.begin().await?;
    sqlx::query(
        "INSERT INTO file_meta (user_id, path, hash, size, deleted, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (user_id, path) DO UPDATE
         SET hash = EXCLUDED.hash, size = EXCLUDED.size,
             deleted = EXCLUDED.deleted, updated_at = EXCLUDED.updated_at",
    )
    .bind(user_id)
    .bind(path)
    .bind(hash)
    .bind(size)
    .bind(deleted)
    .bind(now_secs())
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO changes (user_id, path, op, created_at) VALUES ($1, $2, $3, $4)")
        .bind(user_id)
        .bind(path)
        .bind(op)
        .bind(now_secs())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

struct MetaRow {
    path: String,
    hash: String,
    deleted: bool,
}

async fn load_meta(state: &SharedState, user_id: i64) -> sqlx::Result<Vec<MetaRow>> {
    let rows = sqlx::query("SELECT path, hash, deleted FROM file_meta WHERE user_id = $1")
        .bind(user_id)
        .fetch_all(&state.pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|r| MetaRow {
            path: r.get("path"),
            hash: r.get("hash"),
            deleted: r.get("deleted"),
        })
        .collect())
}

/// Current highest change seq for a user (0 when they have no changes yet).
async fn current_max_seq(state: &SharedState, user_id: i64) -> sqlx::Result<i64> {
    let row = sqlx::query("SELECT COALESCE(MAX(seq), 0) AS max_seq FROM changes WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(&state.pool)
        .await?;
    Ok(row.get("max_seq"))
}

/// POST /api/sync/pull — two modes:
/// - `since_seq` absent (legacy / first sync): full snapshot comparison of the
///   client's snapshot against the metadata index via the shared `diff` core.
/// - `since_seq` present: incremental — only the change-log rows after that
///   seq are served (upserts -> `to_pull`, deletes -> `to_delete`).
///
/// Both modes return the user's current `max_seq` so the client can persist
/// it as its change cursor. Deleted server files are not live snapshots, so
/// paths the client still holds but that are deleted server-side come
/// straight from `file_meta` (snapshot mode) or the change log (incremental).
pub async fn pull(
    State(state): State<SharedState>,
    user: crate::auth::AuthUser,
    Json(req): Json<PullRequest>,
) -> Result<Json<PullResponse>, ApiError> {
    let max_seq = current_max_seq(&state, user.user_id)
        .await
        .map_err(|e| server_error(e))?;

    let mut resp = match req.since_seq {
        Some(since) => pull_incremental(&state, user.user_id, since).await?,
        None => pull_snapshot(&state, user.user_id, &req.snapshots).await?,
    };
    resp.max_seq = Some(max_seq);
    Ok(Json(resp))
}

/// Incremental pull: fold the change log after `since_seq` into per-path
/// last operations. Last op per path wins (a later upsert supersedes an
/// earlier delete and vice versa).
async fn pull_incremental(
    state: &SharedState,
    user_id: i64,
    since_seq: i64,
) -> Result<PullResponse, ApiError> {
    let rows = sqlx::query(
        "SELECT seq, path, op FROM changes WHERE user_id = $1 AND seq > $2 ORDER BY seq",
    )
    .bind(user_id)
    .bind(since_seq)
    .fetch_all(&state.pool)
    .await
    .map_err(|e| server_error(e))?;

    let changes: Vec<ChangeEntry> = rows
        .iter()
        .map(|r| ChangeEntry {
            seq: r.get("seq"),
            path: r.get("path"),
            op: r.get("op"),
        })
        .collect();

    // Last operation per path decides what the client must do.
    let mut last_op: std::collections::BTreeMap<&str, &str> = std::collections::BTreeMap::new();
    for c in &changes {
        last_op.insert(c.path.as_str(), c.op.as_str());
    }

    let mut to_pull = Vec::new();
    let mut to_delete: Vec<String> = Vec::new();
    for (path, op) in last_op {
        if op == "delete" {
            to_delete.push(path.to_owned());
            continue;
        }
        // Upsert: serve the current content. Metadata says live but disk
        // disagrees -> treat as deleted so the client converges (same
        // self-healing rule as snapshot mode).
        match storage::read_file(state, user_id, path).await {
            Some(content) => {
                let hash = FileSnapshot::hash_content(&content);
                to_pull.push(ToPull {
                    path: path.to_owned(),
                    hash,
                    size: content.len() as u64,
                    content_base64: B64.encode(&content),
                });
            }
            None => to_delete.push(path.to_owned()),
        }
    }
    to_delete.sort();
    to_delete.dedup();

    Ok(PullResponse {
        to_pull,
        to_delete,
        // No server-side diff in incremental mode: the client diffs locally
        // against its base, which is the authoritative conflict decision.
        conflicts: Vec::new(),
        max_seq: None,
        changes: Some(changes),
    })
}

/// Snapshot pull (legacy behavior, byte-for-byte compatible responses apart
/// from the added `max_seq` field).
async fn pull_snapshot(
    state: &SharedState,
    user_id: i64,
    snapshot: &[PullEntry],
) -> Result<PullResponse, ApiError> {
    let meta = load_meta(state, user_id).await.map_err(|e| server_error(e))?;

    let client_snaps: Vec<FileSnapshot> = snapshot
        .iter()
        .map(|e| FileSnapshot {
            path: e.path.clone(),
            hash: e.hash.clone(),
            mtime: 0,
        })
        .collect();
    let server_snaps: Vec<FileSnapshot> = meta
        .iter()
        .filter(|m| !m.deleted)
        .map(|m| FileSnapshot {
            path: m.path.clone(),
            hash: m.hash.clone(),
            mtime: 0,
        })
        .collect();

    // Empty base: client-only -> PushNew (client pushes, not our business
    // here), server-only -> PullNew, both present & differing -> Conflict.
    let actions = diff(&client_snaps, &server_snaps, &[]);

    let mut to_pull = Vec::new();
    let mut conflicts = Vec::new();
    let mut to_delete: Vec<String> = Vec::new();

    for action in actions {
        match action {
            Action::PullNew(s) => match storage::read_file(state, user_id, &s.path).await {
                Some(content) => to_pull.push(ToPull {
                    path: s.path,
                    hash: s.hash,
                    size: content.len() as u64,
                    content_base64: B64.encode(&content),
                }),
                // Metadata says live but disk disagrees: treat as deleted so
                // the client converges (self-healing for lost files).
                None => to_delete.push(s.path),
            },
            Action::Conflict { path, .. } => {
                if let Some(m) = meta.iter().find(|m| m.path == path && !m.deleted) {
                    conflicts.push(path.clone());
                    // Server copy rides along in to_pull for .conflict.md.
                    match storage::read_file(state, user_id, &path).await {
                        Some(content) => to_pull.push(ToPull {
                            path,
                            hash: m.hash.clone(),
                            size: content.len() as u64,
                            content_base64: B64.encode(&content),
                        }),
                        None => to_delete.push(path),
                    }
                }
            }
            _ => {}
        }
    }

    // Server-side deletions: client still has the path, meta says deleted.
    for entry in snapshot {
        if meta.iter().any(|m| m.path == entry.path && m.deleted) {
            to_delete.push(entry.path.clone());
        }
    }
    to_delete.sort();
    to_delete.dedup();
    conflicts.sort();

    Ok(PullResponse { to_pull, to_delete, conflicts, max_seq: None, changes: None })
}

/// GET /api/sync/sse — one bare "changed" event per push that lands for this
/// user. No replay on reconnect: clients do a full diff on (re)connect.
pub async fn sse(
    State(state): State<SharedState>,
    user: crate::auth::AuthUser,
) -> Sse<impl Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>>> {
    let rx = {
        let mut map = state.events.lock().await;
        let sender = map
            .entry(user.user_id)
            .or_insert_with(|| tokio::sync::broadcast::channel(64).0);
        sender.subscribe()
    };
    // Lock events ride the same SSE connection under a second event name.
    let rx_locks = {
        let mut map = state.lock_events.lock().await;
        let sender = map
            .entry(user.user_id)
            .or_insert_with(|| tokio::sync::broadcast::channel(64).0);
        sender.subscribe()
    };

    let changed = BroadcastStream::new(rx).map(|_item| {
        // Lagged receivers just get the next signal; closed means shutdown.
        Ok::<_, std::convert::Infallible>(
            axum::response::sse::Event::default().event("changed").data("1"),
        )
    });
    let lock_events = BroadcastStream::new(rx_locks).map(|item| match item {
        Ok(payload) => Ok::<_, std::convert::Infallible>(
            axum::response::sse::Event::default().event("lock_changed").data(payload),
        ),
        // Lagged lock receivers fall back to a bare change signal (harmless:
        // clients re-check lock state on demand).
        Err(_) => Ok(axum::response::sse::Event::default().event("changed").data("1")),
    });
    let stream = changed.merge(lock_events);
    Sse::new(stream).keep_alive(axum::response::sse::KeepAlive::default())
}
