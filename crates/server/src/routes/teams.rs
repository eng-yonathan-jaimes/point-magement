//! Team results: the board staff see, and entering one result per team
//! [decisions 6, 22, 24].

use axum::extract::{Query, State};
use pm_core::ids::to_uuid_text;
use pm_core::wire::{
    ActivityKind, AwardInfo, AwardStatus, LadderStep, TeamAwardRequest, TeamAwardResponse,
    TeamBoard, TeamCard,
};
use serde::Deserialize;
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};

use super::activity::load_activity;
use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::msgpack::Msgpack;

#[derive(Debug, Deserialize)]
pub struct BoardQuery {
    /// Admins may open an ended activity to enter a missed result.
    activity_id: Option<i32>,
}

/// Returns team board.
/// GET /v1/teams/board -> TeamBoard { teams: [..], .. }
pub async fn board(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<BoardQuery>,
) -> ApiResult<Msgpack<TeamBoard>> {
    if q.activity_id.is_some() && !user.is_admin() {
        return Err(ApiError::Forbidden);
    }

    let activity = load_activity(&state.db, q.activity_id).await?;
    let Some(activity) = activity.filter(|a| a.kind == ActivityKind::Team) else {
        return Ok(Msgpack(TeamBoard::default()));
    };

    let ladder = sqlx::query(
        "SELECT cp.position, cp.points FROM contest_points cp
           JOIN activity a ON a.contest_id = cp.contest_id
          WHERE a.id = $1 ORDER BY cp.position",
    )
    .bind(activity.id)
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| LadderStep {
        position: r.get("position"),
        points: r.get("points"),
    })
    .collect();

    let teams = sqlx::query(
        "SELECT t.id, t.name,
                (SELECT COUNT(*) FROM v_team_member m WHERE m.team_id = t.id)::INT AS members,
                ta.points AS award_points, ta.position AS award_position,
                ta.member_count AS award_members,
                full_name(u.first_name, u.last_name) AS award_by,
                epoch_ms(ta.created_at) AS award_at_ms
           FROM activity a
           JOIN contest c ON c.id = a.contest_id
           JOIN team t    ON t.stage_id = c.stage_id
      LEFT JOIN team_award ta ON ta.team_id = t.id AND ta.activity_id = a.id
      LEFT JOIN app_user u    ON u.id = ta.user_id
          WHERE a.id = $1
            AND ($2 OR EXISTS (SELECT 1 FROM staff_team st
                                WHERE st.user_id = $3 AND st.team_id = t.id))
          ORDER BY t.id",
    )
    .bind(activity.id)
    .bind(user.is_admin())
    .bind(user.id)
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| TeamCard {
        team_id: r.get("id"),
        name: r.get("name"),
        members: r.get("members"),
        award: award_from(&r),
    })
    .collect();

    Ok(Msgpack(TeamBoard {
        activity: Some(activity),
        ladder,
        teams,
    }))
}

/// Records team result.
/// { team 3, position 1 } -> TeamAwardResponse { status: Ok, .. }
pub async fn award(
    State(state): State<AppState>,
    user: AuthUser,
    Msgpack(req): Msgpack<TeamAwardRequest>,
) -> ApiResult<Msgpack<TeamAwardResponse>> {
    match (req.position, req.points) {
        (Some(p), None) if p > 0 => {}
        (None, Some(p)) if p >= 0 => {}
        _ => {
            return Err(ApiError::BadRequest(
                "Elija un puesto o escriba los puntos".to_owned(),
            ));
        }
    }

    let status: String = sqlx::query_scalar(
        "SELECT status FROM award_team_points($1, $2, $3, $4, $5, NULL, $6::uuid)",
    )
    .bind(req.activity_id)
    .bind(req.team_id)
    .bind(user.id)
    .bind(req.position)
    .bind(req.points)
    .bind(to_uuid_text(&req.client_request_id))
    .fetch_one(&state.db)
    .await?;

    Ok(Msgpack(TeamAwardResponse {
        status: AwardStatus::from_sql(&status)?,
        award: load_award(&state.db, req.activity_id, req.team_id).await?,
    }))
}

/// Loads team result.
/// (activity 4, team 3) -> Some(AwardInfo { points: 30, .. })
async fn load_award(db: &PgPool, activity_id: i32, team_id: i32) -> ApiResult<Option<AwardInfo>> {
    Ok(sqlx::query(
        "SELECT ta.points AS award_points, ta.position AS award_position,
                ta.member_count AS award_members,
                full_name(u.first_name, u.last_name) AS award_by,
                epoch_ms(ta.created_at) AS award_at_ms
           FROM team_award ta JOIN app_user u ON u.id = ta.user_id
          WHERE ta.activity_id = $1 AND ta.team_id = $2",
    )
    .bind(activity_id)
    .bind(team_id)
    .fetch_optional(db)
    .await?
    .and_then(|r| award_from(&r)))
}

/// Reads a team result from a row's `award_*` columns; none when the team
/// has no result yet.
/// row { award_points: 30, award_position: 1, .. } -> Some(AwardInfo { points: 30, .. })
fn award_from(r: &PgRow) -> Option<AwardInfo> {
    r.get::<Option<i32>, _>("award_points")
        .map(|points| AwardInfo {
            points,
            position: r.get("award_position"),
            members: r.get("award_members"),
            by: r.get("award_by"),
            at_ms: r.get("award_at_ms"),
        })
}
