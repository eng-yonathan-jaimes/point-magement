//! MessagePack extractor and response wrapper.
//!
//! Plays the role `axum::Json` does, over `application/msgpack`. Having it as
//! a real extractor keeps handler signatures honest and puts decode failures
//! on one code path.

use axum::body::Bytes;
use axum::extract::{FromRequest, Request};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::ApiError;

/// Request body decoded from MessagePack, or a response encoded to it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Msgpack<T>(pub T);

impl<S, T> FromRequest<S> for Msgpack<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    /// Decodes request body.
    /// [MessagePack bytes] -> MsgPack(ScanBatch)
    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        // Accept a missing content type. Some mobile HTTP stacks drop it on
        // retry, and rejecting those costs us a sync round for no gain: the
        // decode below is the real check.
        if let Some(ct) = req.headers().get(header::CONTENT_TYPE) {
            let ct = ct.to_str().unwrap_or_default();
            let base = ct.split(';').next().unwrap_or_default().trim();
            if !base.eq_ignore_ascii_case(pm_core::wire::CONTENT_TYPE) {
                return Err(ApiError::BadRequest(format!(
                    "expected content-type {}, got {ct}",
                    pm_core::wire::CONTENT_TYPE
                )));
            }
        }

        let bytes = Bytes::from_request(req, state)
            .await
            .map_err(|e| ApiError::BadRequest(format!("could not read body: {e}")))?;

        let value = pm_core::wire::decode::<T>("request body", &bytes)?;
        Ok(Self(value))
    }
}

impl<T: Serialize> IntoResponse for Msgpack<T> {
    /// Encodes response body.
    /// MsgPack(Saved { id: 7 }) -> 200 + [bytes]
    fn into_response(self) -> Response {
        match pm_core::wire::encode("response body", &self.0) {
            Ok(bytes) => {
                ([(header::CONTENT_TYPE, pm_core::wire::CONTENT_TYPE)], bytes).into_response()
            }
            Err(e) => {
                tracing::error!(error = ?e, "could not encode response");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }
    }
}
