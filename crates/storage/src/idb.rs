//! IndexedDB backend for the web target (`wasm32-unknown-unknown`).
//!
//! Object stores in the opened database (created on open, version 1):
//! - `files`: live files. Key = normalized relative path; value =
//!   `{ content: Uint8Array, size: number, mtime: number }`.
//! - `trash`: soft-deleted files, same key/value shape.
//!
//! Soft-delete semantics: [`StorageBackend::delete`] moves the record from
//! `files` into the **separate `trash` store** (this store-based layout was
//! chosen over a `.trash` key prefix so live and deleted records can never
//! collide, `list` never needs trash filtering, and key shape stays a plain
//! path). Unlike [`DiskBackend`]'s `.N`-suffixed copies, only the latest
//! deleted version of a path is kept; restore overwrites any live file at the
//! same path. Trash is only reachable through [`IndexedDbBackend::list_trash`],
//! [`IndexedDbBackend::restore`], [`IndexedDbBackend::purge`] and
//! [`IndexedDbBackend::purge_path`].
//!
//! Path validation is shared with the desktop backends ([`crate::path`]):
//! absolute paths, `..` escapes and empty paths are rejected with
//! [`StorageError::NotFound`] before any I/O.

use async_trait::async_trait;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::IdbTransactionMode;
use web_sys::{IdbCursorWithValue, IdbDatabase, IdbRequest, IdbTransaction};

use crate::path;
use crate::{FileStat, StorageBackend, StorageError, StorageResult};

const DB_VERSION: u32 = 1;
const FILES_STORE: &str = "files";
const TRASH_STORE: &str = "trash";

fn js_err(e: JsValue) -> StorageError {
    StorageError::Io(format!("{e:?}"))
}

/// A `JsFuture` wrapped as `Send` so it can satisfy the `Send` bound that
/// [`StorageBackend`] (written for the desktop backends) puts on its futures.
///
/// SAFETY: `wasm32-unknown-unknown` has no threads (no `std::thread` spawn,
/// `web-sys` workers are not reachable from here), so JS handles can never
/// actually be observed from a second thread — the `Send` bound is vacuous
/// on this target.
struct SendJsFuture(JsFuture);

unsafe impl Send for SendJsFuture {}

impl Future for SendJsFuture {
    type Output = Result<JsValue, JsValue>;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.0).poll(cx)
    }
}

/// Resolve an [`IdbRequest`] to a real [`js_sys::Promise`] — an `IdbRequest`
/// is not a promise, so it must be wrapped before [`JsFuture`] can await it.
fn request_promise(req: &IdbRequest) -> js_sys::Promise {
    let req = req.clone();
    js_sys::Promise::new(&mut |resolve, reject| {
        let on_success = Closure::once_into_js(move |ev: web_sys::Event| {
            if let Some(target) = ev.target() {
                let req: &IdbRequest = target.unchecked_ref();
                if let Ok(result) = req.result() {
                    let _ = resolve.call1(&JsValue::NULL, &result);
                }
            }
        });
        let on_error = Closure::once_into_js(move |ev: web_sys::Event| {
            let _ = reject.call1(&JsValue::NULL, &ev);
        });
        req.set_onsuccess(Some(on_success.as_ref().unchecked_ref()));
        req.set_onerror(Some(on_error.as_ref().unchecked_ref()));
    })
}

/// Resolve once the transaction has committed; reject on error or abort.
async fn wait_tx(tx: &IdbTransaction) -> StorageResult<()> {
    let tx = tx.clone();
    let promise = js_sys::Promise::new(&mut |resolve, reject| {
        let on_complete = Closure::once_into_js(move |_ev: web_sys::Event| {
            let _ = resolve.call0(&JsValue::NULL);
        });
        let fail = reject.clone();
        let on_fail = Closure::once_into_js(move |ev: web_sys::Event| {
            let _ = fail.call1(&JsValue::NULL, &ev);
        });
        let on_abort = Closure::once_into_js(move |ev: web_sys::Event| {
            let _ = reject.call1(&JsValue::NULL, &ev);
        });
        tx.set_oncomplete(Some(on_complete.as_ref().unchecked_ref()));
        tx.set_onerror(Some(on_fail.as_ref().unchecked_ref()));
        tx.set_onabort(Some(on_abort.as_ref().unchecked_ref()));
    });
    await_js(promise).await.map(|_| ()).map_err(js_err)
}

/// Wrap a promise into a [`Send`] future resolving to the promise's result.
fn await_js(promise: js_sys::Promise) -> SendJsFuture {
    SendJsFuture(JsFuture::from(promise))
}

