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

/// Records scan batch.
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

    let mut results = Vec::with_capacity(batch.scans.len());
    for scan in &batch.scans {
        let row = sqlx::query(
            "SELECT status, participant_name, activity_name, previous_total, points_awarded,
                    new_total, scan_position
               FROM record_scan($1, $2, $3::point_source, $4::uuid, from_epoch_ms($5), NULL)",
        )
        .bind(to_hex(&scan.code))
        .bind(user.id)
        .bind(scan.source.as_sql())
        .bind(to_uuid_text(&scan.client_scan_id))
        .bind(scan.tapped_at_ms)
        .fetch_one(&state.db)
        .await?;

        results.push(ScanResult {
            client_scan_id: scan.client_scan_id,
            status: ScanStatus::from_sql(row.get("status"))?,
            participant_name: row.get("participant_name"),
            activity_name: row.get("activity_name"),
            previous_total: row.get("previous_total"),
            points_awarded: row.get("points_awarded"),
            new_total: row.get("new_total"),
            position: row.get("scan_position"),
        });
    }

    Ok(Msgpack(ScanBatchResponse {
        results,
        current: load_current(&state.db).await?,
        server_time_ms: now_ms(),
    }))
}
