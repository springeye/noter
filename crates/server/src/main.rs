//! Thin binary entry point; all logic lives in the library so integration
//! tests can drive the same router against a real PostgreSQL database.

#[tokio::main]
async fn main() {
    noter_server::run().await;
}
