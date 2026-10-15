//! Churches, which participants and staff belong to.

use axum::extract::{Path, State};
use pm_core::wire::{Church, ChurchInput, Permission, Saved};
use sqlx::Row;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::msgpack::Msgpack;

/// Lists all churches.
/// GET /v1/churches -> [Church { name: "Central" }, ..]
pub async fn list(
    State(state): State<AppState>,
    _user: AuthUser,
) -> ApiResult<Msgpack<Vec<Church>>> {
    let rows = sqlx::query("SELECT id, name, address FROM church ORDER BY name")
        .fetch_all(&state.db)
        .await?;
    Ok(Msgpack(
        rows.into_iter()
            .map(|r| Church {
                id: r.get("id"),
                name: r.get("name"),
                address: r.get("address"),
            })
            .collect(),
    ))
}

/// Creates a church.
/// { name: "Central" } -> Saved { id: 5 }
pub async fn create(
    State(state): State<AppState>,
    user: AuthUser,
    Msgpack(input): Msgpack<ChurchInput>,
) -> ApiResult<Msgpack<Saved>> {
    user.require(Permission::RegisterParticipants)?;
    let (name, address) = clean(&input)?;
    let id: i32 =
        sqlx::query_scalar("INSERT INTO church (name, address) VALUES ($1, $2) RETURNING id")
            .bind(name)
            .bind(address)
            .fetch_one(&state.db)
            .await?;
    Ok(Msgpack(Saved { id }))
}

/// Updates a church.
/// POST /v1/churches/5 { name: "North" } -> Saved { id: 5 }
pub async fn update(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
    Msgpack(input): Msgpack<ChurchInput>,
) -> ApiResult<Msgpack<Saved>> {
    user.require(Permission::RegisterParticipants)?;
    let (name, address) = clean(&input)?;
    let done = sqlx::query("UPDATE church SET name = $2, address = $3 WHERE id = $1")
        .bind(id)
        .bind(name)
        .bind(address)
        .execute(&state.db)
        .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(Msgpack(Saved { id }))
}

/// Cleans church input.
/// ("  Central ", Some("")) -> ("Central", None)
fn clean(input: &ChurchInput) -> ApiResult<(String, Option<String>)> {
    let name = input.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 150 {
        return Err(ApiError::BadRequest(
            "El nombre de la iglesia es obligatorio (hasta 150 caracteres)".to_owned(),
        ));
    }
    let address = input
        .address
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(str::to_owned);
    Ok((name, address))
}
