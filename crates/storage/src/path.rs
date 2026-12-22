//! Virtual-path normalization shared by every backend (disk, memory,
//! IndexedDB), so all targets agree on what a valid path is.
//!
//! A valid virtual path is: relative, `/`-separated (with `\` accepted and
//! normalized to `/`), without `..` escapes, no empty result. The private
//! trash area (`.trash`) is never addressable through [`crate::StorageBackend`]
//! methods — see [`is_trash`].

use std::path::Path;

use crate::{StorageError, StorageResult};

/// Name of the private soft-delete area inside a backend.
pub const TRASH_DIR: &str = ".trash";

/// Normalize a virtual path: reject absolute paths, `..` escapes and empty
/// results, returning the path with cleaned `/`-separated components.
/// Errors carry the offending path, matching the historical disk-backend
/// behavior.
pub fn normalize(path: &str) -> StorageResult<String> {
    if path.starts_with('/') || path.starts_with('\\') || Path::new(path).is_absolute() {
        return Err(StorageError::NotFound(path.to_string()));
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in path.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop().ok_or_else(|| StorageError::NotFound(path.to_string()))?;
            }
            _ => parts.push(seg),
        }
    }
    if parts.is_empty() {
        return Err(StorageError::NotFound(path.to_string()));
    }
    Ok(parts.join("/"))
}

/// True if a normalized path points into the private trash area. Backends
/// must refuse read/write/stat/delete on such paths through the regular
/// [`crate::StorageBackend`] methods.
pub fn is_trash(clean: &str) -> bool {
    clean == TRASH_DIR || clean.starts_with(&format!("{TRASH_DIR}/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_separators_and_dot_segments() {
        assert_eq!(normalize("a/b/c.md").unwrap(), "a/b/c.md");
        let bs = char::from_u32(92).unwrap();
        assert_eq!(normalize(&format!("a{bs}b{bs}c.md")).unwrap(), "a/b/c.md");
        assert_eq!(normalize("./a/./b.md").unwrap(), "a/b.md");
        assert_eq!(normalize("a/b/../c.md").unwrap(), "a/c.md");
    }

    #[test]
    fn rejects_bad_paths() {
        for bad in ["", ".", "..", "/abs", "../x", "a/../../x"] {
            assert!(normalize(bad).is_err(), "should reject {bad}");
        }
        // Windows-style absolute path (drive letter).
        let bs = char::from_u32(92).unwrap();
        assert!(normalize(&format!("C:{bs}abs{bs}x.md")).is_err());
    }

    #[test]
    fn trash_detection() {
        assert!(is_trash(".trash"));
        assert!(is_trash(".trash/a.md"));
        assert!(!is_trash(".trashdir/a.md"));
        assert!(!is_trash("a.md"));
    }
}
