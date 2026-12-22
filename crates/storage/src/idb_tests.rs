//! IndexedDB backend integration tests.
//!
//! These REQUIRE a real browser (run with `wasm-bindgen-test-runner`, e.g.
//! against Chrome/Gecko); they are NOT executed in the desktop test round.
//! The shared path logic is covered by desktop tests in `path.rs` / `disk.rs`.

#![cfg(all(test, target_arch = "wasm32"))]

use wasm_bindgen_test::*;

use crate::idb::IndexedDbBackend;
use crate::{StorageBackend, StorageError};

wasm_bindgen_test_configure!(run_in_browser);

async fn backend() -> IndexedDbBackend {
    // wasm-bindgen-test runs tests sequentially, so a shared per-test database
    // is safe; each test cleans up after itself.
    IndexedDbBackend::open("noter-test").await.unwrap()
}

#[wasm_bindgen_test]
async fn write_read_roundtrip() {
    let b = backend().await;
    b.write("notes/hello.md", b"# hi").await.unwrap();
    assert_eq!(b.read("notes/hello.md").await.unwrap(), b"# hi");
    b.delete("notes/hello.md").await.unwrap();
    b.purge().await.unwrap();
}

#[wasm_bindgen_test]
async fn write_creates_and_lists_sorted() {
    let b = backend().await;
    b.write("b.md", b"").await.unwrap();
    b.write("a/nested.md", b"").await.unwrap();
    b.write("a.md", b"").await.unwrap();
    assert_eq!(b.list().await.unwrap(), vec!["a.md", "a/nested.md", "b.md"]);
    for p in ["a.md", "a/nested.md", "b.md"] {
        b.delete(p).await.unwrap();
    }
    b.purge().await.unwrap();
}

#[wasm_bindgen_test]
async fn stat_tracks_size_and_mtime() {
    let b = backend().await;
    b.write("x.md", b"12345").await.unwrap();
    let st = b.stat("x.md").await.unwrap();
    assert_eq!(st.size, 5);
    assert_eq!(st.path, "x.md");
    assert!(st.mtime > 0, "mtime should come from Date.now()");
    b.delete("x.md").await.unwrap();
    b.purge().await.unwrap();
}

#[wasm_bindgen_test]
async fn delete_soft_deletes_and_hides_from_list() {
    let b = backend().await;
    b.write("notes/x.md", b"payload").await.unwrap();
    b.delete("notes/x.md").await.unwrap();
    assert!(matches!(
        b.read("notes/x.md").await,
        Err(StorageError::NotFound(_))
    ));
    assert!(b.list().await.unwrap().is_empty());
    assert_eq!(b.list_trash().await.unwrap(), vec!["notes/x.md"]);
    b.restore("notes/x.md").await.unwrap();
    assert_eq!(b.read("notes/x.md").await.unwrap(), b"payload");
    assert!(b.list_trash().await.unwrap().is_empty());
    b.delete("notes/x.md").await.unwrap();
    b.purge().await.unwrap();
}

#[wasm_bindgen_test]
async fn restore_missing_errors() {
    let b = backend().await;
    assert!(matches!(
        b.restore("nope.md").await,
        Err(StorageError::NotFound(p)) if p == "nope.md"
    ));
}

#[wasm_bindgen_test]
async fn rejects_escaping_paths() {
    let b = backend().await;
    for bad in ["../escape.md", "a/../../escape.md", "/abs/path.md", "..", ".", ""] {
        assert!(
            b.write(bad, b"x").await.is_err(),
            "write should reject {bad}"
        );
        assert!(b.read(bad).await.is_err(), "read should reject {bad}");
        assert!(b.stat(bad).await.is_err(), "stat should reject {bad}");
        assert!(b.delete(bad).await.is_err(), "delete should reject {bad}");
    }
}
