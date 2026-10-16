//! Error type for handlers.
//!
//! Errors reach the client as a MessagePack [`ErrorBody`], the same encoding
//! as every other response. `code` is a stable token for the client to
//! branch on; `message` is Spanish text that is safe to show staff.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use pm_core::wire::{self, ErrorBody};

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    /// The request itself is wrong. The message is shown to the user.
    #[error("{0}")]
    BadRequest(String),

    #[error("not logged in")]
    Unauthorized,

    #[error("wrong username or password")]
    BadLogin,

    #[error("missing permission")]
    Forbidden,

    #[error("not found")]
    NotFound,

    /// Clashes with existing data. The message is shown to the user.
    #[error("{0}")]
    Conflict(String),

    #[error("protocol version {got} is not supported; server speaks {want}")]
    ProtocolMismatch { got: String, want: u16 },

    /// Anything unexpected. The detail is logged, never returned.
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl ApiError {
    /// For a write that names another row by id: that row not existing
    /// becomes a 400 with `what`; any other database error converts as
    /// usual. Each caller names the row, so the message fits the form.
    /// (foreign key violation, "La etapa no existe") -> BadRequest("La etapa no existe")
    pub fn missing_reference(what: &'static str) -> impl FnOnce(sqlx::Error) -> Self {
        move |e| match &e {
            sqlx::Error::Database(db) if db.is_foreign_key_violation() => {
                Self::BadRequest(what.to_owned())
            }
            _ => e.into(),
        }
    }

    /// Splits error parts.
    /// ApiError::NotFound -> (404, "not_found", "No encontrado")
    fn parts(&self) -> (StatusCode, &'static str, String) {
        match self {
            Self::BadRequest(detail) => (StatusCode::BAD_REQUEST, "bad_request", detail.clone()),
            Self::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Inicie sesión de nuevo".to_owned(),
            ),
            Self::BadLogin => (
                StatusCode::UNAUTHORIZED,
                "bad_login",
                "Usuario o contraseña incorrectos".to_owned(),
            ),
            Self::Forbidden => (
                StatusCode::FORBIDDEN,
                "forbidden",
                "No tiene permiso para esta acción".to_owned(),
            ),
            Self::NotFound => (
                StatusCode::NOT_FOUND,
                "not_found",
                "No se encontró".to_owned(),
            ),
            Self::Conflict(detail) => (StatusCode::CONFLICT, "conflict", detail.clone()),
            Self::ProtocolMismatch { .. } => (
                StatusCode::UPGRADE_REQUIRED,
                "protocol_mismatch",
                "Actualice la aplicación".to_owned(),
            ),
            Self::Internal(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "Error interno del servidor".to_owned(),
            ),
        }
    }
}

impl From<sqlx::Error> for ApiError {
    /// Converts database error.
    /// sqlx unique violation -> ApiError::Conflict
    fn from(e: sqlx::Error) -> Self {
        if let sqlx::Error::Database(db) = &e {
            // Unique violations are user mistakes, not server faults. Name
            // the clash in Spanish by the constraint that caught it.
            if db.is_unique_violation() {
                let what = match db.constraint().unwrap_or_default() {
                    c if c.contains("participant_number") => "Ese número de participante ya existe",
                    c if c.contains("username") => "Ese nombre de usuario ya existe",
                    c if c.contains("team_key") => "Ese equipo ya existe",
                    _ => "Ya existe un registro igual",
                };
                return Self::Conflict(what.to_owned());
            }
            if db.is_check_violation() {
                return Self::BadRequest("Algún valor no es válido".to_owned());
            }
        }
        Self::Internal(anyhow::Error::new(e).context("database"))
    }
}

impl From<pm_core::Error> for ApiError {
    /// Converts core error.
    /// Error::Invalid("...") -> ApiError::BadRequest
    fn from(e: pm_core::Error) -> Self {
        match e {
            pm_core::Error::Decode { .. } => {
                Self::BadRequest("No se pudo leer la solicitud".to_owned())
            }
            pm_core::Error::Invalid(msg) => Self::BadRequest(msg),
            pm_core::Error::Chip(_) => Self::BadRequest("Chip o código QR no válido".to_owned()),
            other => Self::Internal(anyhow::Error::new(other)),
        }
    }
}

impl IntoResponse for ApiError {
    /// Builds error response.
    /// ApiError::NotFound -> 404 + ErrorBody
    fn into_response(self) -> Response {
        let (status, code, message) = self.parts();

        if status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!(error = ?self, "request failed");
        } else {
            tracing::debug!(error = %self, "request rejected");
        }

        let body = ErrorBody {
            code: code.to_owned(),
            message,
        };

        match wire::encode("ErrorBody", &body) {
            Ok(bytes) => (
                status,
                [(axum::http::header::CONTENT_TYPE, wire::CONTENT_TYPE)],
                bytes,
            )
                .into_response(),
            Err(e) => {
                tracing::error!(error = ?e, "could not encode error body");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }
    }
}

pub type ApiResult<T> = Result<T, ApiError>;
