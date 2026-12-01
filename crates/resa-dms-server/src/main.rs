//! RESA_DMS core API server.
//!
//! Owns the storage abstraction and the system-of-record concerns:
//! documents, metadata, versioning, permissions, audit log, retention,
//! and search indexing. The workflow engine and the frontend talk to
//! this service over its HTTP API — nothing else touches storage.
//!
//! All routes and behavior live in the library (`lib.rs`); this binary
//! only binds the listener.

use resa_dms_server::{serve, spawn_daily_backup, spawn_startup_scan, state_from_env};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let state = state_from_env().await?;
    spawn_startup_scan(&state).await;
    spawn_daily_backup(&state).await;
    let addr = std::env::var("RESA_DMS_SERVER_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into());
    serve(&addr, state).await
}
