//! Request and response plumbing shared by every endpoint.

use axum::extract::Request;
use axum::http::{HeaderValue, Method};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use pm_core::wire::{PROTOCOL_HEADER, PROTOCOL_VERSION, SERVER_TIME_HEADER};

use crate::error::ApiError;

/// Rejects wrong protocol.
/// x-pm-protocol: 0 -> 426 protocol_mismatch
pub async fn protocol_guard(request: Request, next: Next) -> Response {
    // CORS preflights carry no custom headers.
    if request.method() == Method::OPTIONS {
        return next.run(request).await;
    }

    let got = request
        .headers()
        .get(PROTOCOL_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim();

    if got.parse::<u16>().ok() == Some(PROTOCOL_VERSION) {
        next.run(request).await
    } else {
        ApiError::ProtocolMismatch {
            got: got.to_owned(),
            want: PROTOCOL_VERSION,
        }
        .into_response()
    }
}

/// Stamps server time.
/// response -> response + x-pm-server-time: 1700000000000
pub async fn server_time(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    if let Ok(value) = HeaderValue::from_str(&now_ms().to_string()) {
        response.headers_mut().insert(SERVER_TIME_HEADER, value);
    }
    response
}

/// Reads current milliseconds.
/// () -> 1700000000000
#[must_use]
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}
