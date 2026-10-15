//! Login, the current user, and logout.

use axum::extract::State;
use pm_core::wire::{LoginRequest, LoginResponse, Me};
use sqlx::Row;

use crate::AppState;
use crate::auth::{self, AuthUser};
use crate::error::{ApiError, ApiResult};
use crate::middleware::now_ms;
use crate::msgpack::Msgpack;

/// Logs a user in.
/// ("ana", "secret") -> LoginResponse { token: "q8Z...", .. }
pub async fn login(
    State(state): State<AppState>,
    Msgpack(req): Msgpack<LoginRequest>,
) -> ApiResult<Msgpack<LoginResponse>> {
    let row = sqlx::query(
        "SELECT id, password_hash FROM app_user WHERE lower(username) = lower($1) AND is_active",
    )
    .bind(req.username.trim())
    .fetch_optional(&state.db)
    .await?;

    let (user_id, stored) = match row {
        Some(r) => (
            Some(r.get::<i32, _>("id")),
            Some(r.get::<String, _>("password_hash")),
        ),
        None => (None, None),
    };

    // Always runs the full hash check, even for an unknown user.
    if !auth::verify_secret(req.password, stored).await {
        return Err(ApiError::BadLogin);
    }
    let user_id = user_id.ok_or(ApiError::BadLogin)?;

    let token = auth::new_token()?;
    let label = req.device_label.trim();
    sqlx::query(
        "INSERT INTO session (token_hash, user_id, device_label, expires_at)
         VALUES ($1, $2, $3, now() + make_interval(days => $4))",
    )
    .bind(auth::token_hash(&token))
    .bind(user_id)
    .bind((!label.is_empty()).then(|| label.chars().take(100).collect::<String>()))
    .bind(state.session_days)
    .execute(&state.db)
    .await?;

    Ok(Msgpack(LoginResponse {
        token,
        me: auth::load_me(&state.db, user_id).await?,
        server_time_ms: now_ms(),
    }))
}

/// Returns current user.
/// GET /v1/auth/me -> Me { username: "ana", .. }
pub async fn me(State(state): State<AppState>, user: AuthUser) -> ApiResult<Msgpack<Me>> {
    Ok(Msgpack(auth::load_me(&state.db, user.id).await?))
}

/// Logs the user out.
/// POST /v1/auth/logout -> token revoked
pub async fn logout(State(state): State<AppState>, user: AuthUser) -> ApiResult<Msgpack<()>> {
    sqlx::query("UPDATE session SET revoked_at = now() WHERE id = $1")
        .bind(user.session_id)
        .execute(&state.db)
        .await?;
    Ok(Msgpack(()))
}
