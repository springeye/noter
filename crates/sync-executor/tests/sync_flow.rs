//! End-to-end `sync_once` rounds against wiremock servers and a
//! `MemoryBackend`. Every server response is hand-crafted to mirror what
//! `noter-server` would send for the scenario under test (the server diffs
//! with an empty base, so any hash mismatch between the client snapshot and
//! its store comes back as `conflicts` + the server copy in `to_pull`).

use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use noter_storage::{MemoryBackend, StorageBackend};
use noter_sync_client::SyncClient;
use noter_sync_executor::{SyncError, SyncExecutor, BASE_FILE};

fn hash(content: &str) -> String {
    noter_sync_engine::FileSnapshot::hash_content(content.as_bytes())
}

async fn client_for(server: &MockServer) -> SyncClient {
    let client = SyncClient::new(server.uri()).expect("client");
    Mock::given(method("POST"))
        .and(path("/api/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"token": "t"})))
        .mount(server)
        .await;
    client.login("u@v.w", "pw").await.expect("login");
    client
}

/// Stub pull returning the given JSON body.
async fn pull_body(server: &MockServer, body: serde_json::Value) {
    Mock::given(method("POST"))
        .and(path("/api/sync/pull"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .up_to_n_times(1)
        .mount(server)
        .await;
}

/// Stub push accepting everything and echoing one ok result per entry;
/// optionally verifies one expected entry shape.
async fn push_echo_ok(
    server: &MockServer,
    expected_entry: Option<serde_json::Value>,
    expect_calls: u64,
) {
    use wiremock::Request;
    let mut mock = Mock::given(method("POST")).and(path("/api/sync/push"));
    if let Some(entry) = expected_entry {
        mock = mock.and(body_partial_json(entry));
    }
    mock.respond_with(|req: &Request| {
        let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or(serde_json::json!([]));
        let results: Vec<serde_json::Value> = body
            .as_array()
            .map(|entries| {
                entries
                    .iter()
                    .map(|e| serde_json::json!({"path": e["path"], "ok": true}))
                    .collect()
            })
            .unwrap_or_default();
        ResponseTemplate::new(200).set_body_json(serde_json::Value::Array(results))
    })
    .up_to_n_times(1)
    .expect(expect_calls)
    .mount(server)
    .await;
}

fn to_pull_json(p: &str, content: &str) -> serde_json::Value {
    use base64::Engine as _;
    serde_json::json!({
        "path": p,
        "hash": hash(content),
        "size": content.len(),
        "content_base64": base64::engine::general_purpose::STANDARD.encode(content),
    })
}

async fn executor(
    server: &MockServer,
) -> (SyncExecutor<SharedStorage>, SharedStorage) {
    let storage = SharedStorage::new();
    let exec = SyncExecutor::attach(storage.clone(), client_for(server).await).await.expect("attach");
    (exec, storage)
}

/// `Arc` wrapper around `MemoryBackend` so tests can inspect the same tree the
/// executor uses (local type → orphan rule allows the trait impl).
#[derive(Clone)]
struct SharedStorage(std::sync::Arc<MemoryBackend>);

impl SharedStorage {
    fn new() -> Self {
        Self(std::sync::Arc::new(MemoryBackend::new()))
    }
    async fn write(&self, path: &str, content: &[u8]) {
        StorageBackend::write(&*self.0, path, content).await.expect("local write");
    }
    async fn read(&self, path: &str) -> Vec<u8> {
        StorageBackend::read(&*self.0, path).await.expect("local read")
    }
    async fn delete(&self, path: &str) {
        StorageBackend::delete(&*self.0, path).await.expect("local delete");
    }
    async fn list(&self) -> Vec<String> {
        StorageBackend::list(&*self.0).await.expect("list")
    }
}

#[async_trait::async_trait]
impl StorageBackend for SharedStorage {
    async fn list(&self) -> noter_storage::StorageResult<Vec<String>> {
        self.0.list().await
    }
    async fn read(&self, path: &str) -> noter_storage::StorageResult<Vec<u8>> {
        self.0.read(path).await
    }
    async fn write(&self, path: &str, content: &[u8]) -> noter_storage::StorageResult<()> {
        self.0.write(path, content).await
    }
    async fn delete(&self, path: &str) -> noter_storage::StorageResult<()> {
        self.0.delete(path).await
    }
    async fn stat(&self, path: &str) -> noter_storage::StorageResult<noter_storage::FileStat> {
        self.0.stat(path).await
    }
}

async fn write_local(storage: &SharedStorage, path: &str, content: &str) {
    storage.write(path, content.as_bytes()).await;
}

async fn read_local(storage: &SharedStorage, path: &str) -> String {
    String::from_utf8(storage.read(path).await).expect("utf8")
}

#[tokio::test]
async fn first_sync_pulls_remote_and_pushes_local() {
    let server = MockServer::start().await;
    // Server has r1.md; client sends only l1.md → server answers to_pull r1.
    pull_body(
        &server,
        serde_json::json!({
            "to_pull": [to_pull_json("r1.md", "remote one")],
            "to_delete": [],
            "conflicts": [],
        }),
    )
    .await;
    // l1.md is unmentioned by the server → local-only → pushed.
    push_echo_ok(
        &server,
        Some(serde_json::json!([{"path": "l1.md", "deleted": false}])),
        1,
    )
    .await;

    let (mut exec, storage) = executor(&server).await;
    write_local(&storage, "l1.md", "local one").await;

    let report = exec.sync_once().await.expect("sync");
    assert_eq!(report.pulled, 1);
    assert_eq!(report.pushed, 1);
    assert_eq!(report.conflicts, 0);

    assert_eq!(read_local(&storage, "r1.md").await, "remote one");
    // Base persisted with both files; base file excluded from snapshots.
    let base = storage.read(BASE_FILE).await;
    let text = String::from_utf8(base).unwrap();
    assert!(text.contains("r1.md") && text.contains("l1.md"));
    // Second sync is idempotent: nothing to do, no push issued.
    pull_body(&server, serde_json::json!({"to_pull": [], "to_delete": [], "conflicts": []})).await;
    push_echo_ok(&server, None, 0).await;
    let report = exec.sync_once().await.expect("sync 2");
    assert_eq!(report, Default::default());
}

#[tokio::test]
async fn local_modification_pushes_without_conflict_file() {
    let server = MockServer::start().await;
    let (mut exec, storage) = executor(&server).await;
    write_local(&storage, "f.md", "v1").await;
    // Round 1: both sides agree on v1 → nothing to do; establishes base.
    pull_body(&server, serde_json::json!({"to_pull": [], "to_delete": [], "conflicts": []})).await;
    push_echo_ok(&server, None, 1).await;
    exec.sync_once().await.expect("sync 1");

    // Local edit to v2; server still has v1, so it flags a "conflict" and
    // sends its copy — but diff vs base says only local changed → clean push,
    // no conflict file, server copy must NOT be materialized.
    pull_body(
        &server,
        serde_json::json!({
            "to_pull": [to_pull_json("f.md", "v1")],
            "to_delete": [],
            "conflicts": ["f.md"],
        }),
    )
    .await;
    push_echo_ok(&server, Some(serde_json::json!([{"path": "f.md", "deleted": false}])), 1).await;

    write_local(&storage, "f.md", "v2").await;
    let report = exec.sync_once().await.expect("sync 2");
    assert_eq!(report.pushed, 1);
    assert_eq!(report.conflicts, 0);
    assert_eq!(read_local(&storage, "f.md").await, "v2");
    let listing = storage.list().await;
    assert!(!listing.iter().any(|p| p.contains("conflict")), "no conflict file: {listing:?}");
}

#[tokio::test]
async fn remote_modification_downloaded() {
    let server = MockServer::start().await;
    let (mut exec, storage) = executor(&server).await;
    write_local(&storage, "f.md", "v1").await;
    pull_body(&server, serde_json::json!({"to_pull": [], "to_delete": [], "conflicts": []})).await;
    push_echo_ok(&server, None, 1).await;
    exec.sync_once().await.expect("sync 1");

    // Server advanced to v2, local untouched → PullNew, no push.
    pull_body(
        &server,
        serde_json::json!({
            "to_pull": [to_pull_json("f.md", "v2")],
            "to_delete": [],
            "conflicts": [],
        }),
    )
    .await;
    push_echo_ok(&server, None, 0).await;
    let report = exec.sync_once().await.expect("sync 2");
    assert_eq!(report.pulled, 1);
    assert_eq!(report.pushed, 0);
    assert_eq!(read_local(&storage, "f.md").await, "v2");
}

#[tokio::test]
async fn local_deletion_propagates_as_tombstone() {
    let server = MockServer::start().await;
    let (mut exec, storage) = executor(&server).await;
    write_local(&storage, "f.md", "v1").await;
    pull_body(&server, serde_json::json!({"to_pull": [], "to_delete": [], "conflicts": []})).await;
    push_echo_ok(&server, None, 1).await;
    exec.sync_once().await.expect("sync 1");

    // Local deletes; server still has v1 → server answers to_pull v1
    // (server-only from its view), but diff vs base says: propagate deletion.
    pull_body(
        &server,
        serde_json::json!({
            "to_pull": [to_pull_json("f.md", "v1")],
            "to_delete": [],
            "conflicts": [],
        }),
    )
    .await;
    push_echo_ok(&server, Some(serde_json::json!([{"path": "f.md", "deleted": true}])), 1).await;

    storage.delete("f.md").await;
    let report = exec.sync_once().await.expect("sync 2");
    assert_eq!(report.deleted_remote, 1);
    assert_eq!(report.pulled, 0);
    let listing = storage.list().await;
    assert!(!listing.contains(&"f.md".to_string()), "not resurrected: {listing:?}");
}

#[tokio::test]
async fn modify_vs_remote_delete_keeps_local_and_counts_conflict() {
    let server = MockServer::start().await;
    let (mut exec, storage) = executor(&server).await;
    write_local(&storage, "f.md", "v1").await;
    pull_body(&server, serde_json::json!({"to_pull": [], "to_delete": [], "conflicts": []})).await;
    push_echo_ok(&server, None, 1).await;
    exec.sync_once().await.expect("sync 1");

    // Local edits to v2 while the remote deleted f.md → server answers
    // to_delete. Local v2 survives untouched and is pushed; conflict counted.
    pull_body(&server, serde_json::json!({"to_pull": [], "to_delete": ["f.md"], "conflicts": []})).await;
    push_echo_ok(&server, Some(serde_json::json!([{"path": "f.md", "deleted": false}])), 1).await;

    write_local(&storage, "f.md", "v2").await;
    let report = exec.sync_once().await.expect("sync 2");
    assert_eq!(report.conflicts, 1);
    assert_eq!(report.pushed, 1);
    assert_eq!(read_local(&storage, "f.md").await, "v2");
    let listing = storage.list().await;
    assert_eq!(listing, vec![BASE_FILE.to_string(), "f.md".to_string()]);
}

#[tokio::test]
async fn delete_vs_remote_modify_restores_server_version() {
    let server = MockServer::start().await;
    let (mut exec, storage) = executor(&server).await;
    write_local(&storage, "f.md", "v1").await;
    pull_body(&server, serde_json::json!({"to_pull": [], "to_delete": [], "conflicts": []})).await;
    push_echo_ok(&server, None, 1).await;
    exec.sync_once().await.expect("sync 1");

    // Local deleted f.md while the remote edited it to v2 → server flags
    // conflict + serves its copy. The executor restores v2 at the original
    // path (local side was deleted; surviving content is preserved) and
    // pushes it back.
    pull_body(
        &server,
        serde_json::json!({
            "to_pull": [to_pull_json("f.md", "v2")],
            "to_delete": [],
            "conflicts": ["f.md"],
        }),
    )
    .await;
    // The restored copy equals what the server already has: no push needed.
    push_echo_ok(&server, None, 0).await;

    storage.delete("f.md").await;
    let report = exec.sync_once().await.expect("sync 2");
    assert_eq!(report.conflicts, 1);
    assert_eq!(report.pushed, 0);
    assert_eq!(read_local(&storage, "f.md").await, "v2", "server version restored");
}

#[tokio::test]
async fn both_modified_materializes_two_versions() {
    let server = MockServer::start().await;
    let (mut exec, storage) = executor(&server).await;
    write_local(&storage, "f.md", "local-version").await;
    pull_body(&server, serde_json::json!({"to_pull": [], "to_delete": [], "conflicts": []})).await;
    push_echo_ok(&server, None, 1).await;
    exec.sync_once().await.expect("sync 1");

    // Both sides edited f.md: server has "server-version", flags conflict and
    // rides its copy in to_pull. Expect: original keeps local content, server
    // copy materialized as f.conflict-1.md, both pushed.
    pull_body(
        &server,
        serde_json::json!({
            "to_pull": [to_pull_json("f.md", "server-version")],
            "to_delete": [],
            "conflicts": ["f.md"],
        }),
    )
    .await;
    push_echo_ok(&server, None, 1).await; // two entries; shape checked below

    write_local(&storage, "f.md", "local-edited").await;
    let report = exec.sync_once().await.expect("sync 2");
    assert_eq!(report.conflicts, 1);
    assert_eq!(report.pushed, 2, "original + conflict copy pushed");

    assert_eq!(read_local(&storage, "f.md").await, "local-edited", "original preserved");
    assert_eq!(read_local(&storage, "f.conflict-1.md").await, "server-version", "server copy materialized");
}

// --- Change cursor (incremental pull) -------------------------------------

/// The base file stores the cursor next to the base snapshot, and once a
/// cursor exists subsequent pulls carry `since_seq` and only the changed
/// paths cross the wire.
#[tokio::test]
async fn cursor_roundtrip_pulls_only_changes() {
    let server = MockServer::start().await;
    let (mut exec, storage) = executor(&server).await;
    write_local(&storage, "f.md", "v1").await;
    // Round 1 (snapshot mode): server advertises max_seq 100.
    pull_body(
        &server,
        serde_json::json!({"to_pull": [], "to_delete": [], "conflicts": [], "max_seq": 100}),
    )
    .await;
    push_echo_ok(&server, None, 1).await;
    exec.sync_once().await.expect("sync 1");
    assert_eq!(exec.cursor(), Some(100), "first snapshot sync establishes the cursor");

    // Cursor persisted with the base snapshot.
    let base_text = String::from_utf8(storage.read(BASE_FILE).await).unwrap();
    let base_json: serde_json::Value = serde_json::from_str(&base_text).unwrap();
    assert_eq!(base_json["cursor"], 100);
    assert!(base_json["base"].as_array().unwrap().iter().any(|e| e["path"] == "f.md"));

    // Round 2 (cursor mode): the request must carry since_seq=100, and the
    // server only answers with the changed file. Local f.md is untouched, so
    // diff-vs-base still makes this a clean pull (no conflict file).
    Mock::given(method("POST"))
        .and(path("/api/sync/pull"))
        .and(body_partial_json(serde_json::json!({"since_seq": 100})))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "to_pull": [to_pull_json("r2.md", "remote change")],
            "to_delete": [],
            "conflicts": [],
            "max_seq": 101,
        })))
        .expect(1)
        .mount(&server)
        .await;
    push_echo_ok(&server, None, 0).await;
    let report = exec.sync_once().await.expect("sync 2");
    assert_eq!(report.pulled, 1);
    assert_eq!(report.pushed, 0);
    assert_eq!(exec.cursor(), Some(101), "cursor advanced to max_seq");
    assert_eq!(read_local(&storage, "r2.md").await, "remote change");
}

