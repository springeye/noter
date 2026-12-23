//! Edit-session locks (collab route D, phase 1).
//!
//! An exclusive, heartbeated "editing lock" per (user vault, path). While a
//! lock is live, pushes for that path from anyone other than the holder are
//! rejected; the holder's own push releases the lock (writing is giving up
//! the editing right, which prevents deadlocks from lost clients).
//!
//! Semantics:
//! - In-memory only (`AppState.locks`), single-instance deployment; locks are
//!   lost on restart, which is safe: a lost lock can always be re-acquired.
//!   Durable lock persistence is left for a future iteration (only needed if
//!   lock state must survive restarts or span multiple server instances).
//! - Expiry is LAZY: there is no background sweeper. A lock counts as expired
//!   when `now - last_heartbeat >= state.lock_ttl_secs` and any competing
//!   operation (acquire / heartbeat / release / push gate / active list)
//!   prunes it on sight. Trade-off: an expired lock lingers in
//!   `GET /api/locks/active` until someone touches it, but a vanished client
//!   blocks nobody after the TTL instead of after its last heartbeat.
//! - Holder identity: `owner_user_id` + client-supplied `session_id`
//!   (optional; omitted session ids share the implicit "" session). Locks are
//!   scoped per vault (key includes user_id), so "someone else" today means
//!   another editing session of the same account; once shared vaults land
//!   (route D phase 2) the same code path conflicts across users, and 409
//!   bodies / SSE events already name the holder via `holder_email`.
//! - Push entries accept an optional `session_id` so the holder's push can
//!   claim (and thereby release) its lock; a sessionless push is rejected
//!   while any live lock exists.
//! - SSE: every acquire / release / expiry broadcasts a `lock_changed` event
//!   (JSON with `change`, `path`, `holder_email`) on the owner's SSE stream.
//!
//! Wire contract (see README "API Overview"):
//! - acquire:   `{path, session_id?}` -> `200 {path, holder_email}` (also the
//!   renewal path for the same holder) | `409 {error, holder_email}`
//! - heartbeat: `{path, session_id?}` -> `200 {path}` | `409 {error, holder_email?}`
//! - release:   `{path, session_id?}` -> `200 {path}` (idempotent) | `409 {error, holder_email}`
//! - active:    Bearer -> `200 {locks: [{path, session_id, last_heartbeat}]}`

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::{Json, extract::State, http::StatusCode};
use serde::Deserialize;
use sqlx::Row;
use tokio::sync::Mutex;

use crate::{ApiError, SharedState, storage::sanitize_path};

/// One live edit-session lock. Keyed in the table by (vault user_id, path);
/// `owner_user_id` is the lock HOLDER (identical today: one vault per user).
#[derive(Debug, Clone)]
pub struct LockEntry {
    pub owner_user_id: i64,
    pub session_id: String,
    /// Unix seconds of the last heartbeat / acquire.
    pub last_heartbeat: i64,
}

/// In-memory lock table: (vault user_id, path) -> lock.
#[derive(Default)]
pub struct LockTable(pub Mutex<HashMap<(i64, String), LockEntry>>);

