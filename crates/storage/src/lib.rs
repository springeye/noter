//! Storage backend abstraction for noter.
//!
//! The sync engine and the app talk to a [`StorageBackend`] instead of touching
//! the filesystem directly, so the same code runs on desktop (local disk),
//! in tests (memory) and on the web (IndexedDB, future).

// The web backend needs `unsafe impl Send/Sync` (sound on the
// single-threaded wasm target), so forbid only applies to desktop targets.
#![cfg_attr(not(target_arch = "wasm32"), forbid(unsafe_code))]

use async_trait::async_trait;

pub mod disk;
pub mod memory;
pub mod path;

pub use disk::DiskBackend;
pub use memory::MemoryBackend;

/// IndexedDB backend, available on the web target only.
#[cfg(target_arch = "wasm32")]
pub mod idb;
#[cfg(target_arch = "wasm32")]
pub use idb::IndexedDbBackend;

/// Metadata for a single file entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStat {
    /// Path relative to the store root, `/`-separated.
    pub path: String,
    /// Size in bytes.
    pub size: u64,
    /// Last modification time (seconds since UNIX epoch; 0 on backends that
    /// cannot know, e.g. web).
    pub mtime: u64,
}

/// Errors a storage backend can produce.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("io error: {0}")]
    Io(String),
}

pub type StorageResult<T> = Result<T, StorageError>;

/// A virtual file tree. All paths are relative, `/`-separated, without a
/// leading slash, so every backend (disk, memory, IndexedDB) can implement it.
#[async_trait]
pub trait StorageBackend: Send + Sync {
    /// List all file paths in the store, recursively, sorted.
    async fn list(&self) -> StorageResult<Vec<String>>;

    /// Read one file's bytes.
    async fn read(&self, path: &str) -> StorageResult<Vec<u8>>;

    /// Write (create or replace) one file.
    async fn write(&self, path: &str, content: &[u8]) -> StorageResult<()>;

    /// Delete one file.
    async fn delete(&self, path: &str) -> StorageResult<()>;

    /// Stat one file.
    async fn stat(&self, path: &str) -> StorageResult<FileStat>;
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

/// IndexedDB integration tests — require a browser via wasm-bindgen-test;
/// never run in the desktop test round.
#[cfg(all(test, target_arch = "wasm32"))]
mod idb_tests;
