//! What is running now, and starting and ending activities live
//! [decision 17].

use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use pm_core::wire::{
    ActivityKind, ActivityStatus, ControlResponse, ControlStatus, CurrentActivity, Permission,
    Saved,
};
use sqlx::{PgPool, Row};

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::middleware::now_ms;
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

    Ok(row.map(|r| CurrentActivity {
        id: r.get("id"),
        name: r.get("name"),
        kind: if r.get::<String, _>("mode") == "manual" {
            ActivityKind::Team
        } else {
            ActivityKind::Scan
        },
        stage_name: r.get("stage_name"),
        started_at_ms: r.get::<Option<i64>, _>("started_at_ms").unwrap_or(0),
    }))
}

/// Answers running check.
/// GET /v1/activity/current -> ActivityStatus or 304
pub async fn current(
    State(state): State<AppState>,
    _user: AuthUser,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let current = load_current(&state.db).await?;
    let etag = match &current {
        Some(a) => format!("\"a{}\"", a.id),
        None => "\"none\"".to_owned(),
    };
    let etag_value = HeaderValue::from_str(&etag).expect("etag is ASCII");

    let unchanged = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == etag);

    if unchanged {
        return Ok((StatusCode::NOT_MODIFIED, [(header::ETAG, etag_value)]).into_response());
    }

    let body = Msgpack(ActivityStatus {
        current,
        server_time_ms: now_ms(),
    });
    Ok(([(header::ETAG, etag_value)], body).into_response())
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
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM activity WHERE id = $1)")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if !exists {
        return Err(ApiError::NotFound);
    }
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

    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM activity WHERE id = $1)")
        .bind(activity_id)
        .fetch_one(&state.db)
        .await?;
    if !exists {
        return Err(crate::ApiError::NotFound);
    }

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
