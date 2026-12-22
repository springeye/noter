//! M1 end-to-end sync smoke test against a *real* running noter-server.
//!
//! Exercises the full sync chain through the public API surface:
//! register/login -> push -> pull -> one-sided edits -> remote-delete
//! propagation (soft-deleted into `.trash`) -> both-modified conflict
//! materialization (`<stem>.conflict-N.md`, original name preserved).
//!
//! Usage:
//! 1. Start PostgreSQL (noter-pg container) and `cargo run -p noter-server`.
//! 2. `cargo run -p noter-sync-executor --example smoke -- --ignored` — or,
//!    from the crate dir: `cargo test --example smoke -- --ignored`.
//!
//! Configuration (environment variables):
//! - `NOTER_SMOKE_URL`  server base URL (default `http://127.0.0.1:18080`)
//! - `NOTER_SMOKE_DIR`  parent directory for the two device stores
//!                      (default: `<temp>/noter-smoke-<timestamp>`)
//!
//! Marked `#[ignore]` because it needs a live server + database; CI runs the
//! wiremock-based integration tests instead.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use noter_storage::{DiskBackend, StorageBackend};
use noter_sync_client::SyncClient;
use noter_sync_executor::SyncExecutor;

fn env_or(name: &str, default: String) -> String {
    std::env::var(name).unwrap_or(default)
}

/// One "device": a disk store plus a sync executor bound to a fresh client.
/// `A` and `B` share the same account (same user on the server), like two
/// installs of the app logged into one account.
async fn device(
    dir: PathBuf,
    url: &str,
    email: &str,
    password: &str,
) -> (DiskBackend, SyncExecutor<DiskBackend>) {
    let client = SyncClient::new(url).expect("client builds");
    client.login(email, password).await.expect("login ok");
    // Two handles onto the same store root: one for the executor, one for
    // direct file manipulation by the test (DiskBackend is not `Clone`).
    let storage = DiskBackend::new(&dir).expect("store dir created");
    let files = DiskBackend::new(&dir).expect("store dir exists");
    let exec = SyncExecutor::attach(storage, client).await.expect("attach ok");
    (files, exec)
}

#[tokio::main]
async fn main() {
    run().await.expect("smoke failed");
}

pub async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let url = env_or("NOTER_SMOKE_URL", "http://127.0.0.1:18080".into());
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let parent = PathBuf::from(env_or(
        "NOTER_SMOKE_DIR",
        std::env::temp_dir().join(format!("noter-smoke-{ts}")).display().to_string(),
    ));
    let dir_a = parent.join("device-a");
    let dir_b = parent.join("device-b");

    // Fresh account per run so leftovers on the server never interfere.
    let email = format!("smoke-{ts}@noter.test");
    let password = "smoke-password-1";
    let boot = SyncClient::new(&url)?;
    boot.register(&email, password).await?;
    println!("registered {email}");

    // ---- Phase 1: A pushes two notes ----
    let (files_a, mut exec_a) = device(dir_a.clone(), &url, &email, password).await;
    files_a.write("notes/a.md", b"# alpha\nfrom device A\n").await?;
    files_a.write("notes/b.md", b"# beta\nfrom device A\n").await?;
    let r = exec_a.sync_once().await?;
    println!("A sync 1: {r:?}");
    assert_eq!(r.pushed, 2, "A must push both notes");

    // ---- Phase 2: B pulls the two notes ----
    let (files_b, mut exec_b) = device(dir_b.clone(), &url, &email, password).await;
    let r = exec_b.sync_once().await?;
    println!("B sync 1: {r:?}");
    assert_eq!(r.pulled, 2, "B must pull both notes");
    assert_eq!(
        files_b.read("notes/a.md").await?,
        b"# alpha\nfrom device A\n".to_vec()
    );

    // ---- Phase 3: B edits a note, A pulls the edit ----
    files_b.write("notes/b.md", b"# beta\nedited on B\n").await?;
    let r = exec_b.sync_once().await?;
    println!("B sync 2: {r:?}");
    assert_eq!(r.pushed, 1, "B must push the edit");
    let r = exec_a.sync_once().await?;
    println!("A sync 2: {r:?}");
    assert_eq!(r.pulled, 1, "A must pull B's edit");
    assert_eq!(
        files_a.read("notes/b.md").await?,
        b"# beta\nedited on B\n".to_vec(),
        "A sees B's edit"
    );

    // ---- Phase 4: B deletes a note; A's copy lands in the trash ----
    files_b.delete("notes/a.md").await?;
    let r = exec_b.sync_once().await?;
    println!("B sync 3: {r:?}");
    assert_eq!(r.deleted_remote, 1, "B propagates the tombstone");
    let r = exec_a.sync_once().await?;
    println!("A sync 3: {r:?}");
    assert_eq!(r.deleted_local, 1, "A soft-deletes the remotely-removed note");
    assert!(
        files_a.read("notes/a.md").await.is_err(),
        "a.md no longer live on A"
    );
    let trash = files_a.list_trash().await?;
    assert!(
        trash.iter().any(|p| p.contains("notes/a.md")),
        "a.md must be recoverable from A's trash, got {trash:?}"
    );

    // ---- Phase 5: both edit the same file -> conflict materialization ----
    files_a.write("notes/b.md", b"# beta\nedited on A again\n").await?;
    files_b.write("notes/b.md", b"# beta\nedited on B again\n").await?;
    let r = exec_a.sync_once().await?;
    println!("A sync 4: {r:?}");
    assert_eq!(r.pushed, 1, "A uploads its edit first");
    let r = exec_b.sync_once().await?;
    println!("B sync 4: {r:?}");
    assert_eq!(r.conflicts, 1, "B must detect the both-modified conflict");
    assert_eq!(
        files_b.read("notes/b.md").await?,
        b"# beta\nedited on B again\n".to_vec(),
        "B keeps its local version under the original name"
    );
    assert_eq!(
        files_b.read("notes/b.conflict-1.md").await?,
        b"# beta\nedited on A again\n".to_vec(),
        "A's version materialized as conflict-1 on B"
    );

    // ---- Phase 6: converge — A pulls the conflict state cleanly ----
    let r = exec_b.sync_once().await?;
    println!("B sync 5: {r:?}");
    assert_eq!(r, noter_sync_executor::SyncReport::default(), "B converged after pushing both versions");
    let r = exec_a.sync_once().await?;
    println!("A sync 6: {r:?}");
    assert_eq!(r.pulled, 2, "A pulls B's version and the conflict copy");
    assert_eq!(
        files_a.read("notes/b.md").await?,
        b"# beta\nedited on B again\n".to_vec()
    );
    assert_eq!(
        files_a.read("notes/b.conflict-1.md").await?,
        b"# beta\nedited on A again\n".to_vec()
    );
    // Final convergence check: another round on both sides must be a no-op.
    let r = exec_a.sync_once().await?;
    assert_eq!(r, noter_sync_executor::SyncReport::default(), "A converged");
    let r = exec_b.sync_once().await?;
    assert_eq!(r, noter_sync_executor::SyncReport::default(), "B converged");

    println!("SMOKE OK");
    Ok(())
}

/// Test harness alias so `cargo test -- --ignored` runs the same scenario.
#[tokio::test]
#[ignore = "requires a live noter-server + PostgreSQL (noter-pg)"]
async fn smoke_e2e_against_live_server() {
    run().await.expect("smoke failed");
}
