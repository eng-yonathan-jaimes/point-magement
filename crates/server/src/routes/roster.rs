//! The name list phones cache, so a scan shows who was tapped even with no
//! signal. The first call sends everyone; later calls send what changed.
//!
//! "Changed since version X" is judged by each row's `updated_at`, and a
//! timestamp is taken when a row is written, not when its transaction
//! commits. An edit that commits late can therefore carry an earlier time
//! than one a phone has already seen. If the version handed back were the
//! newest `updated_at`, a strict "after X" would skip that edit for good.
//!
//! So the version handed back is the server's clock minus [`OVERLAP_MS`].
//! Any edit still uncommitted at that moment was stamped after it, as long
//! as its transaction lasts under a minute, which participant edits and even
//! a large import do. The cost is that rows changed in the minute before a
//! sync come again next time; the phone simply stores them again. A quiet
//! period sends nothing.

/// How long a write may take to commit and still reach every phone.
pub const OVERLAP_MS: i64 = 60_000;

use axum::extract::{Query, State};
use pm_core::ids::from_hex16;
use pm_core::wire::{RosterEntry, RosterResponse};
use serde::Deserialize;
use sqlx::Row;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::msgpack::Msgpack;

#[derive(Debug, Deserialize)]
pub struct RosterQuery {
    /// The `version` from the phone's last copy; absent for a full download.
    since: Option<i64>,
}

/// Sends roster changes.
/// GET /v1/roster?since=40 -> RosterResponse { version: 42, .. }
pub async fn roster(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<RosterQuery>,
) -> ApiResult<Msgpack<RosterResponse>> {
    let since = q.since.unwrap_or(-1);

    // Taken before reading, so anything the read below cannot see yet is
    // stamped after this cut and comes with the next sync.
    let now: i64 = sqlx::query_scalar("SELECT epoch_ms(clock_timestamp())")
        .fetch_one(&state.db)
        .await?;
    let version = since.max(now - OVERLAP_MS);

    let rows = sqlx::query(
        // Deleted participants go out as inactive, so a phone's copy stops
        // answering to their number (migrations/0011). A full download has
        // nothing old to correct and skips them.
        "SELECT code, participant_number, name, is_active
           FROM (SELECT code, participant_number, full_name(first_name, last_name) AS name,
                        is_active, updated_at AS changed_at
                   FROM participant
                  WHERE $1 < 0 OR updated_at > from_epoch_ms($1)
                 UNION ALL
                 SELECT code, participant_number, name, FALSE, removed_at
                   FROM participant_removed
                  WHERE $1 >= 0 AND removed_at > from_epoch_ms($1)
                    AND code NOT IN (SELECT code FROM participant)) x
          ORDER BY changed_at",
    )
    .bind(since)
    .fetch_all(&state.db)
    .await?;

    let mut entries = Vec::with_capacity(rows.len());
    for r in rows {
        entries.push(RosterEntry {
            code: from_hex16(r.get("code"))?,
            number: r.get("participant_number"),
            name: r.get("name"),
            active: r.get("is_active"),
        });
    }

    Ok(Msgpack(RosterResponse { version, entries }))
}
