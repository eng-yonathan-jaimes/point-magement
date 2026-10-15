//! Staff and admin accounts, their permissions and assigned teams. Admins
//! only.

use axum::extract::{Path, State};
use pm_core::wire::{Role, Saved, User, UserInput};
use sqlx::{Postgres, Row, Transaction};

use crate::AppState;
use crate::auth::{self, AuthUser, hash_secret, permissions_from_sql, role_from_sql, role_sql};
use crate::error::{ApiError, ApiResult};
use crate::msgpack::Msgpack;

/// Lists all users.
/// GET /v1/users -> [User { username: "ana", .. }]
pub async fn list(State(state): State<AppState>, user: AuthUser) -> ApiResult<Msgpack<Vec<User>>> {
    user.require_admin()?;
    let rows = sqlx::query(
        "SELECT u.id, u.username, u.first_name, u.last_name, u.role::TEXT AS role, u.is_active,
                u.access_code_hash IS NOT NULL AS has_access_code,
                ARRAY(SELECT up.permission::TEXT FROM user_permission up
                       WHERE up.user_id = u.id ORDER BY 1) AS permissions,
                ARRAY(SELECT st.team_id FROM staff_team st
                       WHERE st.user_id = u.id ORDER BY 1) AS team_ids
           FROM app_user u ORDER BY u.first_name, u.last_name",
    )
    .fetch_all(&state.db)
    .await?;

    rows.into_iter()
        .map(|r| {
            Ok(User {
                id: r.get("id"),
                username: r.get("username"),
                first_name: r.get("first_name"),
                last_name: r.get("last_name"),
                role: role_from_sql(r.get("role"))?,
                active: r.get("is_active"),
                permissions: permissions_from_sql(&r.get::<Vec<String>, _>("permissions"))?,
                has_access_code: r.get("has_access_code"),
                team_ids: r.get("team_ids"),
            })
        })
        .collect::<ApiResult<Vec<_>>>()
        .map(Msgpack)
}

/// Creates a user.
/// { username: "ana", password: "..." } -> Saved { id: 3 }
pub async fn create(
    State(state): State<AppState>,
    user: AuthUser,
    Msgpack(input): Msgpack<UserInput>,
) -> ApiResult<Msgpack<Saved>> {
    user.require_admin()?;
    let clean = check(&input)?;
    let password = input
        .password
        .clone()
        .ok_or_else(|| ApiError::BadRequest("La contraseña es obligatoria".to_owned()))?;
    pm_core::secret::check_password(&password)?;
    let password_hash = hash_secret(password).await?;
    let code_hash = match input.access_code.clone() {
        Some(code) => {
            pm_core::secret::check_access_code(&code)?;
            Some(hash_secret(code).await?)
        }
        None => None,
    };

    let mut tx = state.db.begin().await?;
    let id: i32 = sqlx::query_scalar(
        "INSERT INTO app_user (username, first_name, last_name, role, is_active,
                               password_hash, access_code_hash)
         VALUES ($1, $2, $3, $4::user_role, $5, $6, $7) RETURNING id",
    )
    .bind(&clean.username)
    .bind(&clean.first_name)
    .bind(&clean.last_name)
    .bind(role_sql(input.role))
    .bind(input.active)
    .bind(password_hash)
    .bind(code_hash)
    .fetch_one(&mut *tx)
    .await?;

    write_grants(&mut tx, id, &input).await?;
    audit(&mut tx, user.id, "create_user", id).await?;
    tx.commit().await?;
    Ok(Msgpack(Saved { id }))
}

