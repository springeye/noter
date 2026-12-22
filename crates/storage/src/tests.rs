use super::*;

fn backend() -> MemoryBackend {
    MemoryBackend::new()
}

#[tokio::test]
async fn write_read_roundtrip() {
    let b = backend();
    b.write("notes/hello.md", b"# hi".as_ref()).await.unwrap();
    assert_eq!(b.read("notes/hello.md").await.unwrap(), b"# hi");
}

#[tokio::test]
async fn list_is_sorted_and_recursive() {
    let b = backend();
    b.write("b.md", b"").await.unwrap();
    b.write("a/nested.md", b"").await.unwrap();
    b.write("a.md", b"").await.unwrap();
    assert_eq!(
        b.list().await.unwrap(),
        vec!["a.md", "a/nested.md", "b.md"]
    );
}

#[tokio::test]
async fn write_replaces_and_stat_tracks_size() {
    let b = backend();
    b.write("x.md", b"12345").await.unwrap();
    assert_eq!(b.stat("x.md").await.unwrap().size, 5);
    b.write("x.md", b"1").await.unwrap();
    assert_eq!(b.read("x.md").await.unwrap(), b"1");
    assert_eq!(b.stat("x.md").await.unwrap().size, 1);
}

#[tokio::test]
async fn delete_then_read_is_not_found() {
    let b = backend();
    b.write("x.md", b"").await.unwrap();
    b.delete("x.md").await.unwrap();
    assert!(matches!(
        b.read("x.md").await,
        Err(StorageError::NotFound(p)) if p == "x.md"
    ));
    assert!(b.delete("x.md").await.is_err());
}

#[tokio::test]
async fn missing_paths_error() {
    let b = backend();
    assert!(b.read("nope.md").await.is_err());
    assert!(b.stat("nope.md").await.is_err());
}
