//! Sessions and permissions.
//!
//! A login returns a random bearer token. The server stores only its SHA-256
//! hash in `session`, so a leaked database backup does not hand out logins.
//! Sessions can be revoked, which is how a lost phone is cut off, and are
//! revoked automatically when a user's password changes or the user is
//! deactivated.

use axum::extract::{FromRequestParts, OptionalFromRequestParts};
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use pm_core::wire::{Me, Permission, Role};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};

use crate::AppState;
use crate::error::{ApiError, ApiResult};

/// Mints bearer token.
/// () -> "q8Zr...X1" (base64url)
pub fn new_token() -> ApiResult<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|e| ApiError::Internal(anyhow::anyhow!("no randomness: {e}")))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// Hashes bearer token.
/// "q8Zr...X1" -> [32 bytes SHA-256]
#[must_use]
pub fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// The logged-in user making a request.
#[derive(Clone, Debug)]
pub struct AuthUser {
    pub id: i32,
    pub session_id: i64,
    pub role: Role,
    pub permissions: Vec<Permission>,
}

impl AuthUser {
    /// Checks admin role.
    /// AuthUser { role: Admin } -> true
    #[must_use]
    pub fn is_admin(&self) -> bool {
        self.role == Role::Admin
    }

    /// Requires a permission.
    /// (staff without Scan, Scan) -> Err(Forbidden)
    pub fn require(&self, permission: Permission) -> ApiResult<()> {
        if self.is_admin() || self.permissions.contains(&permission) {
            Ok(())
        } else {
            Err(ApiError::Forbidden)
        }
    }

    /// Requires admin role.
    /// staff user -> Err(Forbidden)
    pub fn require_admin(&self) -> ApiResult<()> {
        if self.is_admin() {
            Ok(())
        } else {
            Err(ApiError::Forbidden)
        }
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    /// Authenticates the request.
    /// "Authorization: Bearer q8Z..." -> AuthUser { id: 3, .. }
    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .ok_or(ApiError::Unauthorized)?;

        // One round trip: validate the session and note that it was used.
        // Noting it is a write, which every read would otherwise wait on;
        // once a minute is plenty for "last used".
        let row = sqlx::query(
            "WITH found AS (
                 SELECT s.id, s.user_id, s.last_seen_at, u.role::TEXT AS role,
                        ARRAY(SELECT up.permission::TEXT FROM user_permission up
                               WHERE up.user_id = u.id ORDER BY 1) AS permissions
                   FROM session s
                   JOIN app_user u ON u.id = s.user_id
                  WHERE s.token_hash = $1
                    AND s.revoked_at IS NULL
                    AND s.expires_at > now()
                    AND u.is_active
             ), touched AS (
                 UPDATE session SET last_seen_at = now()
                  WHERE id IN (SELECT id FROM found
                                WHERE last_seen_at < now() - INTERVAL '1 minute')
             )
             SELECT id AS session_id, user_id, role, permissions FROM found",
        )
        .bind(token_hash(token))
        .fetch_optional(&state.db)
        .await?
        .ok_or(ApiError::Unauthorized)?;

        Ok(Self {
            id: row.get("user_id"),
            session_id: row.get("session_id"),
            role: role_from_sql(row.get("role"))?,
            permissions: permissions_from_sql(&row.get::<Vec<String>, _>("permissions"))?,
        })
    }
}

/// For endpoints open to everyone that give more after a login: no
/// `Authorization` header is `None`, but a bad or expired token is still
/// refused, so a client learns its session is gone.
impl OptionalFromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    /// Authenticates when present.
    /// no header -> None, bad token -> Err
    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Option<Self>, Self::Rejection> {
        if parts.headers.contains_key(AUTHORIZATION) {
            <Self as FromRequestParts<AppState>>::from_request_parts(parts, state)
                .await
                .map(Some)
        } else {
            Ok(None)
        }
    }
}

/// Parses role text.
/// "admin" -> Role::Admin
pub fn role_from_sql(text: &str) -> ApiResult<Role> {
    match text {
        "admin" => Ok(Role::Admin),
        "staff" => Ok(Role::Staff),
        other => Err(ApiError::Internal(anyhow::anyhow!(
            "unknown role {other:?}"
        ))),
    }
}

