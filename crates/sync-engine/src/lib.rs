//! Sync engine core, shared by the desktop/web clients and the server.
//!
//! Pure snapshot comparison: two [`FileSnapshot`] sets in, one [`Action`] per
//! differing path out. No I/O, no clocks — fully deterministic and testable.
//! Conflicts never drop data: they surface as [`Action::Conflict`] so the app
//! keeps both versions (`xxx.conflict.md` per docs/design.md).

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

/// One file's state in a snapshot set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSnapshot {
    /// Path relative to the store root, `/`-separated.
    pub path: String,
    /// blake3 hash, hex-encoded.
    pub hash: String,
    /// Last modification time, seconds since UNIX epoch.
    pub mtime: u64,
}

impl FileSnapshot {
    /// Hash file content with blake3 into the hex form used by snapshots.
    pub fn hash_content(content: &[u8]) -> String {
        blake3::hash(content).to_hex().to_string()
    }
}

/// The decided action for one path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Exists only locally (or local content is newer by snapshot comparison):
    /// upload local version to the peer.
    PushNew(FileSnapshot),
    /// Exists only remotely: download remote version locally.
    PullNew(FileSnapshot),
    /// Both sides changed differently: keep both versions, user resolves.
    Conflict {
        path: String,
        local: FileSnapshot,
        remote: FileSnapshot,
    },
}

impl Action {
    pub fn path(&self) -> &str {
        match self {
            Action::PushNew(s) | Action::PullNew(s) => &s.path,
            Action::Conflict { path, .. } => path,
        }
    }
}

/// Compare a local snapshot set against a remote one, using `base` (the last
/// synced state) to tell one-sided changes from conflicts. Paths absent from
/// `base` fall back to presence rules (only local → push, only remote → pull).
///
/// Rules per path present in any set:
/// - neither side changed vs base → nothing
/// - only local changed (or missing remotely) → `PushNew`
/// - only remote changed (or missing locally) → `PullNew`
/// - both changed to different content → `Conflict` (never a silent
///   overwrite; the app keeps both versions per docs/design.md)
/// - local deletion (path in base, absent locally, present remotely) →
///   nothing yet: deletion propagation needs a dedicated action type and is
///   out of skeleton scope
///
/// Results are sorted by path for determinism.
pub fn diff(
    local: &[FileSnapshot],
    remote: &[FileSnapshot],
    base: &[FileSnapshot],
) -> Vec<Action> {
    fn by_path(items: &[FileSnapshot]) -> BTreeMap<&str, &FileSnapshot> {
        items.iter().map(|s| (s.path.as_str(), s)).collect()
    }
    let local_by_path = by_path(local);
    let remote_by_path = by_path(remote);
    let base_by_path = by_path(base);

    let mut actions = Vec::new();
    let paths: Vec<&str> = local_by_path
        .keys()
        .chain(remote_by_path.keys())
        .copied()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();

    for path in paths {
        let l = local_by_path.get(path).copied();
        let r = remote_by_path.get(path).copied();
        let b = base_by_path.get(path).copied();

        let local_changed = match (l, b) {
            (Some(l), Some(b)) => l.hash != b.hash,
            (Some(_), None) => true, // new locally
            (None, Some(_)) => true, // deleted locally
            (None, None) => false,
        };
        let remote_changed = match (r, b) {
            (Some(r), Some(b)) => r.hash != b.hash,
            (Some(_), None) => true,
            (None, Some(_)) => true,
            (None, None) => false,
        };

        let action = match (l, r) {
            (Some(l), None) => Action::PushNew(l.clone()),
            (None, Some(_)) if b.is_some() => {
                // Local deletion with no Delete action type yet: deferred, see
                // README (skeleton scope). Doing nothing keeps data safe.
                continue;
            }
            (None, Some(r)) => Action::PullNew(r.clone()),
            (Some(l), Some(r)) => match (local_changed, remote_changed) {
                (true, true) => {
                    if l.hash != r.hash {
                        Action::Conflict {
                            path: path.to_string(),
                            local: l.clone(),
                            remote: r.clone(),
                        }
                    } else {
                        continue;
                    }
                }
                (true, false) => Action::PushNew(l.clone()),
                (false, true) => Action::PullNew(r.clone()),
                (false, false) => continue,
            },
            (None, None) => unreachable!(),
        };
        actions.push(action);
    }
    actions
}

#[cfg(test)]
mod tests;
