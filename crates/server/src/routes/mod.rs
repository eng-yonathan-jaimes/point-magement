//! HTTP surface. Every `/v1` endpoint speaks compact MessagePack and needs
//! the protocol header; all but login and the leaderboard need a session.
//! `/v1/events` is the exception to MessagePack: a server-sent event stream
//! of change notices, see `events.rs`.

mod activity;
mod audit;
mod auth;
mod churches;
mod import;
mod input;
mod leaderboard;
mod participants;
mod points;
mod registrations;
mod reports;
mod roster;
mod scans;
mod schedule;
mod sessions;
mod teams;
mod users;

use axum::extract::DefaultBodyLimit;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use pm_core::wire::PROTOCOL_VERSION;

use crate::AppState;
use crate::events;
use crate::middleware::protocol_guard;

/// Largest spreadsheet accepted for import.
const IMPORT_LIMIT: usize = 10 * 1024 * 1024;

/// Lists API routes.
/// () -> Router with /health and /v1/...
// One line per endpoint: the whole surface in one place.
#[allow(clippy::too_many_lines)]
pub fn router() -> Router<AppState> {
    let v1 = Router::new()
        .route("/auth/login", post(auth::login))
        .route("/auth/me", get(auth::me))
        .route("/auth/logout", post(auth::logout))
        .route("/activity/current", get(activity::current))
        .route("/activities/{id}/start", post(activity::start))
        .route("/activities/{id}/end", post(activity::end))
        .route("/activities/{id}/reset", post(activity::reset))
        .route("/scans", post(scans::record))
        .route("/scans/cancel", post(points::cancel))
        .route("/teams/board", get(teams::board))
        .route("/team-awards", post(teams::award))
        .route("/roster", get(roster::roster))
        .route(
            "/participants",
            get(participants::list).post(participants::create),
        )
        .route(
            "/participants/import",
            post(import::import).layer(DefaultBodyLimit::max(IMPORT_LIMIT)),
        )
        .route("/participants/{id}", post(participants::update))
        .route("/participants/{id}/delete", post(participants::delete))
        .route("/participants/{id}/tag", get(participants::tag))
        .route("/participants/{id}/history", get(points::history))
        .route("/participants/{id}/points", post(points::adjust))
        .route(
            "/participants/by-number/{number}/tag",
            get(participants::tag_by_number),
        )
        .route("/registrations", get(registrations::book))
        .route(
            "/registrations/import",
            post(registrations::import).layer(DefaultBodyLimit::max(IMPORT_LIMIT)),
        )
        .route("/registrations/forms", post(registrations::create_form))
        .route(
            "/registrations/forms/{id}",
            post(registrations::update_form),
        )
        .route(
            "/registrations/forms/{id}/delete",
            post(registrations::delete_form),
        )
        .route("/registrations/permits", post(registrations::create_permit))
        .route(
            "/registrations/permits/{id}",
            post(registrations::update_permit),
        )
        .route(
            "/registrations/permits/{id}/delete",
            post(registrations::delete_permit),
        )
        .route(
            "/registrations/withdrawn",
            post(registrations::create_withdrawn),
        )
        .route(
            "/registrations/withdrawn/{id}",
            post(registrations::update_withdrawn),
        )
        .route(
            "/registrations/withdrawn/{id}/delete",
            post(registrations::delete_withdrawn),
        )
        .route("/registrations/staff", post(registrations::create_staff))
        .route(
            "/registrations/staff/{id}",
            post(registrations::update_staff),
        )
        .route(
            "/registrations/staff/{id}/delete",
            post(registrations::delete_staff),
        )
        .route("/registrations/sizes", post(registrations::create_sizes))
        .route(
            "/registrations/sizes/{id}",
            post(registrations::update_sizes),
        )
        .route(
            "/registrations/sizes/{id}/delete",
            post(registrations::delete_sizes),
        )
        .route("/churches", get(churches::list).post(churches::create))
        .route("/churches/{id}", post(churches::update))
        .route("/schedule", get(schedule::get))
        .route("/stages", post(schedule::create_stage))
        .route("/stages/{id}", post(schedule::update_stage))
        .route("/stages/{id}/delete", post(schedule::delete_stage))
        .route("/contests", post(schedule::create_contest))
        .route("/contests/{id}", post(schedule::update_contest))
        .route("/contests/{id}/delete", post(schedule::delete_contest))
        .route("/users", get(users::list).post(users::create))
        .route("/users/{id}", post(users::update))
        .route("/users/{id}/sessions", get(sessions::list))
        .route("/sessions/{id}/revoke", post(sessions::revoke))
        .route("/audit", get(audit::log))
        .route("/audit/points", get(audit::points))
        .route("/reports/summary", get(reports::summary))
        .route("/reports/event.xlsx", get(reports::workbook))
        .route("/leaderboard", get(leaderboard::get))
        .route("/events", get(events::stream))
        .route_layer(axum::middleware::from_fn(protocol_guard));

    Router::new().route("/health", get(health)).nest("/v1", v1)
}

/// Reports server alive.
/// GET /health -> 200 {"status":"ok"}
async fn health() -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::OK,
        Json(serde_json::json!({ "status": "ok", "protocol": PROTOCOL_VERSION })),
    )
}