/// Names SQL role.
/// Role::Staff -> "staff"
#[must_use]
pub fn role_sql(role: Role) -> &'static str {
    match role {
        Role::Admin => "admin",
        Role::Staff => "staff",
    }
}

/// Parses permission list.
/// `["scan", "manual_points"]` -> `[Scan, ManualPoints]`
pub fn permissions_from_sql(texts: &[String]) -> ApiResult<Vec<Permission>> {
    texts
        .iter()
        .map(|t| Permission::from_sql(t).map_err(ApiError::from))
        .collect()
}

/// Loads user profile.
/// user 3 -> Me { username: "ana", .. }
pub async fn load_me(db: &PgPool, user_id: i32) -> ApiResult<Me> {
    let row = sqlx::query(
        "SELECT u.id, full_name(u.first_name, u.last_name) AS display_name,
                u.role::TEXT AS role, u.access_code_hash,
                ARRAY(SELECT up.permission::TEXT FROM user_permission up
                       WHERE up.user_id = u.id ORDER BY 1) AS permissions
           FROM app_user u WHERE u.id = $1",
    )
    .bind(user_id)
    .fetch_optional(db)
    .await?
    .ok_or(ApiError::NotFound)?;

    let role = role_from_sql(row.get("role"))?;
    Ok(Me {
        id: row.get("id"),
        display_name: row.get("display_name"),
        role,
        // Admins may do everything; listing permissions would suggest limits.
        permissions: if role == Role::Admin {
            Vec::new()
        } else {
            permissions_from_sql(&row.get::<Vec<String>, _>("permissions"))?
        },
        access_code_hash: row.get("access_code_hash"),
    })
}

/// Revokes all sessions.
/// user 3 (2 sessions) -> 0 sessions
pub async fn revoke_all(db: &PgPool, user_id: i32) -> ApiResult<()> {
    sqlx::query("UPDATE session SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL")
        .bind(user_id)
        .execute(db)
        .await?;
    Ok(())
}

/// Verifies secret slowly.
/// ("1234", Some("$argon2id$...")) -> true
pub async fn verify_secret(secret: String, stored: Option<String>) -> bool {
    tokio::task::spawn_blocking(move || {
        if let Some(hash) = stored {
            pm_core::secret::verify(&secret, &hash)
        } else {
            // Do the same work for an unknown user, so response time does
            // not reveal which usernames exist.
            let _ = pm_core::secret::verify(&secret, &DUMMY_HASH);
            false
        }
    })
    .await
    .unwrap_or(false)
}

/// Hashes secret slowly.
/// "1234" -> "$argon2id$v=19$..."
pub async fn hash_secret(secret: String) -> ApiResult<String> {
    tokio::task::spawn_blocking(move || pm_core::secret::hash(&secret))
        .await
        .map_err(|e| ApiError::Internal(anyhow::anyhow!("hashing task failed: {e}")))?
        .map_err(ApiError::from)
}

/// A real Argon2id hash of a random string nobody knows, made once. It has
/// to be a genuine hash: a malformed one would fail instantly and the
/// timing would give away which usernames exist.
static DUMMY_HASH: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    let mut seed = [0u8; 16];
    let _ = getrandom::fill(&mut seed);
    pm_core::secret::hash(&pm_core::ids::to_hex(&seed)).unwrap_or_default()
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_long_and_distinct() {
        let a = new_token().unwrap();
        assert!(a.len() >= 43);
        assert_ne!(a, new_token().unwrap());
    }

    #[test]
    fn the_stored_hash_is_not_the_token() {
        let t = new_token().unwrap();
        assert_eq!(token_hash(&t).len(), 32);
        assert_ne!(token_hash(&t), t.as_bytes());
    }

    #[test]
    fn permissions_need_the_grant_unless_admin() {
        let staff = AuthUser {
            id: 1,
            session_id: 1,
            role: Role::Staff,
            permissions: vec![Permission::Scan],
        };
        assert!(staff.require(Permission::Scan).is_ok());
        assert!(staff.require(Permission::ManageSchedule).is_err());
        assert!(staff.require_admin().is_err());

        let admin = AuthUser {
            role: Role::Admin,
            permissions: vec![],
            ..staff
        };
        assert!(admin.require(Permission::ManageSchedule).is_ok());
    }
}
