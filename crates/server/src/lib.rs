//! Sync server.
//!
//! Two jobs: order events into a single global log, and re-check every event
//! a device sends against server state before accepting it. The second is
//! what makes an offline-capable client safe. A till that has been off the
//! network for a day can produce a spend that was legal against its own view
//! and is not legal against everyone else, and the server has to be the one
//! that notices.

pub mod config;
pub mod error;
pub mod msgpack;
pub mod repo;
pub mod routes;

pub use config::Config;
pub use error::{ApiError, ApiResult};

use axum::Router;
use sqlx::PgPool;

/// Shared handler state.
#[derive(Clone, Debug)]
pub struct AppState {
    pub db: PgPool,
}

/// Build the router. Split out from `main` so tests can drive it without
/// binding a port.
pub fn app(state: AppState) -> Router {
    routes::router().with_state(state)
}
