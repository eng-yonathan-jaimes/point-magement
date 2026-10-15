//! Points by hand: a participant's ledger, adding or removing points with a
//! reason [decision 4], and cancelling a scan recorded by mistake
//! [decision 20]. The rules are `adjust_points_once` (0006) and
//! `cancel_scan` (0001); these handlers check permissions and inputs.

use axum::extract::{Path, State};
use pm_core::ids::{from_hex16, to_uuid_text};
use pm_core::wire::{
    CancelScanRequest, CancelScanResponse, CancelStatus, EntrySource, Permission, PointEntry,
    PointHistory, PointsAdjusted, PointsAdjustment,
};
use sqlx::Row;
use sqlx::postgres::PgRow;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::msgpack::Msgpack;

/// Largest single change by hand. Far above any real ladder; a typo with an
/// extra zero or two is refused rather than applied.
const MAX_DELTA: i32 = 10_000;
const MAX_REASON: usize = 200;
/// Rows of history returned, newest first.
const HISTORY_ROWS: i64 = 500;

/// Lists a participant's points ledger.
/// GET /v1/participants/17/history -> PointHistory { total: 35, entries: [..] }
pub async fn history(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(id): Path<i32>,
) -> ApiResult<Msgpack<PointHistory>> {
    let total: i32 =
        sqlx::query_scalar("SELECT total FROM participant_score WHERE participant_id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?
            .ok_or(ApiError::NotFound)?;

    let entries = sqlx::query(ledger_query!(
        " WHERE x.participant_id = $1 ORDER BY x.id DESC LIMIT $2"
    ))
    .bind(id)
    .bind(HISTORY_ROWS)
    .fetch_all(&state.db)
    .await?
    .iter()
    .map(ledger_entry)
    .collect::<ApiResult<Vec<_>>>()?;

    Ok(Msgpack(PointHistory { total, entries }))
}

/// The ledger's columns and joins, followed by `$tail` (its WHERE and ORDER
/// BY), shared by one person's history and the feed of everyone
/// (`audit.rs`). A macro so the query stays one static string. The row that
/// recorded a scan offers it for cancelling while it stands; the removal a
/// cancellation writes is a manual row of its own.
macro_rules! ledger_query {
    ($tail:literal) => {
        concat!(
            "
    SELECT x.id,
           x.participant_id,
           '#' || p.participant_number || ' ' || p.first_name || ' ' || p.last_name AS participant,
           epoch_ms(x.occurred_at) AS at_ms,
           CASE WHEN x.type = 'add' THEN x.points ELSE -x.points END AS delta,
           x.requested_points AS requested,
           x.total_after,
           x.source::TEXT AS source,
           a.name::TEXT AS activity,
           x.scan_position AS position,
           u.first_name || ' ' || u.last_name AS by,
           x.reason,
           CASE WHEN x.source IN ('nfc', 'qr', 'typed') AND s.cancelled_at IS NULL
                THEN replace(s.client_scan_id::TEXT, '-', '') END AS cancel_scan,
           (x.source IN ('nfc', 'qr', 'typed') AND s.cancelled_at IS NOT NULL) AS cancelled
      FROM point_audit x
      JOIN participant p   ON p.id = x.participant_id
      JOIN app_user u      ON u.id = x.user_id
      LEFT JOIN activity a ON a.id = x.activity_id
      LEFT JOIN scan s     ON s.id = x.scan_id",
            $tail
        )
    };
}
pub(crate) use ledger_query;

/// Reads one ledger row selected with `ledger_query!`.
/// row { delta: -5, source: "manual", .. } -> `PointEntry` { delta: -5, .. }
pub fn ledger_entry(r: &PgRow) -> ApiResult<PointEntry> {
    Ok(PointEntry {
        at_ms: r.get("at_ms"),
        delta: r.get("delta"),
        requested: r.get("requested"),
        total_after: r.get("total_after"),
        source: EntrySource::from_sql(r.get("source"))?,
        activity: r.get("activity"),
        position: r.get("position"),
        by: r.get("by"),
        reason: r.get("reason"),
        cancel_scan: r
            .get::<Option<String>, _>("cancel_scan")
            .map(|hex| from_hex16(&hex))
            .transpose()?,
        cancelled: r.get::<Option<bool>, _>("cancelled").unwrap_or(false),
    })
}

/// Adds or removes points by hand, once per request id.
/// POST /v1/participants/17/points { delta: -10, reason } -> PointsAdjusted { applied: 5, .. }
pub async fn adjust(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
    Msgpack(req): Msgpack<PointsAdjustment>,
) -> ApiResult<Msgpack<PointsAdjusted>> {
    user.require(Permission::ManualPoints)?;
    let reason = reason(&req.reason)?;
    if req.delta == 0 || req.delta.abs() > MAX_DELTA {
        return Err(ApiError::BadRequest(format!(
            "Escriba una cantidad de puntos distinta de cero, de hasta {MAX_DELTA}"
        )));
    }
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM participant WHERE id = $1)")
            .bind(id)
            .fetch_one(&state.db)
            .await?;
    if !exists {
        return Err(ApiError::NotFound);
    }

    let row = sqlx::query(
        "SELECT requested, applied, new_total FROM adjust_points_once($1::uuid, $2, $3, $4, $5)",
    )
    .bind(to_uuid_text(&req.client_request_id))
    .bind(id)
    .bind(user.id)
    .bind(req.delta)
    .bind(reason)
    .fetch_one(&state.db)
    .await?;

    Ok(Msgpack(PointsAdjusted {
        requested: row.get("requested"),
        applied: row.get("applied"),
        new_total: row.get("new_total"),
    }))
}

