//! API server for the event points system.
//!
//! The server decides every point. The rules themselves live in PL/pgSQL in
//! `migrations/0001_schema.sql`, where each award runs in one transaction
//! under the right locks (ADR 0005). This crate authenticates the caller,
//! checks permissions, decodes compact MessagePack, calls those functions,
//! and encodes the answer.

pub mod auth;
pub mod config;
pub mod error;
pub mod events;
pub mod middleware;
pub mod msgpack;
pub mod routes;

pub use config::Config;
pub use error::{ApiError, ApiResult};

use axum::Router;
use pm_core::chip::Keyring;
use sqlx::PgPool;

/// Shared handler state.
#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub chip_keys: Keyring,
    pub session_days: i32,
    /// Change notices for the clients' live streams.
    pub events: events::Hub,
}

impl std::fmt::Debug for AppState {
    /// Prints state safely.
    /// AppState -> "AppState { .. }"
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppState")
            .field("session_days", &self.session_days)
            .finish_non_exhaustive()
    }
}

/// Builds HTTP router.
/// AppState -> Router with /v1/... routes
pub fn app(state: AppState) -> Router {
    routes::router()
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            events::publish_changes,
        ))
        .layer(axum::middleware::from_fn(middleware::server_time))
        .with_state(state)
}