/// Encode a record: `{ content: Uint8Array, size, mtime }`.
fn record_value(content: &[u8], mtime: u64) -> JsValue {
    let arr = js_sys::Uint8Array::new_with_length(content.len() as u32);
    arr.copy_from(content);
    let obj = js_sys::Object::new();
    js_sys::Reflect::set(&obj, &JsValue::from_str("content"), &arr.into())
        .expect("set content");
    js_sys::Reflect::set(&obj, &JsValue::from_str("size"), &JsValue::from(content.len() as f64))
        .expect("set size");
    js_sys::Reflect::set(&obj, &JsValue::from_str("mtime"), &JsValue::from(mtime as f64))
        .expect("set mtime");
    obj.into()
}

fn record_content(v: &JsValue) -> Vec<u8> {
    js_sys::Reflect::get(v, &JsValue::from_str("content"))
        .ok()
        .map(|c| js_sys::Uint8Array::new(&c).to_vec())
        .unwrap_or_default()
}

fn record_mtime(v: &JsValue) -> u64 {
    js_sys::Reflect::get(v, &JsValue::from_str("mtime"))
        .ok()
        .and_then(|m| m.as_f64())
        .unwrap_or(0.0) as u64
}

/// A storage backend backed by a browser IndexedDB database.
pub struct IndexedDbBackend {
    db: IdbDatabase,
}

// SAFETY: `wasm32-unknown-unknown` is single-threaded (see `SendJsFuture`);
// the JS database handle can never actually be shared across threads.
unsafe impl Send for IndexedDbBackend {}
unsafe impl Sync for IndexedDbBackend {}

impl IndexedDbBackend {
    /// Open (creating if needed) the named database with the `files` and
    /// `trash` object stores.
    pub async fn open(name: &str) -> StorageResult<Self> {
        let window = web_sys::window()
            .ok_or_else(|| StorageError::Io("no global window".into()))?;
        let factory = window
            .indexed_db()
            .map_err(js_err)?
            .ok_or_else(|| StorageError::Io("indexedDB unavailable".into()))?;
        let req: web_sys::IdbOpenDbRequest =
            factory.open_with_u32(name, DB_VERSION).map_err(js_err)?;
        {
            let on_upgrade = Closure::once_into_js(|ev: web_sys::Event| {
                if let Some(target) = ev.target() {
                    let req: &web_sys::IdbOpenDbRequest = target.unchecked_ref();
                    if let Ok(result) = req.result() {
                        let db: IdbDatabase = result.into();
                        let _ = db.create_object_store(FILES_STORE);
                        let _ = db.create_object_store(TRASH_STORE);
                    }
                }
            });
            req.set_onupgradeneeded(Some(on_upgrade.as_ref().unchecked_ref()));
        }
        let result = await_js(request_promise(&req)).await.map_err(js_err)?;
        Ok(Self { db: result.into() })
    }

    fn tx(
        &self,
        stores: &[&str],
        mode: IdbTransactionMode,
    ) -> StorageResult<IdbTransaction> {
        let names = js_sys::Array::new();
        for s in stores {
            names.push(&JsValue::from_str(s));
        }
        self.db
            .transaction_with_str_sequence_and_mode(&names, mode)
            .map_err(js_err)
    }

    async fn get_record(&self, store: &str, key: &str) -> StorageResult<Option<JsValue>> {
        let tx = self.tx(&[store], IdbTransactionMode::Readonly)?;
        let os = tx.object_store(store).map_err(js_err)?;
        let req = os.get(&JsValue::from_str(key)).map_err(js_err)?;
        let v = await_js(request_promise(&req)).await.map_err(js_err)?;
        if v.is_null() || v.is_undefined() {
            Ok(None)
        } else {
            Ok(Some(v))
        }
    }

    /// Normalize a path and refuse access to the (store-separated) trash area,
    /// mirroring the disk backend's behavior for regular operations.
    fn live_key(path_str: &str) -> StorageResult<String> {
        let clean = path::normalize(path_str)?;
        if path::is_trash(&clean) {
            return Err(StorageError::NotFound(path_str.to_string()));
        }
        Ok(clean)
    }

    async fn put_record(&self, store: &str, key: &str, content: &[u8]) -> StorageResult<()> {
        let mtime = (js_sys::Date::now() / 1000.0) as u64;
        let tx = self.tx(&[store], IdbTransactionMode::Readwrite)?;
        let os = tx.object_store(store).map_err(js_err)?;
        let req = os
            .put_with_key(&record_value(content, mtime), &JsValue::from_str(key))
            .map_err(js_err)?;
        await_js(request_promise(&req)).await.map_err(js_err)?;
        wait_tx(&tx).await
    }

