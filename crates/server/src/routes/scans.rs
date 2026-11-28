//! Recording scans. Each tap goes through `record_scan`, which decides the
//! activity, the ranking and the points (ADR 0005, ADR 0006).

use axum::extract::State;
use pm_core::ids::{to_hex, to_uuid_text};
use pm_core::wire::{
    MAX_SCAN_BATCH, Permission, ScanBatch, ScanBatchResponse, ScanResult, ScanStatus,
};
use sqlx::Row;

use super::activity::load_current;
use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::middleware::now_ms;
use crate::msgpack::Msgpack;

/// How many times a batch is tried when PostgreSQL ends a deadlock by
/// cancelling it.
const ATTEMPTS: u32 = 3;

/// Records scan batch, in one statement: a phone's backlog of up to
/// [`MAX_SCAN_BATCH`] taps costs one round trip to the database and one
/// commit, not one of each per tap.
/// ScanBatch [3 taps] -> [ok, duplicate, ok]
pub async fn record(
    State(state): State<AppState>,
    user: AuthUser,
    Msgpack(batch): Msgpack<ScanBatch>,
) -> ApiResult<Msgpack<ScanBatchResponse>> {
    user.require(Permission::Scan)?;
    if batch.scans.len() > MAX_SCAN_BATCH {
        return Err(ApiError::BadRequest(format!(
            "Máximo {MAX_SCAN_BATCH} registros por envío"
        )));
    }

    let codes: Vec<String> = batch.scans.iter().map(|s| to_hex(&s.code)).collect();
    let sources: Vec<&str> = batch.scans.iter().map(|s| s.source.as_sql()).collect();
    let ids: Vec<String> = batch
        .scans
        .iter()
        .map(|s| to_uuid_text(&s.client_scan_id))
        .collect();
    let tapped: Vec<i64> = batch.scans.iter().map(|s| s.tapped_at_ms).collect();

    // In the order sent, oldest tap first, so a backlog ranks without
    // needless corrections; each later tap sees the earlier ones, so the
    // same shirt twice in one batch is a duplicate as it would be apart.
    // The batch is one transaction, and holding several people's totals at
    // once can deadlock with a team result for the same people. PostgreSQL
    // then cancels one side, which rolls the whole batch back, so it is
    // simply run again.
    let mut attempt = 1;
    let rows = loop {
        let result = sqlx::query(
            "SELECT r.status, r.participant_name, r.activity_name, r.previous_total,
                    r.points_awarded, r.new_total, r.scan_position
               FROM unnest($1::TEXT[], $2::TEXT[], $3::TEXT[], $4::BIGINT[])
                        WITH ORDINALITY AS b (code, source, id, tapped_ms, n)
              CROSS JOIN LATERAL record_scan(b.code, $5, b.source::point_source, b.id::UUID,
                                             from_epoch_ms(b.tapped_ms), NULL) r
              ORDER BY b.n",
        )
        .bind(&codes)
        .bind(&sources)
        .bind(&ids)
        .bind(&tapped)
        .bind(user.id)
        .fetch_all(&state.db)
        .await;
        match result {
            Err(e) if attempt < ATTEMPTS && deadlocked(&e) => {
                tracing::warn!(
                    attempt,
                    "scan batch cancelled by a deadlock; running it again"
                );
                attempt += 1;
            }
            other => break other?,
        }
    };
    // `record_scan` answers every call with exactly one row.
    if rows.len() != batch.scans.len() {
        return Err(ApiError::Internal(anyhow::anyhow!(
            "record_scan answered {} rows for {} scans",
            rows.len(),
            batch.scans.len()
        )));
    }

    let results = batch
        .scans
        .iter()
        .zip(&rows)
        .map(|(scan, row)| {
            Ok(ScanResult {
                client_scan_id: scan.client_scan_id,
                status: ScanStatus::from_sql(row.get("status"))?,
                participant_name: row.get("participant_name"),
                activity_name: row.get("activity_name"),
                previous_total: row.get("previous_total"),
                points_awarded: row.get("points_awarded"),
                new_total: row.get("new_total"),
                position: row.get("scan_position"),
            })
        })
        .collect::<ApiResult<Vec<_>>>()?;

    Ok(Msgpack(ScanBatchResponse {
        results,
        current: load_current(&state.db).await?,
        server_time_ms: now_ms(),
    }))
}

/// Whether PostgreSQL cancelled the statement to end a deadlock.
/// SQLSTATE 40P01 -> true
fn deadlocked(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(db) if db.code().as_deref() == Some("40P01"))
}
