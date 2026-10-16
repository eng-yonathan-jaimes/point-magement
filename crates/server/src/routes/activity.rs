//! What is running now, and starting and ending activities live
//! [decision 17].

use axum::extract::{Path, State};
use std::hash::{DefaultHasher, Hash, Hasher};

use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use pm_core::wire::{
    ActivityStatus, ContestKind, ControlResponse, ControlStatus, CurrentActivity, Permission, Saved,
};
use sqlx::{PgPool, Row};

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::middleware::{not_modified, now_ms};
use crate::msgpack::Msgpack;

/// Loads running activity.
/// db -> Some(CurrentActivity { name: "Relay", .. })
pub async fn load_current(db: &PgPool) -> ApiResult<Option<CurrentActivity>> {
    load_activity(db, None).await
}

/// Loads one activity.
/// Some(4) -> Some(CurrentActivity { id: 4, .. })
pub async fn load_activity(db: &PgPool, id: Option<i32>) -> ApiResult<Option<CurrentActivity>> {
    let row = sqlx::query(
        "SELECT a.id, a.name, a.scoring_mode::TEXT AS mode, s.name AS stage_name,
                epoch_ms(a.start_at) AS started_at_ms
           FROM activity a
           JOIN contest c ON c.id = a.contest_id
           JOIN stage s   ON s.id = c.stage_id
          WHERE CASE WHEN $1::INT IS NULL THEN a.state = 'running' ELSE a.id = $1 END",
    )
    .bind(id)
    .fetch_optional(db)
    .await?;

    row.map(|r| {
        Ok(CurrentActivity {
            id: r.get("id"),
            name: r.get("name"),
            kind: ContestKind::from_sql(r.get("mode"))?.into(),
            stage_name: r.get("stage_name"),
            started_at_ms: r.get::<Option<i64>, _>("started_at_ms").unwrap_or(0),
        })
    })
    .transpose()
}

/// Answers running check.
/// GET /v1/activity/current -> ActivityStatus or 304
pub async fn current(
    State(state): State<AppState>,
    _user: AuthUser,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let current = load_current(&state.db).await?;
    // From everything the phone shows, not just the id: an activity reset
    // and started again keeps its id but not its start time, and a rename
    // keeps both. A tag on the id alone would hide those from the phone.
    let tag = match &current {
        Some(a) => {
            let mut h = DefaultHasher::new();
            (a.id, a.started_at_ms, &a.name, &a.stage_name, a.kind as u8).hash(&mut h);
            format!("\"a{:016x}\"", h.finish())
        }
        None => "\"none\"".to_owned(),
    };
    let etag = HeaderValue::from_str(&tag).map_err(|e| ApiError::Internal(e.into()))?;
    if let Some(unchanged) = not_modified(&headers, &etag) {
        return Ok(unchanged);
    }

    let body = Msgpack(ActivityStatus {
        current,
        server_time_ms: now_ms(),
    });
    Ok(([(header::ETAG, etag)], body).into_response())
}

/// Starts an activity.
/// POST /v1/activities/4/start -> ControlStatus::Ok
pub async fn start(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
) -> ApiResult<Msgpack<ControlResponse>> {
    control(&state, &user, id, Control::Start).await
}

/// Ends an activity.
/// POST /v1/activities/4/end -> ControlStatus::Ok
pub async fn end(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
) -> ApiResult<Msgpack<ControlResponse>> {
    control(&state, &user, id, Control::End).await
}

/// Resets an activity.
/// POST /v1/activities/4/reset -> pending, points removed
pub async fn reset(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
) -> ApiResult<Msgpack<Saved>> {
    user.require_admin()?;
    let mut tx = state.db.begin().await?;
    ensure_activity(&mut *tx, id).await?;
    sqlx::query("SELECT reset_activity($1, $2)")
        .bind(id)
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Msgpack(Saved { id }))
}

#[derive(Clone, Copy, Debug)]
enum Control {
    Start,
    End,
}

/// Runs start/end function.
/// (4, "start_activity") -> ControlResponse { status: Ok }
async fn control(
    state: &AppState,
    user: &AuthUser,
    activity_id: i32,
    action: Control,
) -> ApiResult<Msgpack<ControlResponse>> {
    user.require(Permission::ManageSchedule)?;

    ensure_activity(&state.db, activity_id).await?;

    let query = match action {
        Control::Start => sqlx::query_scalar("SELECT status FROM start_activity($1, $2)"),
        Control::End => sqlx::query_scalar("SELECT status FROM end_activity($1, $2)"),
    };
    let status: String = query
        .bind(activity_id)
        .bind(user.id)
        .fetch_one(&state.db)
        .await?;

    Ok(Msgpack(ControlResponse {
        status: ControlStatus::from_sql(&status)?,
        current: load_current(&state.db).await?,
    }))
}

/// Refuses an activity id that does not exist, before a point function would
/// fail on it with an internal error.
/// (db, 999) -> Err(NotFound)
async fn ensure_activity<'e>(db: impl sqlx::PgExecutor<'e>, id: i32) -> ApiResult<()> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM activity WHERE id = $1)")
        .bind(id)
        .fetch_one(db)
        .await?;
    if exists {
        Ok(())
    } else {
        Err(ApiError::NotFound)
    }
}
