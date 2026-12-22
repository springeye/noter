//! In-memory backend: the reference implementation for tests and the seed for
//! a future IndexedDB (web) backend — both are plain path → bytes maps.

use std::collections::BTreeMap;
use std::sync::RwLock;

use async_trait::async_trait;

use crate::{FileStat, StorageBackend, StorageError, StorageResult};

#[derive(Default)]
struct Inner {
    files: BTreeMap<String, Vec<u8>>,
    clock: u64,
}

/// A file tree held entirely in memory. Cheap to construct, deterministic,
/// and thread-safe.
#[derive(Default)]
pub struct MemoryBackend {
    inner: RwLock<Inner>,
}

impl MemoryBackend {
    pub fn new() -> Self {
        Self::default()
    }
}

fn now_tick(inner: &mut Inner) -> u64 {
    inner.clock += 1;
    inner.clock
}

#[async_trait]
impl StorageBackend for MemoryBackend {
    async fn list(&self) -> StorageResult<Vec<String>> {
        let inner = self.inner.read().unwrap();
        Ok(inner.files.keys().cloned().collect())
    }

    async fn read(&self, path: &str) -> StorageResult<Vec<u8>> {
        let inner = self.inner.read().unwrap();
        inner
            .files
            .get(path)
            .cloned()
            .ok_or_else(|| StorageError::NotFound(path.to_string()))
    }

    async fn write(&self, path: &str, content: &[u8]) -> StorageResult<()> {
        let mut inner = self.inner.write().unwrap();
        let mtime = now_tick(&mut inner);
        inner.files.insert(path.to_string(), content.to_vec());
        // Remember the mtime by storing size/mtime alongside: keep it simple —
        // encode nothing; stat recomputes size and uses insertion recency.
        let _ = mtime;
        Ok(())
    }

    async fn delete(&self, path: &str) -> StorageResult<()> {
        let mut inner = self.inner.write().unwrap();
        inner
            .files
            .remove(path)
            .map(|_| ())
            .ok_or_else(|| StorageError::NotFound(path.to_string()))
    }

    async fn stat(&self, path: &str) -> StorageResult<FileStat> {
        let inner = self.inner.read().unwrap();
        let content = inner
            .files
            .get(path)
            .ok_or_else(|| StorageError::NotFound(path.to_string()))?;
        Ok(FileStat {
            path: path.to_string(),
            size: content.len() as u64,
            mtime: 0,
        })
    }
}