/// Cancels a scan recorded by mistake.
/// POST /v1/scans/cancel { client_scan_id, reason } -> CancelScanResponse { removed: 10, .. }
pub async fn cancel(
    State(state): State<AppState>,
    user: AuthUser,
    Msgpack(req): Msgpack<CancelScanRequest>,
) -> ApiResult<Msgpack<CancelScanResponse>> {
    user.require(Permission::ManualPoints)?;
    let reason = reason(&req.reason)?;

    let scan_id: i64 = sqlx::query_scalar("SELECT id FROM scan WHERE client_scan_id = $1::uuid")
        .bind(to_uuid_text(&req.client_scan_id))
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| {
            // Usually a scan still waiting in a phone's queue.
            ApiError::BadRequest(
                "Ese registro todavía no llegó al servidor. Espere a que se envíe.".to_owned(),
            )
        })?;

    let row = sqlx::query("SELECT status, removed, new_total FROM cancel_scan($1, $2, $3)")
        .bind(scan_id)
        .bind(user.id)
        .bind(reason)
        .fetch_one(&state.db)
        .await?;

    let status = match row.get::<String, _>("status").as_str() {
        "ok" => CancelStatus::Ok,
        "already_cancelled" => CancelStatus::AlreadyCancelled,
        other => {
            return Err(ApiError::Internal(anyhow::anyhow!(
                "unknown cancel status {other:?}"
            )));
        }
    };
    Ok(Msgpack(CancelScanResponse {
        status,
        removed: row.get("removed"),
        new_total: row.get("new_total"),
    }))
}

/// Checks a reason for the ledger.
/// "  Se salió de la fila " -> Ok("Se salió de la fila"), "" -> Err
fn reason(text: &str) -> ApiResult<&str> {
    let text = text.trim();
    if text.is_empty() {
        return Err(ApiError::BadRequest("Escriba el motivo".to_owned()));
    }
    if text.chars().count() > MAX_REASON {
        return Err(ApiError::BadRequest(format!(
            "El motivo es demasiado largo (máximo {MAX_REASON} caracteres)"
        )));
    }
    Ok(text)
}
