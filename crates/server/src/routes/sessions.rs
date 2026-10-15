//! Where each user is logged in, and logging a device out from afar: a lost
//! or handed-back phone is cut off at once [plan 4.16]. The phone learns on
//! its next request, a few seconds later, and returns to its login screen.

use axum::extract::{Path, State};
use pm_core::wire::{Saved, SessionInfo};
use sqlx::Row;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::msgpack::Msgpack;

/// Lists the devices where a user is logged in, most recently used first.
/// GET /v1/users/3/sessions -> [SessionInfo { device: "motorola edge 40 neo", .. }]
pub async fn list(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
) -> ApiResult<Msgpack<Vec<SessionInfo>>> {
    user.require_admin()?;
    let rows = sqlx::query(
        "SELECT id, COALESCE(device_label, '') AS device,
                epoch_ms(created_at) AS created_ms, epoch_ms(last_seen_at) AS last_seen_ms
           FROM session
          WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > now()
          ORDER BY last_seen_at DESC",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;

    Ok(Msgpack(
        rows.into_iter()
            .map(|r| SessionInfo {
                id: r.get("id"),
                device: r.get("device"),
                created_ms: r.get("created_ms"),
                last_seen_ms: r.get("last_seen_ms"),
                current: r.get::<i64, _>("id") == user.session_id,
            })
            .collect(),
    ))
}

/// Logs one device out. Repeating it changes nothing.
/// POST /v1/sessions/42/revoke -> Saved { id: 3 } (the user it belonged to)
pub async fn revoke(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Msgpack<Saved>> {
    user.require_admin()?;
    let mut tx = state.db.begin().await?;
    let row = sqlx::query(
        "UPDATE session SET revoked_at = COALESCE(revoked_at, now())
          WHERE id = $1
      RETURNING user_id, COALESCE(device_label, '') AS device",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    let owner: i32 = row.get("user_id");

    sqlx::query(
        "INSERT INTO audit_log (user_id, action, entity, entity_id, detail)
         VALUES ($1, 'revoke_session', 'user', $2, jsonb_build_object('device', $3::TEXT))",
    )
    .bind(user.id)
    .bind(owner.to_string())
    .bind(row.get::<String, _>("device"))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(Msgpack(Saved { id: owner }))
}