/// A server response without `max_seq` (old server / cursor protocol
/// missing) permanently drops the cursor: the executor falls back to full
/// snapshot mode while still completing the round correctly.
#[tokio::test]
async fn cursor_falls_back_to_snapshot_mode_without_max_seq() {
    let server = MockServer::start().await;
    let (mut exec, storage) = executor(&server).await;
    write_local(&storage, "f.md", "v1").await;
    pull_body(
        &server,
        serde_json::json!({"to_pull": [], "to_delete": [], "conflicts": [], "max_seq": 7}),
    )
    .await;
    push_echo_ok(&server, None, 1).await;
    exec.sync_once().await.expect("sync 1");
    assert_eq!(exec.cursor(), Some(7));

    // Old-server answer: legacy shape, no max_seq field. The executor had
    // requested with since_seq, but a snapshot-diff answer is still a valid
    // (superset) response for the same diff logic.
    pull_body(
        &server,
        serde_json::json!({"to_pull": [to_pull_json("r1.md", "legacy")], "to_delete": [], "conflicts": []}),
    )
    .await;
    // r1.md arrives from the "snapshot" response; nothing to push (server
    // already has it per the response).
    push_echo_ok(&server, None, 0).await;
    let report = exec.sync_once().await.expect("sync 2");
    assert_eq!(report.pulled, 1);
    assert_eq!(exec.cursor(), None, "cursor dropped: server predates the protocol");

    // Persisted base file records the fallback too.
    let base_json: serde_json::Value =
        serde_json::from_slice(&storage.read(BASE_FILE).await).unwrap();
    assert!(base_json["cursor"].is_null());

    // Next round behaves like the legacy snapshot flow (no since_seq sent).
    pull_body(&server, serde_json::json!({"to_pull": [], "to_delete": [], "conflicts": []})).await;
    push_echo_ok(&server, None, 0).await;
    exec.sync_once().await.expect("sync 3");
    assert_eq!(exec.cursor(), None);
}