impl LockTable {
    /// Test hook: overwrite the heartbeat timestamp of one lock to simulate
    /// heartbeat aging without real sleeps. Returns whether a lock existed.
    pub async fn force_heartbeat(&self, user_id: i64, path: &str, secs: i64) -> bool {
        let mut map = self.0.lock().await;
        let key = (user_id, String::from(path));
        match map.get_mut(&key) {
            Some(l) => {
                l.last_heartbeat = secs;
                true
            }
            None => false,
        }
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn bad_request(msg: &str) -> ApiError {
    (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": msg })))
}

/// Email of a user id, for 409 bodies and SSE payloads.
async fn email_of(state: &SharedState, user_id: i64) -> String {
    sqlx::query("SELECT email FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten()
        .and_then(|r| r.try_get::<String, _>("email").ok())
        .unwrap_or_else(|| String::from("unknown"))
}

/// Broadcast a `lock_changed` SSE event to the vault owner's connections.
/// Errors are ignored (no listeners): clients learn about locks on demand.
pub fn notify_lock_changed(
    state: &SharedState,
    user_id: i64,
    change: &str,
    path: &str,
    holder_email: &str,
) {
    let payload = serde_json::json!({
        "change": change,
        "path": path,
        "holder_email": holder_email,
    })
    .to_string();
    let state = Arc::clone(state);
    tokio::spawn(async move {
        let mut map = state.lock_events.lock().await;
        let sender = map
            .entry(user_id)
            .or_insert_with(|| tokio::sync::broadcast::channel(64).0);
        let _ = sender.send(payload);
    });
}

#[derive(Deserialize)]
pub struct LockRequest {
    pub path: String,
    /// Client-generated editing-session id; optional. Holders are matched by
    /// (owner_user_id, session_id), so different sessions of the same account
    /// conflict with each other when they send distinct session ids.
    #[serde(default)]
    pub session_id: String,
}

fn is_live(entry: &LockEntry, ttl: i64, now: i64) -> bool {
    now - entry.last_heartbeat < ttl
}

/// POST /api/locks/acquire — take the lock, or renew it when the caller is
/// already the holder. 409 {error, holder_email} when someone else holds a
/// live lock; an expired lock is pruned (broadcast as `expired`) and taken.
pub async fn acquire(
    State(state): State<SharedState>,
    user: crate::auth::AuthUser,
    Json(req): Json<LockRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let path = match sanitize_path(&req.path) {
        Some(p) => p,
        None => return Err(bad_request("invalid path")),
    };
    let ttl = state.lock_ttl_secs as i64;
    let now = now_secs();
    let email = email_of(&state, user.user_id).await;

    // Whether we may insert a fresh lock after the table probe below.
    let mut must_insert = true;
    // Some(holder_user_id) when a foreign expired lock was pruned on sight.
    let mut expired_holder: Option<i64> = None;

    {
        let mut map = state.locks.0.lock().await;
        let key = (user.user_id, path.clone());
        match map.get(&key) {
            Some(l) if l.owner_user_id == user.user_id && l.session_id == req.session_id => {
                // Renewal: same holder, refresh the heartbeat.
                let mut entry = l.clone();
                entry.last_heartbeat = now;
                map.insert(key.clone(), entry);
                must_insert = false;
            }
            Some(l) if is_live(l, ttl, now) => {
                let holder_id = l.owner_user_id;
                drop(map);
                let holder_email = email_of(&state, holder_id).await;
                return Err((
                    StatusCode::CONFLICT,
                    Json(serde_json::json!({
                        "error": format!("path is locked by {holder_email}"),
                        "holder_email": holder_email,
                    })),
                ));
            }
            Some(_) => {
                // Foreign expired lock: prune on sight (lazy expiry).
                let old = map.remove(&key).unwrap();
                expired_holder = Some(old.owner_user_id);
            }
            None => {}
        }
    }

    if let Some(holder_id) = expired_holder {
        let old_email = email_of(&state, holder_id).await;
        notify_lock_changed(&state, user.user_id, "expired", &path, &old_email);
    }

    if must_insert {
        state.locks.0.lock().await.insert(
            (user.user_id, path.clone()),
            LockEntry {
                owner_user_id: user.user_id,
                session_id: req.session_id.clone(),
                last_heartbeat: now,
            },
        );
        notify_lock_changed(&state, user.user_id, "acquired", &path, &email);
    }

    Ok(Json(serde_json::json!({ "path": path, "holder_email": email })))
}

/// POST /api/locks/heartbeat — refresh a lock the caller holds. Any other
/// caller (no lock, foreign live lock) gets 409; a foreign expired lock is
/// pruned and reported as "no active lock".
pub async fn heartbeat(
    State(state): State<SharedState>,
    user: crate::auth::AuthUser,
    Json(req): Json<LockRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let path = match sanitize_path(&req.path) {
        Some(p) => p,
        None => return Err(bad_request("invalid path")),
    };
    let ttl = state.lock_ttl_secs as i64;
    let now = now_secs();

    let holder_id = {
        let mut map = state.locks.0.lock().await;
        let key = (user.user_id, path.clone());
        match map.get(&key) {
            Some(l) if l.owner_user_id == user.user_id && l.session_id == req.session_id => {
                let mut entry = l.clone();
                entry.last_heartbeat = now;
                map.insert(key, entry);
                None
            }
            Some(l) if is_live(l, ttl, now) => Some(l.owner_user_id),
            _ => {
                // No lock, or a foreign lock whose heartbeat already expired:
                // nothing to beat. Prune (lazy expiry) and 409.
                map.remove(&key);
                None
            }
        }
    };

    match holder_id {
        None => {
            // Either renewed above, or no live lock at all: distinguish by
            // re-reading the table.
            let live = {
                let map = state.locks.0.lock().await;
                map.get(&(user.user_id, path.clone()))
                    .map(|l| l.owner_user_id == user.user_id && l.session_id == req.session_id)
                    .unwrap_or(false)
            };
            if live {
                Ok(Json(serde_json::json!({ "path": path })))
            } else {
                Err((
                    StatusCode::CONFLICT,
                    Json(serde_json::json!({ "error": "no active lock for this path" })),
                ))
            }
        }
        Some(hid) => {
            let holder_email = email_of(&state, hid).await;
            Err((
                StatusCode::CONFLICT,
                Json(serde_json::json!({
                    "error": format!("path is locked by {holder_email}"),
                    "holder_email": holder_email,
                })),
            ))
        }
    }
}

/// POST /api/locks/release — drop a lock the caller holds; idempotent when
/// there is no live lock (an expired foreign lock is pruned). 409 when
/// someone else holds a live lock.
pub async fn release(
    State(state): State<SharedState>,
    user: crate::auth::AuthUser,
    Json(req): Json<LockRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let path = match sanitize_path(&req.path) {
        Some(p) => p,
        None => return Err(bad_request("invalid path")),
    };
    let ttl = state.lock_ttl_secs as i64;
    let now = now_secs();
    let email = email_of(&state, user.user_id).await;

    let mut map = state.locks.0.lock().await;
    let key = (user.user_id, path.clone());
    match map.get(&key) {
        Some(l) if l.owner_user_id == user.user_id && l.session_id == req.session_id => {
            map.remove(&key);
            drop(map);
            notify_lock_changed(&state, user.user_id, "released", &path, &email);
            Ok(Json(serde_json::json!({ "path": path })))
        }
        Some(l) if is_live(l, ttl, now) => {
            let holder_id = l.owner_user_id;
            drop(map);
            let holder_email = email_of(&state, holder_id).await;
            Err((
                StatusCode::CONFLICT,
                Json(serde_json::json!({
                    "error": format!("path is locked by {holder_email}"),
                    "holder_email": holder_email,
                })),
            ))
        }
        _ => {
            map.remove(&key);
            Ok(Json(serde_json::json!({ "path": path })))
        }
    }
}

/// GET /api/locks/active — the caller's own (non-expired) locks, pruning
/// expired entries for this user along the way.
pub async fn active(
    State(state): State<SharedState>,
    user: crate::auth::AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    let ttl = state.lock_ttl_secs as i64;
    let now = now_secs();

    let mut map = state.locks.0.lock().await;
    let expired: Vec<(i64, String)> = map
        .iter()
        .filter(|(k, l)| k.0 == user.user_id && !is_live(l, ttl, now))
        .map(|(k, _)| (k.0, k.1.clone()))
        .collect();
    for key in &expired {
        map.remove(key);
    }

    let locks: Vec<serde_json::Value> = map
        .iter()
        .filter(|(k, l)| k.0 == user.user_id && l.owner_user_id == user.user_id)
        .map(|(k, l)| {
            serde_json::json!({
                "path": k.1,
                "session_id": l.session_id,
                "last_heartbeat": l.last_heartbeat,
            })
        })
        .collect();

    Ok(Json(serde_json::json!({ "locks": locks })))
}

/// Push gate: called per sanitized path before any write in
/// `POST /api/sync/push`. Returns `Some(reason)` when the entry must be
/// rejected because a live lock exists that the push cannot claim: the
/// claiming push must come from the vault owner AND carry the holder's
/// `session_id` (push entries accept an optional `session_id`; a sessionless
/// push cannot prove it owns the editing session). The holder's successful
/// push RELEASES the lock (writing = giving up the editing right), and an
/// expired lock is pruned + broadcast.
pub async fn push_gate(
    state: &SharedState,
    user_id: i64,
    path: &str,
    session_id: &str,
) -> Option<String> {
    let ttl = state.lock_ttl_secs as i64;
    let now = now_secs();

    let key = (user_id, String::from(path));
    let outcome = {
        let mut map = state.locks.0.lock().await;
        match map.get(&key) {
            Some(l) if is_live(l, ttl, now) => {
                let is_holder = l.owner_user_id == user_id
                    && !session_id.is_empty()
                    && l.session_id == session_id;
                if is_holder {
                    // Holder pushes: release the lock, let the write through.
                    map.remove(&key);
                    PushOutcome::HolderReleased
                } else {
                    PushOutcome::ForeignLive(l.owner_user_id)
                }
            }
            Some(_) => {
                // Expired foreign lock: prune on sight, let the write through.
                let old = map.remove(&key).unwrap();
                PushOutcome::ExpiredForeign(old.owner_user_id)
            }
            None => PushOutcome::Free,
        }
    };

    match outcome {
        PushOutcome::Free => None,
        PushOutcome::HolderReleased => {
            let email = email_of(state, user_id).await;
            notify_lock_changed(state, user_id, "released", path, &email);
            None
        }
        PushOutcome::ExpiredForeign(holder_id) => {
            let email = email_of(state, holder_id).await;
            notify_lock_changed(state, user_id, "expired", path, &email);
            None
        }
        PushOutcome::ForeignLive(holder_id) => {
            let email = email_of(state, holder_id).await;
            Some(format!("locked by {email}"))
        }
    }
}

enum PushOutcome {
    Free,
    HolderReleased,
    ExpiredForeign(i64),
    ForeignLive(i64),
}