    /// Collect all keys of a store via a cursor, sorted.
    async fn collect_keys(&self, store: &str) -> StorageResult<Vec<String>> {
        let tx = self.tx(&[store], IdbTransactionMode::Readonly)?;
        let os = tx.object_store(store).map_err(js_err)?;
        let req = os.open_cursor().map_err(js_err)?;
        let mut out = Vec::new();
        loop {
            let v = await_js(request_promise(&req)).await.map_err(js_err)?;
            if v.is_null() || v.is_undefined() {
                break;
            }
            let cursor: IdbCursorWithValue = v.unchecked_into();
            let key = cursor.key().map_err(js_err)?;
            match key.as_string() {
                Some(k) => out.push(k),
                None => out.push(format!("{key:?}")),
            }
            cursor.continue_().map_err(js_err)?;
        }
        out.sort();
        Ok(out)
    }

    /// List soft-deleted paths (original relative paths, sorted).
    pub async fn list_trash(&self) -> StorageResult<Vec<String>> {
        self.collect_keys(TRASH_STORE).await
    }

    /// Restore a soft-deleted file to its original path (overwriting any live
    /// file there). Fails with `NotFound` if nothing soft-deleted matches.
    pub async fn restore(&self, path_str: &str) -> StorageResult<()> {
        let key = path::normalize(path_str)?;
        let record = self
            .get_record(TRASH_STORE, &key)
            .await?
            .ok_or_else(|| StorageError::NotFound(key.clone()))?;
        let tx = self.tx(&[FILES_STORE, TRASH_STORE], IdbTransactionMode::Readwrite)?;
        let files = tx.object_store(FILES_STORE).map_err(js_err)?;
        let trash = tx.object_store(TRASH_STORE).map_err(js_err)?;
        trash.delete(&JsValue::from_str(&key)).map_err(js_err)?;
        files
            .put_with_key(&record, &JsValue::from_str(&key))
            .map_err(js_err)?;
        wait_tx(&tx).await
    }

    /// Permanently delete everything in the trash store. Returns the number
    /// of entries removed.
    pub async fn purge(&self) -> StorageResult<usize> {
        let keys = self.collect_keys(TRASH_STORE).await?;
        let tx = self.tx(&[TRASH_STORE], IdbTransactionMode::Readwrite)?;
        let trash = tx.object_store(TRASH_STORE).map_err(js_err)?;
        trash.clear().map_err(js_err)?;
        wait_tx(&tx).await?;
        Ok(keys.len())
    }

    /// Permanently delete one soft-deleted path. The trash store keeps only
    /// the newest deleted version per path, so this is a single record
    /// delete. Fails with `NotFound` if nothing soft-deleted matches.
    pub async fn purge_path(&self, path_str: &str) -> StorageResult<()> {
        let key = path::normalize(path_str)?;
        self.get_record(TRASH_STORE, &key)
            .await?
            .ok_or_else(|| StorageError::NotFound(key.clone()))?;
        let tx = self.tx(&[TRASH_STORE], IdbTransactionMode::Readwrite)?;
        let trash = tx.object_store(TRASH_STORE).map_err(js_err)?;
        trash.delete(&JsValue::from_str(&key)).map_err(js_err)?;
        wait_tx(&tx).await
    }
}

#[async_trait]
impl StorageBackend for IndexedDbBackend {
    async fn list(&self) -> StorageResult<Vec<String>> {
        self.collect_keys(FILES_STORE).await
    }

    async fn read(&self, path: &str) -> StorageResult<Vec<u8>> {
        let key = Self::live_key(path)?;
        self.get_record(FILES_STORE, &key)
            .await?
            .map(|v| record_content(&v))
            .ok_or_else(|| StorageError::NotFound(key))
    }

    async fn write(&self, path: &str, content: &[u8]) -> StorageResult<()> {
        let key = Self::live_key(path)?;
        self.put_record(FILES_STORE, &key, content).await
    }

    async fn delete(&self, path: &str) -> StorageResult<()> {
        let key = Self::live_key(path)?;
        let record = self
            .get_record(FILES_STORE, &key)
            .await?
            .ok_or_else(|| StorageError::NotFound(key.clone()))?;
        let tx = self.tx(&[FILES_STORE, TRASH_STORE], IdbTransactionMode::Readwrite)?;
        let files = tx.object_store(FILES_STORE).map_err(js_err)?;
        let trash = tx.object_store(TRASH_STORE).map_err(js_err)?;
        files.delete(&JsValue::from_str(&key)).map_err(js_err)?;
        trash
            .put_with_key(&record, &JsValue::from_str(&key))
            .map_err(js_err)?;
        wait_tx(&tx).await
    }

    async fn stat(&self, path: &str) -> StorageResult<FileStat> {
        let key = Self::live_key(path)?;
        let v = self
            .get_record(FILES_STORE, &key)
            .await?
            .ok_or_else(|| StorageError::NotFound(key.clone()))?;
        Ok(FileStat {
            path: key,
            size: record_content(&v).len() as u64,
            mtime: record_mtime(&v),
        })
    }
}