/// A failed round advances neither base nor cursor; the retry repeats the
/// incremental pull from the same seq.
#[tokio::test]
async fn failure_does_not_advance_cursor() {
    let server = MockServer::start().await;
    let (mut exec, storage) = executor(&server).await;
    write_local(&storage, "a.md", "alpha").await;
    pull_body(
        &server,
        serde_json::json!({"to_pull": [], "to_delete": [], "conflicts": [], "max_seq": 50}),
    )
    .await;
    push_echo_ok(&server, None, 1).await;
    exec.sync_once().await.expect("sync 1");
    let base_before = storage.read(BASE_FILE).await;

    // Server goes down (500) → sync fails, base file (incl. cursor) intact.
    Mock::given(method("POST"))
        .and(path("/api/sync/pull"))
        .respond_with(ResponseTemplate::new(500).set_body_json(serde_json::json!({"error": "boom"})))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    let err = exec.sync_once().await.expect_err("500");
    assert!(matches!(err, SyncError::Client(_)), "got {err:?}");
    assert_eq!(storage.read(BASE_FILE).await, base_before, "base and cursor untouched");
    assert_eq!(exec.cursor(), Some(50));

    // Recovery: the retry still pulls incrementally from the same seq.
    Mock::given(method("POST"))
        .and(path("/api/sync/pull"))
        .and(body_partial_json(serde_json::json!({"since_seq": 50})))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "to_pull": [to_pull_json("b.md", "beta-remote")],
            "to_delete": [],
            "conflicts": [],
            "max_seq": 51,
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    push_echo_ok(&server, None, 0).await;
    let report = exec.sync_once().await.expect("retry");
    assert_eq!(report.pulled, 1);
    assert_eq!(exec.cursor(), Some(51));
    assert_eq!(read_local(&storage, "b.md").await, "beta-remote");
}

#[tokio::test]
async fn network_failure_leaves_base_untouched() {
    let server = MockServer::start().await;
    let (mut exec, storage) = executor(&server).await;
    write_local(&storage, "a.md", "alpha").await;
    pull_body(&server, serde_json::json!({"to_pull": [], "to_delete": [], "conflicts": []})).await;
    push_echo_ok(&server, None, 1).await;
    exec.sync_once().await.expect("sync 1");
    let base_before = storage.read(BASE_FILE).await;

    // Server goes down (500) → sync must fail and keep the old base.
    Mock::given(method("POST"))
        .and(path("/api/sync/pull"))
        .respond_with(ResponseTemplate::new(500).set_body_json(serde_json::json!({"error": "boom"})))
        .mount(&server)
        .await;
    let err = exec.sync_once().await.expect_err("500");
    assert!(matches!(err, SyncError::Client(_)), "got {err:?}");
    assert_eq!(storage.read(BASE_FILE).await, base_before, "base untouched");
    // Same base snapshot in memory, so a retry still sees a.md as synced.
    assert_eq!(exec.base().len(), 1);
}
