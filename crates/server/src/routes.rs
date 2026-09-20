//! HTTP surface.
//!
//! Two endpoints carry the protocol. Everything else is operational.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use pm_core::domain;
use pm_core::wire::{
    MAX_PULL_BATCH, MAX_PUSH_BATCH, PullRequest, PullResponse, PushRequest, PushResponse,
    RejectCode, Rejection,
};

use crate::error::{ApiError, ApiResult};
use crate::msgpack::Msgpack;
use crate::{AppState, repo};

/// Clients send the protocol version they were built against.
const PROTOCOL_HEADER: &str = "x-pm-protocol";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .route("/v1/sync/push", post(push))
        .route("/v1/sync/pull", post(pull))
}

/// Liveness. Deliberately does not touch the database, so a Postgres outage
/// does not cause the orchestrator to kill otherwise healthy processes.
async fn health() -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "status": "ok",
            "protocol": pm_core::PROTOCOL_VERSION,
        })),
    )
}

/// Accept a batch of client events into the global log.
///
/// Every event is re-checked against server state before it is accepted.
/// Partial success is normal and expected: a batch can come back with some
/// events accepted, some already held, and some refused, and the client is
/// built to handle exactly that.
async fn push(
    State(state): State<AppState>,
    headers: HeaderMap,
    Msgpack(req): Msgpack<PushRequest>,
) -> ApiResult<Msgpack<PushResponse>> {
    check_protocol(&headers)?;

    if req.events.len() > MAX_PUSH_BATCH {
        return Err(ApiError::BatchTooLarge {
            got: req.events.len(),
            max: MAX_PUSH_BATCH,
        });
    }

    let mut tx = state.db.begin().await?;
    repo::lock_sequence(&mut tx).await?;

    if !repo::touch_device(&mut tx, req.device).await? {
        return Err(ApiError::DeviceNotAllowed(req.device.to_string()));
    }

    let mut accepted = Vec::new();
    let mut duplicates = Vec::new();
    let mut rejected = Vec::new();

    for event in &req.events {
        // A device may only submit events it minted. Otherwise a
        // compromised till could forge history attributed to another.
        if event.device != req.device {
            rejected.push(Rejection {
                event: event.id,
                code: RejectCode::Forbidden,
                detail: format!(
                    "event is attributed to device {} but was pushed by {}",
                    event.device, req.device
                ),
            });
            continue;
        }

        if repo::event_exists(&mut tx, event.id).await? {
            duplicates.push(event.id);
            continue;
        }

        let mut ledger = repo::load_member(&mut tx, event.member).await?;

        if let Err(e) = domain::admit(&ledger, event) {
            rejected.push(Rejection {
                event: event.id,
                code: reject_code(&e),
                detail: e.to_string(),
            });
            continue;
        }

        repo::append_event(&mut tx, event).await?;
        ledger.apply(event)?;

        if let Some(m) = ledger.get(event.member) {
            repo::upsert_member(&mut tx, m).await?;
        }

        accepted.push(event.id);
    }

    let watermark = repo::max_seq_tx(&mut tx).await?;
    tx.commit().await?;

    tracing::info!(
        device = %req.device,
        accepted = accepted.len(),
        duplicates = duplicates.len(),
        rejected = rejected.len(),
        "push"
    );

    Ok(Msgpack(PushResponse {
        accepted,
        duplicates,
        rejected,
        watermark,
    }))
}

/// Return a page of the global log after the cursor the client holds.
async fn pull(
    State(state): State<AppState>,
    headers: HeaderMap,
    Msgpack(req): Msgpack<PullRequest>,
) -> ApiResult<Msgpack<PullResponse>> {
    check_protocol(&headers)?;

    let limit = req.limit.clamp(1, MAX_PULL_BATCH);
    let events = repo::read_after(&state.db, req.after, limit).await?;
    let watermark = repo::max_seq(&state.db).await?;

    let more = events.last().is_some_and(|last| last.seq < watermark);

    Ok(Msgpack(PullResponse {
        events,
        watermark,
        more,
    }))
}

/// Refuse a client whose major protocol version differs from ours.
///
/// A missing header is allowed and treated as the current version, so a
/// client can be fixed up without a coordinated release.
fn check_protocol(headers: &HeaderMap) -> ApiResult<()> {
    let Some(raw) = headers.get(PROTOCOL_HEADER) else {
        return Ok(());
    };
    let got = raw
        .to_str()
        .map_err(|_| ApiError::BadRequest(format!("{PROTOCOL_HEADER} is not valid text")))?;

    let major = |v: &str| v.split('.').next().unwrap_or_default().to_owned();

    if major(got) == major(pm_core::PROTOCOL_VERSION) {
        Ok(())
    } else {
        Err(ApiError::ProtocolMismatch {
            got: got.to_owned(),
            want: pm_core::PROTOCOL_VERSION,
        })
    }
}

fn reject_code(e: &pm_core::Error) -> RejectCode {
    match e {
        pm_core::Error::UnknownStream { .. } => RejectCode::UnknownMember,
        pm_core::Error::InsufficientPoints { .. } => RejectCode::ConflictsWithServerState,
        _ => RejectCode::Malformed,
    }
}
