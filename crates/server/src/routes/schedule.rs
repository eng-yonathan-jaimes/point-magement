//! The event's schedule: stages with their teams, and contests with their
//! scoring. A contest and its single activity are one item on screen
//! [decision 19], so these endpoints create and edit both together.

use axum::extract::{Path, State};
use pm_core::wire::{
    ContestInput, ContestKind, ContestView, Grouping, LadderStep, Permission, RunState, Saved,
    Schedule, StageInput, StageView, TeamView,
};
use sqlx::{Postgres, Row, Transaction};

use super::activity::load_current;
use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::msgpack::Msgpack;

/// Longest ladder accepted.
const MAX_LADDER: usize = 100;

/// Returns full schedule.
/// GET /v1/schedule -> Schedule { stages: [..] }
pub async fn get(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Msgpack<Schedule>> {
    let db = &state.db;

    let mut stages: Vec<StageView> = sqlx::query(
        "SELECT id, name, sort_order, grouping_mode::TEXT AS grouping, block_size
           FROM stage ORDER BY sort_order, id",
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| {
        Ok(StageView {
            id: r.get("id"),
            name: r.get("name"),
            sort_order: r.get("sort_order"),
            grouping: Grouping::from_sql(r.get("grouping"))?,
            block_size: r.get("block_size"),
            teams: Vec::new(),
            contests: Vec::new(),
        })
    })
    .collect::<ApiResult<_>>()?;

    let teams = sqlx::query(
        "SELECT t.stage_id, t.id, t.name,
                (SELECT COUNT(*) FROM v_team_member m WHERE m.team_id = t.id)::INT AS members
           FROM team t ORDER BY t.id",
    )
    .fetch_all(db)
    .await?;
    for r in teams {
        let stage_id: i32 = r.get("stage_id");
        if let Some(s) = stages.iter_mut().find(|s| s.id == stage_id) {
            s.teams.push(TeamView {
                id: r.get("id"),
                name: r.get("name"),
                members: r.get("members"),
            });
        }
    }

    let contests = sqlx::query(
        "SELECT c.stage_id, c.id, a.id AS activity_id, c.name, c.description, c.sort_order,
                a.scoring_mode::TEXT AS mode, a.fixed_points, a.default_points,
                epoch_ms(a.planned_start) AS planned_start_ms, a.state::TEXT AS state,
                epoch_ms(a.start_at) AS started_at_ms, epoch_ms(a.end_at) AS ended_at_ms,
                CASE WHEN a.scoring_mode = 'manual'
                     THEN ARRAY(SELECT cp.position FROM contest_points cp
                                 WHERE cp.contest_id = c.id ORDER BY cp.position)
                     ELSE ARRAY(SELECT sp.position FROM activity_scan_points sp
                                 WHERE sp.activity_id = a.id ORDER BY sp.position)
                END AS ladder_positions,
                CASE WHEN a.scoring_mode = 'manual'
                     THEN ARRAY(SELECT cp.points FROM contest_points cp
                                 WHERE cp.contest_id = c.id ORDER BY cp.position)
                     ELSE ARRAY(SELECT sp.points FROM activity_scan_points sp
                                 WHERE sp.activity_id = a.id ORDER BY sp.position)
                END AS ladder_points
           FROM contest c JOIN activity a ON a.contest_id = c.id
          ORDER BY c.sort_order, c.id",
    )
    .fetch_all(db)
    .await?;
    for r in contests {
        let stage_id: i32 = r.get("stage_id");
        let positions: Vec<i32> = r.get("ladder_positions");
        let points: Vec<i32> = r.get("ladder_points");
        let contest = ContestView {
            id: r.get("id"),
            activity_id: r.get("activity_id"),
            name: r.get("name"),
            description: r.get("description"),
            sort_order: r.get("sort_order"),
            kind: ContestKind::from_sql(r.get("mode"))?,
            ladder: positions
                .into_iter()
                .zip(points)
                .map(|(position, points)| LadderStep { position, points })
                .collect(),
            fixed_points: r.get("fixed_points"),
            default_points: r.get("default_points"),
            planned_start_ms: r.get("planned_start_ms"),
            state: RunState::from_sql(r.get("state"))?,
            started_at_ms: r.get("started_at_ms"),
            ended_at_ms: r.get("ended_at_ms"),
        };
        if let Some(s) = stages.iter_mut().find(|s| s.id == stage_id) {
            s.contests.push(contest);
        }
    }

    Ok(Msgpack(Schedule {
        stages,
        current: load_current(db).await?,
    }))
}

// ------------------------------------------------------------------ stages

/// Creates a stage.
/// { name: "Day 1" } -> Saved { id: 2 }
pub async fn create_stage(
    State(state): State<AppState>,
    user: AuthUser,
    Msgpack(input): Msgpack<StageInput>,
) -> ApiResult<Msgpack<Saved>> {
    user.require(Permission::ManageSchedule)?;
    let name = check_stage(&input)?;

    // Teams are generated by a trigger on insert.
    let id: i32 = sqlx::query_scalar(
        "INSERT INTO stage (name, sort_order, grouping_mode, block_size)
         VALUES ($1, $2, $3::grouping_mode, $4) RETURNING id",
    )
    .bind(name)
    .bind(input.sort_order)
    .bind(input.grouping.as_sql())
    .bind(input.block_size)
    .fetch_one(&state.db)
    .await?;
    Ok(Msgpack(Saved { id }))
}

/// Updates a stage.
/// POST /v1/stages/2 { name: "Day 2" } -> Saved { id: 2 }
pub async fn update_stage(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
    Msgpack(input): Msgpack<StageInput>,
) -> ApiResult<Msgpack<Saved>> {
    user.require(Permission::ManageSchedule)?;
    let name = check_stage(&input)?;

    let mut tx = state.db.begin().await?;
    let row = sqlx::query(
        "SELECT grouping_mode::TEXT AS grouping, block_size FROM stage WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;

    let regroup = Grouping::from_sql(row.get("grouping"))? != input.grouping
        || row.get::<Option<i32>, _>("block_size") != input.block_size;

    if regroup {
        let started: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM activity a JOIN contest c ON c.id = a.contest_id
                             WHERE c.stage_id = $1 AND a.state <> 'pending')",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if started {
            return Err(ApiError::Conflict(
                "Esta etapa ya tiene actividades iniciadas; no se pueden cambiar sus equipos"
                    .to_owned(),
            ));
        }
    }

    sqlx::query(
        "UPDATE stage SET name = $2, sort_order = $3, grouping_mode = $4::grouping_mode,
                          block_size = $5
          WHERE id = $1",
    )
    .bind(id)
    .bind(name)
    .bind(input.sort_order)
    .bind(input.grouping.as_sql())
    .bind(input.block_size)
    .execute(&mut *tx)
    .await?;

    if regroup {
        // No activity has started, so no points or results refer to these
        // teams; staff assignments go with them.
        sqlx::query("DELETE FROM team WHERE stage_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("SELECT generate_teams($1)")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(Msgpack(Saved { id }))
}

/// Deletes a stage.
/// POST /v1/stages/2/delete -> stage, teams, contests gone
pub async fn delete_stage(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
) -> ApiResult<Msgpack<Saved>> {
    user.require(Permission::ManageSchedule)?;

    let mut tx = state.db.begin().await?;
    let name: String = sqlx::query_scalar("SELECT name FROM stage WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError::NotFound)?;

    let has_points: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM activity a JOIN contest c ON c.id = a.contest_id
                         WHERE c.stage_id = $1
                           AND (a.state <> 'pending'
                                OR EXISTS (SELECT 1 FROM scan s WHERE s.activity_id = a.id)
                                OR EXISTS (SELECT 1 FROM team_award w WHERE w.activity_id = a.id)
                                OR EXISTS (SELECT 1 FROM point_audit p WHERE p.activity_id = a.id)))
             OR EXISTS (SELECT 1 FROM team t
                         WHERE t.stage_id = $1
                           AND (EXISTS (SELECT 1 FROM team_award w WHERE w.team_id = t.id)
                                OR EXISTS (SELECT 1 FROM point_audit p WHERE p.team_id = t.id)))",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if has_points {
        only_admin_once_used(&user)?;
        sqlx::query(
            "SELECT wipe_activity(a.id, $2, 'delete_activity')
               FROM activity a JOIN contest c ON c.id = a.contest_id
              WHERE c.stage_id = $1 ORDER BY a.id",
        )
        .bind(id)
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
        // Changes made outside any activity may still name one of these
        // teams; the note goes, the points stay.
        sqlx::query(
            "UPDATE point_audit SET team_id = NULL
              WHERE team_id IN (SELECT id FROM team WHERE stage_id = $1)",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }

    // Ladders and staff assignments go with their rows (ON DELETE CASCADE).
    sqlx::query(
        "DELETE FROM activity WHERE contest_id IN (SELECT id FROM contest WHERE stage_id = $1)",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM contest WHERE stage_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM team WHERE stage_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM stage WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    audit_delete(&mut tx, user.id, "stage", id, &name).await?;
    tx.commit().await?;
    Ok(Msgpack(Saved { id }))
}

/// Validates stage input.
/// { name: "  " } -> Err("...obligatorio")
fn check_stage(input: &StageInput) -> ApiResult<String> {
    let name = input.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(ApiError::BadRequest(
            "El nombre de la etapa es obligatorio (hasta 100 caracteres)".to_owned(),
        ));
    }
    match (input.grouping, input.block_size) {
        (Grouping::Blocks, Some(n)) if n > 0 => Ok(name),
        (Grouping::Blocks, _) => Err(ApiError::BadRequest(
            "Indique cuántos participantes tiene cada bloque".to_owned(),
        )),
        (_, None) => Ok(name),
        (_, Some(_)) => Err(ApiError::BadRequest(
            "El tamaño de bloque solo aplica a etapas por bloques".to_owned(),
        )),
    }
}

// ---------------------------------------------------------------- contests

/// Creates a contest.
/// { name: "Relay", kind: Team } -> Saved { id: 9 }
pub async fn create_contest(
    State(state): State<AppState>,
    user: AuthUser,
    Msgpack(input): Msgpack<ContestInput>,
) -> ApiResult<Msgpack<Saved>> {
    user.require(Permission::ManageSchedule)?;
    let name = check_contest(&input)?;

    let mut tx = state.db.begin().await?;
    let contest_id: i32 = sqlx::query_scalar(
        "INSERT INTO contest (stage_id, name, description, sort_order)
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(input.stage_id)
    .bind(&name)
    .bind(clean_description(input.description.as_deref()))
    .bind(input.sort_order)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_foreign_key_violation() => {
            ApiError::BadRequest("La etapa no existe".to_owned())
        }
        _ => e.into(),
    })?;

    let activity_id: i32 = sqlx::query_scalar(
        "INSERT INTO activity (contest_id, name, sort_order, scoring_mode, fixed_points,
                               default_points, planned_start)
         VALUES ($1, $2, $3, $4::scoring_mode, $5, $6, from_epoch_ms($7)) RETURNING id",
    )
    .bind(contest_id)
    .bind(&name)
    .bind(input.sort_order)
    .bind(input.kind.as_sql())
    .bind(fixed_points(&input))
    .bind(input.default_points)
    .bind(input.planned_start_ms)
    .fetch_one(&mut *tx)
    .await?;

    write_ladder(&mut tx, input.kind, contest_id, activity_id, &input.ladder).await?;
    tx.commit().await?;
    Ok(Msgpack(Saved { id: contest_id }))
}

/// Updates a contest.
/// POST /v1/contests/9 { name: "Relay 2" } -> Saved { id: 9 }
pub async fn update_contest(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
    Msgpack(input): Msgpack<ContestInput>,
) -> ApiResult<Msgpack<Saved>> {
    user.require(Permission::ManageSchedule)?;
    let name = check_contest(&input)?;

    let mut tx = state.db.begin().await?;
    let row = sqlx::query(
        "SELECT a.id, a.state::TEXT AS state, a.scoring_mode::TEXT AS mode, c.stage_id
           FROM contest c JOIN activity a ON a.contest_id = c.id
          WHERE c.id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    let activity_id: i32 = row.get("id");
    let pending = row.get::<String, _>("state") == "pending";

    if row.get::<i32, _>("stage_id") != input.stage_id && !pending {
        return Err(ApiError::Conflict(
            "La actividad ya comenzó; no se puede mover a otra etapa".to_owned(),
        ));
    }

    sqlx::query(
        "UPDATE contest SET stage_id = $2, name = $3, description = $4, sort_order = $5
          WHERE id = $1",
    )
    .bind(id)
    .bind(input.stage_id)
    .bind(&name)
    .bind(clean_description(input.description.as_deref()))
    .bind(input.sort_order)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "UPDATE activity SET name = $2, sort_order = $3, planned_start = from_epoch_ms($4)
          WHERE id = $1",
    )
    .bind(activity_id)
    .bind(&name)
    .bind(input.sort_order)
    .bind(input.planned_start_ms)
    .execute(&mut *tx)
    .await?;

    if pending {
        sqlx::query(
            "UPDATE activity SET scoring_mode = $2::scoring_mode, fixed_points = $3,
                                 default_points = $4
              WHERE id = $1",
        )
        .bind(activity_id)
        .bind(input.kind.as_sql())
        .bind(fixed_points(&input))
        .bind(input.default_points)
        .execute(&mut *tx)
        .await?;
        write_ladder(&mut tx, input.kind, id, activity_id, &input.ladder).await?;
    } else if scoring_changed(&mut tx, &row, &input, id, activity_id).await? {
        return Err(ApiError::Conflict(
            "La actividad ya comenzó; no se puede cambiar su puntuación".to_owned(),
        ));
    }

    tx.commit().await?;
    Ok(Msgpack(Saved { id }))
}

/// Deletes a contest.
/// POST /v1/contests/9/delete -> contest and activity gone
pub async fn delete_contest(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
) -> ApiResult<Msgpack<Saved>> {
    user.require(Permission::ManageSchedule)?;

    let mut tx = state.db.begin().await?;
    let row = sqlx::query(
        "SELECT c.name, a.id AS activity_id,
                a.state <> 'pending'
                OR EXISTS (SELECT 1 FROM scan s WHERE s.activity_id = a.id)
                OR EXISTS (SELECT 1 FROM team_award w WHERE w.activity_id = a.id)
                OR EXISTS (SELECT 1 FROM point_audit p WHERE p.activity_id = a.id) AS used
           FROM contest c JOIN activity a ON a.contest_id = c.id
          WHERE c.id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    if row.get::<bool, _>("used") {
        only_admin_once_used(&user)?;
        sqlx::query("SELECT wipe_activity($1, $2, 'delete_activity')")
            .bind(row.get::<i32, _>("activity_id"))
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
    }

    // Ladders go with their rows (ON DELETE CASCADE).
    sqlx::query("DELETE FROM activity WHERE contest_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM contest WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let name: String = row.get("name");
    audit_delete(&mut tx, user.id, "contest", id, &name).await?;
    tx.commit().await?;
    Ok(Msgpack(Saved { id }))
}

/// Allows only admin.
/// staff user -> Err(Conflict "...solo el administrador...")
fn only_admin_once_used(user: &AuthUser) -> ApiResult<()> {
    if user.is_admin() {
        Ok(())
    } else {
        Err(ApiError::Conflict(
            "Esto ya tiene puntos registrados; solo el administrador puede eliminarlo".to_owned(),
        ))
    }
}

/// Logs a deletion.
/// (user 1, "stage", 2, "Day 1") -> audit_log row
async fn audit_delete(
    tx: &mut Transaction<'static, Postgres>,
    user_id: i32,
    entity: &str,
    id: i32,
    name: &str,
) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO audit_log (user_id, action, entity, entity_id, detail)
         VALUES ($1, 'delete', $2, $3, jsonb_build_object('name', $4::TEXT))",
    )
    .bind(user_id)
    .bind(entity)
    .bind(id.to_string())
    .bind(name)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Detects scoring change.
/// (old kind Team, new kind FixedScan) -> true
async fn scoring_changed(
    tx: &mut Transaction<'static, Postgres>,
    row: &sqlx::postgres::PgRow,
    input: &ContestInput,
    contest_id: i32,
    activity_id: i32,
) -> ApiResult<bool> {
    if ContestKind::from_sql(row.get("mode"))? != input.kind {
        return Ok(true);
    }
    let current: Vec<i32> = if input.kind == ContestKind::Team {
        sqlx::query_scalar(
            "SELECT points FROM contest_points WHERE contest_id = $1 ORDER BY position",
        )
        .bind(contest_id)
        .fetch_all(&mut **tx)
        .await?
    } else {
        sqlx::query_scalar(
            "SELECT points FROM activity_scan_points WHERE activity_id = $1 ORDER BY position",
        )
        .bind(activity_id)
        .fetch_all(&mut **tx)
        .await?
    };
    let fixed: (Option<i32>, i32) =
        sqlx::query_as("SELECT fixed_points, default_points FROM activity WHERE id = $1")
            .bind(activity_id)
            .fetch_one(&mut **tx)
            .await?;
    Ok(current != input.ladder || fixed != (fixed_points(input), input.default_points))
}

/// Replaces points ladder.
/// [30, 20, 10] -> ladder rows 1st=30, 2nd=20, 3rd=10
async fn write_ladder(
    tx: &mut Transaction<'static, Postgres>,
    kind: ContestKind,
    contest_id: i32,
    activity_id: i32,
    ladder: &[i32],
) -> ApiResult<()> {
    sqlx::query("DELETE FROM contest_points WHERE contest_id = $1")
        .bind(contest_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM activity_scan_points WHERE activity_id = $1")
        .bind(activity_id)
        .execute(&mut **tx)
        .await?;

    let (query, owner) = match kind {
        ContestKind::Team => (
            sqlx::query(
                "INSERT INTO contest_points (contest_id, position, points)
                 SELECT $1, ord::INT, pts FROM unnest($2::INT[]) WITH ORDINALITY AS l(pts, ord)",
            ),
            contest_id,
        ),
        ContestKind::RankedScan => (
            sqlx::query(
                "INSERT INTO activity_scan_points (activity_id, position, points)
                 SELECT $1, ord::INT, pts FROM unnest($2::INT[]) WITH ORDINALITY AS l(pts, ord)",
            ),
            activity_id,
        ),
        ContestKind::FixedScan => return Ok(()),
    };
    query.bind(owner).bind(ladder).execute(&mut **tx).await?;
    Ok(())
}

/// Picks fixed points.
/// FixedScan with Some(5) -> Some(5), Team -> None
fn fixed_points(input: &ContestInput) -> Option<i32> {
    (input.kind == ContestKind::FixedScan).then_some(input.fixed_points.unwrap_or(0))
}

/// Validates contest input.
/// { name: "Relay", ladder: [-1] } -> Err("...sin valores negativos")
fn check_contest(input: &ContestInput) -> ApiResult<String> {
    let name = input.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(ApiError::BadRequest(
            "El nombre del concurso es obligatorio (hasta 100 caracteres)".to_owned(),
        ));
    }
    if input.ladder.len() > MAX_LADDER || input.ladder.iter().any(|&p| p < 0) {
        return Err(ApiError::BadRequest(format!(
            "La tabla de puntos admite hasta {MAX_LADDER} puestos, sin valores negativos"
        )));
    }
    if input.default_points < 0 || input.fixed_points.is_some_and(|p| p < 0) {
        return Err(ApiError::BadRequest(
            "Los puntos no pueden ser negativos".to_owned(),
        ));
    }
    if input.kind == ContestKind::FixedScan && input.fixed_points.is_none() {
        return Err(ApiError::BadRequest(
            "Indique cuántos puntos da cada escaneo".to_owned(),
        ));
    }
    Ok(name)
}

/// Cleans optional description.
/// Some("  ") -> None, Some(" Fun ") -> Some("Fun")
fn clean_description(text: Option<&str>) -> Option<String> {
    text.map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}
