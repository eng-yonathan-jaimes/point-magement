//! Error type for handlers.
//!
//! Errors reach the client as MessagePack [`ErrorBody`], matching the
//! encoding of everything else, so a client never has to guess whether a
//! response is msgpack or JSON based on the status code.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use pm_core::wire::{self, ErrorBody};

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{0}")]
    BadRequest(String),

    #[error("batch of {got} events exceeds the limit of {max}")]
    BatchTooLarge { got: usize, max: usize },

    #[error("device {0} is not registered or has been revoked")]
    DeviceNotAllowed(String),

    #[error("protocol version {got} is not supported; server speaks {want}")]
    ProtocolMismatch { got: String, want: &'static str },

    /// Anything unexpected. The detail is logged, never returned.
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl ApiError {
    fn parts(&self) -> (StatusCode, &'static str) {
        match self {
            Self::BadRequest(_) => (StatusCode::BAD_REQUEST, "bad_request"),
            Self::BatchTooLarge { .. } => (StatusCode::PAYLOAD_TOO_LARGE, "batch_too_large"),
            Self::DeviceNotAllowed(_) => (StatusCode::FORBIDDEN, "device_not_allowed"),
            Self::ProtocolMismatch { .. } => (StatusCode::UPGRADE_REQUIRED, "protocol_mismatch"),
            Self::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        }
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        Self::Internal(anyhow::Error::new(e).context("database"))
    }
}

impl From<pm_core::Error> for ApiError {
    fn from(e: pm_core::Error) -> Self {
        match e {
            pm_core::Error::Decode { .. } => Self::BadRequest(e.to_string()),
            other => Self::Internal(anyhow::Error::new(other)),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = self.parts();

        // Internal detail stays in the log. Anything else is safe to echo,
        // since the client needs it to fix the request.
        let message = if status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!(error = ?self, "request failed");
            "internal error".to_owned()
        } else {
            tracing::warn!(error = %self, "request rejected");
            self.to_string()
        };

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
