//! Database access.
//!
//! Uses the runtime query API rather than the `sqlx::query!` macros on
//! purpose: the macros verify SQL against a live database at compile time,
//! which would mean nobody can build the workspace without Postgres running
//! or a checked-in offline cache. For a repo that also builds for Android
//! and wasm, that trade is not worth it. The schema is covered by
//! integration tests instead.

use std::str::FromStr;

use pm_core::domain::{Ledger, Member};
use pm_core::event::{DeviceId, Event, EventBody, EventId, MemberId, SequencedEvent};
use pm_core::id::Seq;
use pm_core::wire;
use sqlx::{PgPool, Postgres, Row, Transaction};

use crate::error::{ApiError, ApiResult};

/// Advisory lock key guarding sequence assignment.
///
/// Every push takes this for the life of its transaction, so sequences are
/// handed out and committed in the same order. Without it a client paging
/// "everything after seq 4" can permanently miss an event that was assigned
/// 4 but committed after 5. See docs/adr/0003-global-sequence.md.
const SEQUENCE_LOCK: i64 = 0x504d_5f53_5951_3031;

pub type Tx = Transaction<'static, Postgres>;

/// Take the sequence lock. Blocks until any in-flight push commits.
pub async fn lock_sequence(tx: &mut Tx) -> ApiResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(SEQUENCE_LOCK)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Record that we heard from a device, and report whether it may write.
pub async fn touch_device(tx: &mut Tx, device: DeviceId) -> ApiResult<bool> {
    let row = sqlx::query(
        "INSERT INTO device (id) VALUES ($1) \
         ON CONFLICT (id) DO UPDATE SET last_seen = now() \
         RETURNING revoked",
    )
    .bind(device.to_string())
    .fetch_one(&mut **tx)
    .await?;

    Ok(!row.get::<bool, _>("revoked"))
}

/// True when the log already holds this event id.
pub async fn event_exists(tx: &mut Tx, id: EventId) -> ApiResult<bool> {
    let row = sqlx::query("SELECT 1 AS hit FROM event WHERE id = $1")
        .bind(id.to_string())
        .fetch_optional(&mut **tx)
        .await?;
    Ok(row.is_some())
}

/// Append an event and return the sequence assigned to it.
pub async fn append_event(tx: &mut Tx, event: &Event) -> ApiResult<Seq> {
    let body = wire::encode("EventBody", &event.body)?;

    let row = sqlx::query(
        "INSERT INTO event (id, member, device, kind, recorded_at_ms, body) \
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING seq",
    )
    .bind(event.id.to_string())
    .bind(event.member.to_string())
    .bind(event.device.to_string())
    .bind(event.body.kind())
    .bind(i64::try_from(event.recorded_at_ms()).unwrap_or(i64::MAX))
    .bind(body)
    .fetch_one(&mut **tx)
    .await?;

    Ok(Seq(row.get::<i64, _>("seq")))
}

/// Load one member into an otherwise empty ledger, so an incoming event can
/// be checked and folded without replaying the whole log.
pub async fn load_member(tx: &mut Tx, id: MemberId) -> ApiResult<Ledger> {
    let mut ledger = Ledger::new();

    let row = sqlx::query(
        "SELECT id, display_name, external_ref, balance, active, updated_at_ms \
         FROM member WHERE id = $1",
    )
    .bind(id.to_string())
    .fetch_optional(&mut **tx)
    .await?;

    if let Some(row) = row {
        ledger.seed(Member {
            id: parse_id(row.get::<String, _>("id").as_str(), "member.id")?,
            display_name: row.get("display_name"),
            external_ref: row.get("external_ref"),
            balance: row.get("balance"),
            active: row.get("active"),
            updated_at_ms: u64::try_from(row.get::<i64, _>("updated_at_ms")).unwrap_or(0),
        });
    }

    Ok(ledger)
}

pub async fn upsert_member(tx: &mut Tx, m: &Member) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO member (id, display_name, external_ref, balance, active, updated_at_ms) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (id) DO UPDATE SET \
             display_name = EXCLUDED.display_name, \
             external_ref = EXCLUDED.external_ref, \
             balance = EXCLUDED.balance, \
             active = EXCLUDED.active, \
             updated_at_ms = EXCLUDED.updated_at_ms",
    )
    .bind(m.id.to_string())
    .bind(&m.display_name)
    .bind(m.external_ref.as_deref())
    .bind(m.balance)
    .bind(m.active)
    .bind(i64::try_from(m.updated_at_ms).unwrap_or(i64::MAX))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Highest sequence committed. Reported to clients as the watermark.
pub async fn max_seq(pool: &PgPool) -> ApiResult<Seq> {
    let row = sqlx::query("SELECT COALESCE(MAX(seq), 0) AS top FROM event")
        .fetch_one(pool)
        .await?;
    Ok(Seq(row.get::<i64, _>("top")))
}

/// Highest sequence visible inside an open transaction.
///
/// Read while holding the sequence lock, so it reflects every committed push
/// plus the one in progress, with no gap a client could page past.
pub async fn max_seq_tx(tx: &mut Tx) -> ApiResult<Seq> {
    let row = sqlx::query("SELECT COALESCE(MAX(seq), 0) AS top FROM event")
        .fetch_one(&mut **tx)
        .await?;
    Ok(Seq(row.get::<i64, _>("top")))
}

/// A page of the global log, ascending, starting just after `after`.
pub async fn read_after(pool: &PgPool, after: Seq, limit: u16) -> ApiResult<Vec<SequencedEvent>> {
    let rows = sqlx::query(
        "SELECT seq, id, member, device, body FROM event \
         WHERE seq > $1 ORDER BY seq ASC LIMIT $2",
    )
    .bind(after.0)
    .bind(i64::from(limit))
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            Ok(SequencedEvent {
                seq: Seq(row.get::<i64, _>("seq")),
                event: Event {
                    id: parse_id(row.get::<String, _>("id").as_str(), "event.id")?,
                    member: parse_id(row.get::<String, _>("member").as_str(), "event.member")?,
                    device: parse_id(row.get::<String, _>("device").as_str(), "event.device")?,
                    body: wire::decode::<EventBody>("EventBody", &row.get::<Vec<u8>, _>("body"))?,
                },
            })
        })
        .collect()
}

fn parse_id<T: FromStr>(raw: &str, column: &str) -> ApiResult<T>
where
    T::Err: std::fmt::Display,
{
    raw.parse::<T>().map_err(|e| {
        ApiError::Internal(anyhow::anyhow!(
            "{column} holds {raw:?}, which is not a ULID: {e}"
        ))
    })
}
