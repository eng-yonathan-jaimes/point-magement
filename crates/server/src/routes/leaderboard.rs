//! The public leaderboard. No login: anyone with the link can see it, which
//! is why it shows only number, first name and last initial [decision 12].

use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use pm_core::wire::{LeaderRow, Leaderboard};
use serde::Deserialize;
use sqlx::Row;

use super::input::optional_text;
use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::middleware::not_modified;
use crate::msgpack::Msgpack;

const DEFAULT_ROWS: i64 = 100;
const MAX_ROWS: i64 = 1_000;

#[derive(Debug, Deserialize)]
pub struct LeaderboardQuery {
    limit: Option<i64>,
    /// A participant number, or part of a first name.
    search: Option<String>,
}

/// Returns the leaderboard.
/// GET /v1/leaderboard -> Leaderboard { rows: [Ana P. 120, ..] } or 304
pub async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<LeaderboardQuery>,
) -> ApiResult<Response> {
    let limit = q.limit.unwrap_or(DEFAULT_ROWS).clamp(1, MAX_ROWS);
    let search = optional_text(q.search.as_deref());

    // Changes whenever any score or any participant changes.
    let version = sqlx::query(
        "SELECT COALESCE((SELECT epoch_ms(MAX(updated_at)) FROM participant_score), 0)
              + COALESCE((SELECT epoch_ms(MAX(updated_at)) FROM participant), 0) AS v,
                (SELECT COUNT(*) FROM participant WHERE is_active)::INT AS n",
    )
    .fetch_one(&state.db)
    .await?;
    let (v, participants): (i64, i32) = (version.get("v"), version.get("n"));

    let tag = format!(
        "\"lb-{v}-{participants}-{limit}-{}\"",
        pm_core::ids::to_hex(search.as_deref().unwrap_or_default().as_bytes())
    );
    let etag_value = HeaderValue::from_str(&tag).map_err(|e| ApiError::Internal(e.into()))?;
    if let Some(unchanged) = not_modified(&headers, &etag_value) {
        return Ok(unchanged);
    }

    let rows = sqlx::query(
        "SELECT rank::INT AS rank, participant_number, display_name, total, points_won, points_lost
           FROM v_leaderboard
          WHERE $1::TEXT IS NULL
             OR participant_number::TEXT = $1
             OR display_name ILIKE '%' || $1 || '%'
          ORDER BY rank, participant_number
          LIMIT $2",
    )
    .bind(&search)
    .bind(limit)
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| LeaderRow {
        rank: r.get("rank"),
        number: r.get("participant_number"),
        name: r.get("display_name"),
        total: r.get("total"),
        won: r.get("points_won"),
        lost: r.get("points_lost"),
    })
    .collect();

    Ok((
        [(header::ETAG, etag_value)],
        Msgpack(Leaderboard { rows, participants }),
    )
        .into_response())
}
