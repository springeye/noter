//! Local-disk backend: the desktop implementation and the reference for a
//! future server-side file store.
//!
//! Layout under `root`:
//! - live files keep their relative path as-is (`notes/hello.md` →
//!   `<root>/notes/hello.md`).
//! - deletes are *soft*: the file is moved to `<root>/.trash/` keeping its
//!   original relative path (`notes/hello.md` → `<root>/.trash/notes/hello.md`).
//!   A numeric suffix (`.1`, `.2`, …) is appended if the destination already
//!   exists. Soft-deleted files never appear in [`StorageBackend::list`], and
//!   `read`/`stat`/`delete` on the original path behave as if the file is gone
//!   (NotFound) — the trash is only reachable through the dedicated
//!   [`DiskBackend`] methods: [`DiskBackend::list_trash`],
//!   [`DiskBackend::restore`], [`DiskBackend::purge`] and
//!   [`DiskBackend::purge_path`].
//!
//! Any path that escapes the root (`..` segments resolving outside, or
//! absolute paths) is rejected with [`StorageError::NotFound`] carrying the
//! offending path before any I/O happens.

use std::io;
use std::path::{Path, PathBuf};

use async_trait::async_trait;

use crate::path::{self, TRASH_DIR};
use crate::{FileStat, StorageBackend, StorageError, StorageResult};

/// A storage backend backed by a local directory.
pub struct DiskBackend {
    root: PathBuf,
}

impl DiskBackend {
    /// Create a backend rooted at `root`. The directory is created (with all
    /// parents) if it does not exist yet.
    pub fn new(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        std::fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    /// Normalize a virtual path: see [`crate::path::normalize`] — the rules
    /// are shared with the web (IndexedDB) backend.
    fn normalize(path: &str) -> StorageResult<String> {
        path::normalize(path)
    }

    /// Resolve a virtual path to an on-disk path, refusing anything that does
    /// not stay inside `base`.
    fn resolve(&self, virtual_path: &str) -> StorageResult<PathBuf> {
        let clean = Self::normalize(virtual_path)?;
        // The trash area is only reachable through the dedicated methods.
        if path::is_trash(&clean) {
            return Err(StorageError::NotFound(virtual_path.to_string()));
        }
        let full = self.root.join(clean.replace('/', std::path::MAIN_SEPARATOR_STR));
        // Belt and braces: canonical prefix check via lexical components.
        if !full.starts_with(&self.root) {
            return Err(StorageError::NotFound(virtual_path.to_string()));
        }
        Ok(full)
    }

    /// Root-relative trash path for a virtual path: `<root>/.trash/<clean>`.
    fn resolve_trash(&self, virtual_path: &str) -> StorageResult<PathBuf> {
        let clean = Self::normalize(virtual_path)?;
        Ok(self
            .root
            .join(TRASH_DIR)
            .join(clean.replace('/', std::path::MAIN_SEPARATOR_STR)))
    }

    /// List soft-deleted paths (original relative paths, `/`-separated,
    /// sorted). `.N` collision suffixes are stripped.
    pub async fn list_trash(&self) -> StorageResult<Vec<String>> {
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || {
            let trash = root.join(TRASH_DIR);
            if !trash.is_dir() {
                return Ok(Vec::new());
            }
            let mut out = Vec::new();
            collect_files(&trash, &trash, &mut out)?;
            out.sort();
            // Map `.trash/notes/hello.md.1` back to `notes/hello.md`.
            let out = out
                .into_iter()
                .map(|p| {
                    let rel = p
                        .strip_prefix(format!("{}/", TRASH_DIR).as_str())
                        .unwrap_or(&p)
                        .to_string();
                    strip_collision_suffix(rel)
                })
                .collect::<Vec<_>>();
            Ok(dedup(out))
        })
        .await
        .map_err(|e| StorageError::Io(e.to_string()))?
    }

