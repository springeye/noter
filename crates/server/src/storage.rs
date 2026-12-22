//! Server-side file storage: content lives on disk (`data/<user_id>/<path>`),
//! PostgreSQL only holds metadata. Paths are `/`-separated and validated
//! before touching the filesystem.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use crate::SharedState;

/// Reject absolute paths, traversal, and empty segments. Input is normalized
/// to `/` separators first (matching sync-engine's path normalization).
pub fn sanitize_path(raw: &str) -> Option<String> {
    let path = raw.replace('\\', "/");
    if path.is_empty() || path.starts_with('/') {
        return None;
    }
    for seg in path.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
    }
    Some(path)
}

fn user_dir(state: &SharedState, user_id: i64) -> PathBuf {
    state.data_dir.join(user_id.to_string())
}

/// Write (or overwrite) a user file on disk.
pub async fn write_file(
    state: &SharedState,
    user_id: i64,
    path: &str,
    content: &[u8],
) -> std::io::Result<()> {
    let full = user_dir(state, user_id).join(path);
    if let Some(parent) = full.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::write(full, content).await
}

/// Read a user file. `None` = missing or unreadable on disk.
pub async fn read_file(state: &SharedState, user_id: i64, path: &str) -> Option<Vec<u8>> {
    let full = user_dir(state, user_id).join(path);
    tokio::fs::read(full).await.ok()
}

/// Delete a user file from disk; missing files are fine.
pub async fn delete_file(state: &SharedState, user_id: i64, path: &str) {
    let full = user_dir(state, user_id).join(path);
    let _ = tokio::fs::remove_file(full).await;
}