/// Updates a user.
/// POST /v1/users/3 { access_code: "1234" } -> Saved { id: 3 }
pub async fn update(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
    Msgpack(input): Msgpack<UserInput>,
) -> ApiResult<Msgpack<Saved>> {
    user.require_admin()?;
    let clean = check(&input)?;

    if id == user.id && (input.role != Role::Admin || !input.active) {
        return Err(ApiError::Conflict(
            "No puede quitarse su propio acceso de administrador".to_owned(),
        ));
    }

    let password_hash = match input.password.clone() {
        Some(p) => {
            pm_core::secret::check_password(&p)?;
            Some(hash_secret(p).await?)
        }
        None => None,
    };
    let code_hash = match input.access_code.clone() {
        Some(c) => {
            pm_core::secret::check_access_code(&c)?;
            Some(hash_secret(c).await?)
        }
        None => None,
    };

    let mut tx = state.db.begin().await?;
    let done = sqlx::query(
        "UPDATE app_user SET username = $2, first_name = $3, last_name = $4,
                role = $5::user_role, is_active = $6,
                password_hash = COALESCE($7, password_hash),
                access_code_hash = COALESCE($8, access_code_hash)
          WHERE id = $1",
    )
    .bind(id)
    .bind(&clean.username)
    .bind(&clean.first_name)
    .bind(&clean.last_name)
    .bind(role_sql(input.role))
    .bind(input.active)
    .bind(&password_hash)
    .bind(code_hash)
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }

    write_grants(&mut tx, id, &input).await?;
    audit(&mut tx, user.id, "update_user", id).await?;
    tx.commit().await?;

    // A new password or a deactivation logs the person out everywhere,
    // including a phone that may have been lost.
    if password_hash.is_some() || !input.active {
        auth::revoke_all(&state.db, id).await?;
    }
    Ok(Msgpack(Saved { id }))
}

struct Clean {
    username: String,
    first_name: String,
    last_name: String,
}

/// Validates user input.
/// { username: " Ana " } -> Clean { username: "ana", .. }
fn check(input: &UserInput) -> ApiResult<Clean> {
    // Usernames are case-insensitive: stored lowercase.
    let username = input.username.trim().to_lowercase();
    let valid = (3..=60).contains(&username.len())
        && username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !valid {
        return Err(ApiError::BadRequest(
            "El usuario debe tener de 3 a 60 letras, números, puntos o guiones, sin espacios"
                .to_owned(),
        ));
    }
    let first_name = input.first_name.trim().to_owned();
    let last_name = input.last_name.trim().to_owned();
    if first_name.is_empty() || last_name.is_empty() {
        return Err(ApiError::BadRequest(
            "El nombre y el apellido son obligatorios".to_owned(),
        ));
    }
    Ok(Clean {
        username,
        first_name,
        last_name,
    })
}

/// Replaces user grants.
/// (user 3, [Scan], [team 2]) -> grants rows replaced
async fn write_grants(
    tx: &mut Transaction<'static, Postgres>,
    user_id: i32,
    input: &UserInput,
) -> ApiResult<()> {
    sqlx::query("DELETE FROM user_permission WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM staff_team WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
    if input.role == Role::Admin {
        return Ok(());
    }

    let mut permissions: Vec<&str> = input.permissions.iter().map(|p| p.as_sql()).collect();
    permissions.sort_unstable();
    permissions.dedup();
    sqlx::query(
        "INSERT INTO user_permission (user_id, permission)
         SELECT $1, p::permission FROM unnest($2::TEXT[]) AS p",
    )
    .bind(user_id)
    .bind(&permissions)
    .execute(&mut **tx)
    .await?;

    let mut teams = input.team_ids.clone();
    teams.sort_unstable();
    teams.dedup();
    sqlx::query(
        "INSERT INTO staff_team (user_id, team_id) SELECT $1, t FROM unnest($2::INT[]) AS t",
    )
    .bind(user_id)
    .bind(&teams)
    .execute(&mut **tx)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_foreign_key_violation() => {
            ApiError::BadRequest("Alguno de los equipos no existe".to_owned())
        }
        _ => e.into(),
    })?;
    Ok(())
}

/// Writes audit entry.
/// (admin 1, "update", user 3) -> audit_log row
async fn audit(
    tx: &mut Transaction<'static, Postgres>,
    by: i32,
    action: &str,
    target: i32,
) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO audit_log (user_id, action, entity, entity_id) VALUES ($1, $2, 'user', $3)",
    )
    .bind(by)
    .bind(action)
    .bind(target.to_string())
    .execute(&mut **tx)
    .await?;
    Ok(())
}