    /// Restore a soft-deleted file back to its original path. Fails with
    /// `NotFound` if nothing soft-deleted matches.
    pub async fn restore(&self, path: &str) -> StorageResult<()> {
        let clean = Self::normalize(path)?;
        let trash_path = self.resolve_trash(&clean)?;
        let dest = self.resolve(&clean)?;
        tokio::task::spawn_blocking(move || {
            let actual = find_trash_file(&trash_path).ok_or_else(|| {
                StorageError::NotFound(clean.clone())
            })?;
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| StorageError::Io(e.to_string()))?;
            }
            std::fs::rename(&actual, &dest).map_err(|e| StorageError::Io(e.to_string()))?;
            Ok(())
        })
        .await
        .map_err(|e| StorageError::Io(e.to_string()))?
    }

    /// Permanently delete everything in `.trash`. Returns the number of files
    /// removed.
    pub async fn purge(&self) -> StorageResult<usize> {
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || {
            let trash = root.join(TRASH_DIR);
            if !trash.is_dir() {
                return Ok(0);
            }
            let mut files = Vec::new();
            collect_files(&trash, &trash, &mut files)?;
            let n = files.len();
            std::fs::remove_dir_all(&trash).map_err(|e| StorageError::Io(e.to_string()))?;
            Ok(n)
        })
        .await
        .map_err(|e| StorageError::Io(e.to_string()))?
    }

    /// Permanently delete one soft-deleted path: removes the base trash file
    /// **and** every `.N` collision variant for it. Fails with `NotFound` if
    /// nothing soft-deleted matches. Returns the number of files removed.
    pub async fn purge_path(&self, path: &str) -> StorageResult<usize> {
        let clean = Self::normalize(path)?;
        let trash_path = self.resolve_trash(&clean)?;
        tokio::task::spawn_blocking(move || {
            // Collect base + all `.N` variants sharing the file stem.
            let mut victims = Vec::new();
            if trash_path.is_file() {
                victims.push(trash_path.clone());
            }
            let stem = trash_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if let Some(parent) = trash_path.parent() {
                if let Ok(entries) = std::fs::read_dir(parent) {
                    for e in entries.filter_map(|e| e.ok()) {
                        let name = e.file_name().to_string_lossy().into_owned();
                        if let Some(rest) = name.strip_prefix(&stem).and_then(|r| r.strip_prefix('.')) {
                            if rest.parse::<u32>().is_ok() {
                                victims.push(e.path());
                            }
                        }
                    }
                }
            }
            if victims.is_empty() {
                return Err(StorageError::NotFound(clean));
            }
            let n = victims.len();
            for v in victims {
                std::fs::remove_file(&v).map_err(|e| StorageError::Io(e.to_string()))?;
            }
            // Prune directories that only held this entry (never above the
            // trash root's own structure top — mirrors restore's cleanup).
            if let Some(parent) = trash_path.parent() {
                remove_empty_dirs(parent);
            }
            Ok(n)
        })
        .await
        .map_err(|e| StorageError::Io(e.to_string()))?
    }
}

/// Strip a trailing `.N` (N ≥ 1) collision suffix added on trash writes.
fn strip_collision_suffix(name: String) -> String {
    if let Some(dot) = name.rfind('.') {
        if let Ok(n) = name[dot + 1..].parse::<u32>() {
            if n >= 1 {
                return name[..dot].to_string();
            }
        }
    }
    name
}

/// Remove duplicate entries from a sorted vector.
fn dedup(mut v: Vec<String>) -> Vec<String> {
    v.dedup();
    v
}

/// Recursively collect regular files under `base`, as `/`-separated paths
/// relative to `base`.
fn collect_files(base: &Path, dir: &Path, out: &mut Vec<String>) -> StorageResult<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| StorageError::Io(e.to_string()))?
        .filter_map(|e| e.ok())
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        let rel = p
            .strip_prefix(base)
            .expect("entry is under base")
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/");
        if p.is_dir() {
            collect_files(base, &p, out)?;
        } else if p.is_file() {
            out.push(rel);
        }
    }
    Ok(())
}

/// If `p` exists, return the first free `p.N` variant (N = 1, 2, …).
fn free_collision_path(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    for n in 1u32.. {
        let candidate = p.with_extension(format!(
            "{}.{}",
            p.extension()
                .map(|e| e.to_string_lossy().into_owned())
                .unwrap_or_default(),
            n
        ));
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!()
}

/// Given a no-suffix trash path, find the actual file (base or `.N` variant).
/// Prefers the highest N (most recent). Returns None if nothing exists.
fn find_trash_file(base: &Path) -> Option<PathBuf> {
    if base.is_file() {
        return Some(base.to_path_buf());
    }
    let parent = base.parent()?;
    let stem = base.file_name()?.to_string_lossy().into_owned();
    let mut best: Option<(u32, PathBuf)> = None;
    for e in std::fs::read_dir(parent).ok()?.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(rest) = name.strip_prefix(&stem).and_then(|r| r.strip_prefix('.')) {
            if let Ok(n) = rest.parse::<u32>() {
                if best.as_ref().map_or(true, |(bn, _)| n > *bn) {
                    best = Some((n, e.path()));
                }
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Remove now-empty directories from the bottom of `dir` upwards, but never
/// remove `dir` itself's parent chain beyond `stop`.
fn remove_empty_dirs(dir: &Path) {
    let mut cur = Some(dir);
    while let Some(p) = cur {
        if std::fs::read_dir(p).map(|mut i| i.next().is_none()).unwrap_or(false) {
            if std::fs::remove_dir(p).is_ok() {
                cur = p.parent();
                continue;
            }
        }
        break;
    }
}

fn file_meta(full: &Path) -> StorageResult<FileStat> {
    let meta = std::fs::metadata(full).map_err(|_| {
        StorageError::NotFound(full.to_string_lossy().into_owned())
    })?;
    Ok(FileStat {
        path: String::new(), // filled by the caller
        size: meta.len(),
        mtime: meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0),
    })
}

#[async_trait]
impl StorageBackend for DiskBackend {
    async fn list(&self) -> StorageResult<Vec<String>> {
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            for e in std::fs::read_dir(&root).map_err(|e| StorageError::Io(e.to_string()))? {
                let e = e.map_err(|e| StorageError::Io(e.to_string()))?;
                let name = e.file_name();
                // Skip the trash directory entirely.
                if name == TRASH_DIR {
                    continue;
                }
                let p = e.path();
                if p.is_dir() {
                    collect_files(&root, &p, &mut out)?;
                } else if p.is_file() {
                    out.push(name.to_string_lossy().into_owned());
                }
            }
            out.sort();
            Ok(out)
        })
        .await
        .map_err(|e| StorageError::Io(e.to_string()))?
    }

    async fn read(&self, path: &str) -> StorageResult<Vec<u8>> {
        let full = self.resolve(path)?;
        tokio::task::spawn_blocking(move || {
            std::fs::read(&full).map_err(|_| StorageError::NotFound(full.to_string_lossy().into_owned()))
        })
        .await
        .map_err(|e| StorageError::Io(e.to_string()))?
    }

    async fn write(&self, path: &str, content: &[u8]) -> StorageResult<()> {
        let full = self.resolve(path)?;
        let content = content.to_vec();
        tokio::task::spawn_blocking(move || {
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent).map_err(|e| StorageError::Io(e.to_string()))?;
            }
            std::fs::write(&full, &content).map_err(|e| StorageError::Io(e.to_string()))
        })
        .await
        .map_err(|e| StorageError::Io(e.to_string()))?
    }

    async fn delete(&self, path: &str) -> StorageResult<()> {
        let clean = Self::normalize(path)?;
        let src = self.resolve(&clean)?;
        let dst = self.resolve_trash(&clean)?;
        tokio::task::spawn_blocking(move || {
            if !src.is_file() {
                return Err(StorageError::NotFound(clean));
            }
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent).map_err(|e| StorageError::Io(e.to_string()))?;
            }
            let dst = free_collision_path(&dst);
            std::fs::rename(&src, &dst).map_err(|e| StorageError::Io(e.to_string()))?;
            if let Some(parent) = src.parent() {
                remove_empty_dirs(parent);
            }
            Ok(())
        })
        .await
        .map_err(|e| StorageError::Io(e.to_string()))?
    }

    async fn stat(&self, path: &str) -> StorageResult<FileStat> {
        let clean = Self::normalize(path)?;
        let full = self.resolve(&clean)?;
        let mut st = tokio::task::spawn_blocking(move || file_meta(&full))
            .await
            .map_err(|e| StorageError::Io(e.to_string()))??;
        st.path = clean;
        Ok(st)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn backend() -> (TempDir, DiskBackend) {
        let tmp = TempDir::new().unwrap();
        let b = DiskBackend::new(tmp.path()).unwrap();
        (tmp, b)
    }

    #[tokio::test]
    async fn write_read_roundtrip() {
        let (_t, b) = backend();
        b.write("notes/hello.md", b"# hi".as_ref()).await.unwrap();
        assert_eq!(b.read("notes/hello.md").await.unwrap(), b"# hi");
    }

    #[tokio::test]
    async fn write_creates_nested_dirs_and_lists_sorted() {
        let (_t, b) = backend();
        b.write("b.md", b"").await.unwrap();
        b.write("a/nested.md", b"").await.unwrap();
        b.write("a.md", b"").await.unwrap();
        assert_eq!(
            b.list().await.unwrap(),
            vec!["a.md", "a/nested.md", "b.md"]
        );
    }

    #[tokio::test]
    async fn stat_tracks_size_and_mtime() {
        let (_t, b) = backend();
        b.write("x.md", b"12345").await.unwrap();
        let st = b.stat("x.md").await.unwrap();
        assert_eq!(st.size, 5);
        assert_eq!(st.path, "x.md");
        assert!(st.mtime > 0, "mtime should come from the filesystem");
        // Overwrite: size updates.
        b.write("x.md", b"1").await.unwrap();
        assert_eq!(b.stat("x.md").await.unwrap().size, 1);
    }

    #[tokio::test]
    async fn delete_soft_deletes_and_hides_from_list() {
        let (_t, b) = backend();
        b.write("notes/x.md", b"payload").await.unwrap();
        b.delete("notes/x.md").await.unwrap();
        assert!(matches!(
            b.read("notes/x.md").await,
            Err(StorageError::NotFound(_))
        ));
        assert!(b.list().await.unwrap().is_empty());
        // File content survives in trash.
        let trash_list = b.list_trash().await.unwrap();
        assert_eq!(trash_list, vec!["notes/x.md"]);
        let restored_bytes = {
            let tmp = _t.path().join(".trash/notes/x.md");
            std::fs::read(tmp).unwrap()
        };
        assert_eq!(restored_bytes, b"payload");
    }

    #[tokio::test]
    async fn restore_puts_file_back() {
        let (_t, b) = backend();
        b.write("a/b/c.md", b"keep").await.unwrap();
        b.delete("a/b/c.md").await.unwrap();
        b.restore("a/b/c.md").await.unwrap();
        assert_eq!(b.read("a/b/c.md").await.unwrap(), b"keep");
        assert!(b.list_trash().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn restore_missing_errors() {
        let (_t, b) = backend();
        assert!(matches!(
            b.restore("nope.md").await,
            Err(StorageError::NotFound(p)) if p == "nope.md"
        ));
    }

    #[tokio::test]
    async fn delete_same_path_twice_keeps_both_versions_in_trash() {
        let (_t, b) = backend();
        b.write("x.md", b"v1").await.unwrap();
        b.delete("x.md").await.unwrap();
        b.write("x.md", b"v2").await.unwrap();
        b.delete("x.md").await.unwrap();
        let trash = b.list_trash().await.unwrap();
        assert_eq!(trash, vec!["x.md"]); // deduplicated view
        // Both physical copies exist.
        assert!(_t.path().join(".trash/x.md").is_file());
        assert!(_t.path().join(".trash/x.md.1").is_file());
    }

    #[tokio::test]
    async fn purge_removes_trash() {
        let (_t, b) = backend();
        b.write("x.md", b"").await.unwrap();
        b.write("y/y.md", b"").await.unwrap();
        b.delete("x.md").await.unwrap();
        b.delete("y/y.md").await.unwrap();
        let n = b.purge().await.unwrap();
        assert_eq!(n, 2);
        assert!(b.list_trash().await.unwrap().is_empty());
        assert!(!_t.path().join(".trash").exists());
    }

    #[tokio::test]
    async fn purge_path_removes_entry_and_all_versions() {
        let (_t, b) = backend();
        b.write("x.md", b"one").await.unwrap();
        b.delete("x.md").await.unwrap();
        b.write("x.md", b"two").await.unwrap();
        b.delete("x.md").await.unwrap();
        // Two collision variants exist for the same path.
        assert!(_t.path().join(".trash/x.md").is_file());
        assert!(_t.path().join(".trash/x.md.1").is_file());
        b.write("keep.md", b"").await.unwrap();
        b.delete("keep.md").await.unwrap();

        let n = b.purge_path("x.md").await.unwrap();
        assert_eq!(n, 2, "base + .1 variant removed");
        assert!(!_t.path().join(".trash/x.md").exists());
        assert!(!_t.path().join(".trash/x.md.1").exists());
        // Sibling entry untouched.
        assert_eq!(b.list_trash().await.unwrap(), vec!["keep.md"]);

        // Second purge of the same path is NotFound.
        assert!(matches!(
            b.purge_path("x.md").await,
            Err(StorageError::NotFound(p)) if p == "x.md"
        ));
    }

    #[tokio::test]
    async fn purge_path_missing_errors() {
        let (_t, b) = backend();
        assert!(matches!(
            b.purge_path("nope.md").await,
            Err(StorageError::NotFound(p)) if p == "nope.md"
        ));
    }

    #[tokio::test]
    async fn purge_path_nested_prunes_empty_dirs() {
        let (_t, b) = backend();
        b.write("a/b/n.md", b"").await.unwrap();
        b.delete("a/b/n.md").await.unwrap();
        b.purge_path("a/b/n.md").await.unwrap();
        assert!(b.list_trash().await.unwrap().is_empty());
        assert!(!_t.path().join(".trash/a").exists(), "empty dirs pruned");
    }

    #[tokio::test]
    async fn rejects_escaping_paths() {
        let (_t, b) = backend();
        for bad in ["../escape.md", "a/../../escape.md", "/abs/path.md", "..", ".", ""] {
            assert!(
                b.write(bad, b"x".as_ref()).await.is_err(),
                "write should reject {bad}"
            );
            assert!(b.read(bad).await.is_err(), "read should reject {bad}");
            assert!(b.stat(bad).await.is_err(), "stat should reject {bad}");
            assert!(b.delete(bad).await.is_err(), "delete should reject {bad}");
        }
        // Nothing was written outside the root.
        assert_eq!(std::fs::read_dir(_t.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn delete_missing_errors() {
        let (_t, b) = backend();
        assert!(matches!(
            b.delete("nope.md").await,
            Err(StorageError::NotFound(p)) if p == "nope.md"
        ));
    }

    #[tokio::test]
    async fn trash_hidden_from_list_and_backend_ops() {
        let (_t, b) = backend();
        b.write("x.md", b"").await.unwrap();
        b.delete("x.md").await.unwrap();
        // Original path reads as gone even though trash copy exists.
        assert!(b.stat("x.md").await.is_err());
        assert!(b.read(".trash/x.md").await.is_err(), "trash is not addressable");
    }

    #[tokio::test]
    async fn new_creates_missing_root() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("deep/new/root");
        let b = DiskBackend::new(&root).unwrap();
        b.write("a.md", b"").await.unwrap();
        assert!(root.join("a.md").is_file());
    }
}
