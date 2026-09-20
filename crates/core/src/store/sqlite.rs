//! rusqlite-backed [`EventStore`] for the Windows and Android shells.

use std::path::Path;
use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use super::EventStore;
use crate::domain::{Ledger, Member};
use crate::error::{Error, Result};
use crate::event::{DeviceId, Event, EventBody, EventId, MemberId, SequencedEvent};
use crate::id::Seq;
use crate::wire;

const SCHEMA: &str = include_str!("schema.sql");

const KEY_DEVICE: &str = "device_id";
const KEY_WATERMARK: &str = "watermark";

/// Local store on top of a SQLite file.
#[derive(Debug)]
pub struct SqliteStore {
    conn: Connection,
    device: DeviceId,
}

impl SqliteStore {
    /// Open or create the database at `path`, running the schema and minting
    /// a device id if this is a first run.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path).map_err(|e| sql(&e))?;
        Self::init(conn)
    }

    /// In-memory store, for tests and for the conformance suite.
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().map_err(|e| sql(&e))?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(SCHEMA).map_err(|e| sql(&e))?;

        let existing: Option<String> = conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [KEY_DEVICE], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|e| sql(&e))?;

        let device = if let Some(raw) = existing {
            parse_id::<DeviceId>(&raw, "device_id")?
        } else {
            let fresh = DeviceId::new();
            conn.execute(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)",
                params![KEY_DEVICE, fresh.to_string()],
            )
            .map_err(|e| sql(&e))?;
            fresh
        };

        // Raise the id floor past everything already stored. Canonical ULID
        // text sorts the same way the ULIDs do, so MAX is the right question
        // to ask. Without this a device whose clock was corrected backwards
        // between runs would mint ids that sort before its own history.
        let highest: Option<String> = conn
            .query_row("SELECT MAX(id) FROM event", [], |r| r.get(0))
            .optional()
            .map_err(|e| sql(&e))?
            .flatten();

        if let Some(raw) = highest {
            crate::id::observe(parse_id::<EventId>(&raw, "event.id")?.0);
        }

        Ok(Self { conn, device })
    }

    /// Replay the log into `member` from empty.
    ///
    /// Called after a discard, and available to repair a projection that has
    /// drifted. Runs inside the caller transaction so a failure leaves the
    /// old projection in place.
    fn rebuild_projection(tx: &Transaction<'_>) -> Result<()> {
        tx.execute("DELETE FROM member", []).map_err(|e| sql(&e))?;

        let mut ledger = Ledger::new();
        for event in select_events(tx, "SELECT id, member, device, body FROM event", &[])? {
            ledger.apply(&event)?;
        }

        for m in ledger.members() {
            upsert_member(tx, m)?;
        }
        Ok(())
    }
}

impl EventStore for SqliteStore {
    fn device(&self) -> DeviceId {
        self.device
    }

    fn append_local(&mut self, event: &Event) -> Result<()> {
        let tx = self.conn.transaction().map_err(|e| sql(&e))?;
        if insert_event(&tx, event, None, true)? {
            let mut ledger = load_member(&tx, event.member)?;
            ledger.apply(event)?;
            if let Some(m) = ledger.get(event.member) {
                upsert_member(&tx, m)?;
            }
        }
        tx.commit().map_err(|e| sql(&e))
    }

    fn pending(&self, limit: usize) -> Result<Vec<Event>> {
        let sql_text = "SELECT id, member, device, body FROM event \
                        WHERE pending = 1 ORDER BY id LIMIT ?1";
        let mut stmt = self.conn.prepare(sql_text).map_err(|e| sql(&e))?;
        let rows = stmt
            .query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                ))
            })
            .map_err(|e| sql(&e))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row_to_event(row.map_err(|e| sql(&e))?)?);
        }
        Ok(out)
    }

    fn mark_pushed(&mut self, ids: &[EventId]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction().map_err(|e| sql(&e))?;
        {
            let mut stmt = tx
                .prepare("UPDATE event SET pending = 0 WHERE id = ?1")
                .map_err(|e| sql(&e))?;
            for id in ids {
                stmt.execute([id.to_string()]).map_err(|e| sql(&e))?;
            }
        }
        tx.commit().map_err(|e| sql(&e))
    }

    fn discard(&mut self, ids: &[EventId]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction().map_err(|e| sql(&e))?;
        {
            let mut stmt = tx
                .prepare("DELETE FROM event WHERE id = ?1")
                .map_err(|e| sql(&e))?;
            for id in ids {
                stmt.execute([id.to_string()]).map_err(|e| sql(&e))?;
            }
        }
        Self::rebuild_projection(&tx)?;
        tx.commit().map_err(|e| sql(&e))
    }

    fn apply_remote(&mut self, batch: &[SequencedEvent]) -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction().map_err(|e| sql(&e))?;
        let mut highest = Seq::ORIGIN;

        for entry in batch {
            if entry.seq > highest {
                highest = entry.seq;
            }
            if insert_event(&tx, &entry.event, Some(entry.seq), false)? {
                let mut ledger = load_member(&tx, entry.event.member)?;
                ledger.apply(&entry.event)?;
                if let Some(m) = ledger.get(entry.event.member) {
                    upsert_member(&tx, m)?;
                }
            }
        }

        tx.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![KEY_WATERMARK, highest.0.to_string()],
        )
        .map_err(|e| sql(&e))?;

        tx.commit().map_err(|e| sql(&e))
    }

    fn watermark(&self) -> Result<Seq> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                [KEY_WATERMARK],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| sql(&e))?;

        match raw {
            None => Ok(Seq::ORIGIN),
            Some(s) => s
                .parse::<i64>()
                .map(Seq)
                .map_err(|e| Error::Storage(format!("watermark {s:?} is not an integer: {e}"))),
        }
    }

    fn ledger(&self) -> Result<Ledger> {
        let mut ledger = Ledger::new();
        let mut stmt = self
            .conn
            .prepare("SELECT id, member, device, body FROM event ORDER BY seq IS NULL, seq, id")
            .map_err(|e| sql(&e))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                ))
            })
            .map_err(|e| sql(&e))?;
        for row in rows {
            ledger.apply(&row_to_event(row.map_err(|e| sql(&e))?)?)?;
        }
        Ok(ledger)
    }

    fn member(&self, id: MemberId) -> Result<Option<Member>> {
        self.conn
            .query_row(
                "SELECT id, display_name, external_ref, balance, active, updated_at_ms \
                 FROM member WHERE id = ?1",
                [id.to_string()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, i64>(5)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| sql(&e))?
            .map(
                |(id, display_name, external_ref, balance, active, updated)| {
                    Ok(Member {
                        id: parse_id::<MemberId>(&id, "member.id")?,
                        display_name,
                        external_ref,
                        balance,
                        active: active != 0,
                        updated_at_ms: u64::try_from(updated).unwrap_or(0),
                    })
                },
            )
            .transpose()
    }

    fn event_count(&self) -> Result<u64> {
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM event", [], |r| r.get(0))
            .map_err(|e| sql(&e))?;
        Ok(u64::try_from(n).unwrap_or(0))
    }
}

// ---------------------------------------------------------------- helpers

/// Insert one event.
///
/// Returns true only when the row did not exist, which is precisely when the
/// caller must fold it into the projection. Returning false is the normal
/// outcome of a retried push, or of one of our own events echoing back down
/// the pull channel; in that second case we still record the sequence the
/// server assigned and clear the pending flag.
fn insert_event(
    tx: &Transaction<'_>,
    event: &Event,
    seq: Option<Seq>,
    pending: bool,
) -> Result<bool> {
    let body = wire::encode("EventBody", &event.body)?;

    let inserted = tx
        .execute(
            "INSERT INTO event (id, member, device, kind, recorded_at_ms, seq, pending, body) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(id) DO NOTHING",
            params![
                event.id.to_string(),
                event.member.to_string(),
                event.device.to_string(),
                event.body.kind(),
                i64::try_from(event.recorded_at_ms()).unwrap_or(i64::MAX),
                seq.map(|s| s.0),
                i64::from(pending),
                body,
            ],
        )
        .map_err(|e| sql(&e))?
        == 1;

    if !inserted && seq.is_some() {
        tx.execute(
            "UPDATE event SET seq = ?2, pending = 0 WHERE id = ?1",
            params![event.id.to_string(), seq.map(|s| s.0)],
        )
        .map_err(|e| sql(&e))?;
    }

    Ok(inserted)
}

/// Load one member into an otherwise empty ledger, so an event can be folded
/// without replaying the whole log.
fn load_member(tx: &Transaction<'_>, id: MemberId) -> Result<Ledger> {
    let mut ledger = Ledger::new();
    let row = tx
        .query_row(
            "SELECT id, display_name, external_ref, balance, active, updated_at_ms \
             FROM member WHERE id = ?1",
            [id.to_string()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            },
        )
        .optional()
        .map_err(|e| sql(&e))?;

    if let Some((raw_id, display_name, external_ref, balance, active, updated)) = row {
        ledger.seed(Member {
            id: parse_id::<MemberId>(&raw_id, "member.id")?,
            display_name,
            external_ref,
            balance,
            active: active != 0,
            updated_at_ms: u64::try_from(updated).unwrap_or(0),
        });
    }
    Ok(ledger)
}

fn upsert_member(tx: &Transaction<'_>, m: &Member) -> Result<()> {
    tx.execute(
        "INSERT INTO member (id, display_name, external_ref, balance, active, updated_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT(id) DO UPDATE SET \
             display_name = excluded.display_name, \
             external_ref = excluded.external_ref, \
             balance = excluded.balance, \
             active = excluded.active, \
             updated_at_ms = excluded.updated_at_ms",
        params![
            m.id.to_string(),
            m.display_name,
            m.external_ref,
            m.balance,
            i64::from(m.active),
            i64::try_from(m.updated_at_ms).unwrap_or(i64::MAX),
        ],
    )
    .map_err(|e| sql(&e))?;
    Ok(())
}

fn select_events(
    tx: &Transaction<'_>,
    query: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Result<Vec<Event>> {
    let ordered = format!("{query} ORDER BY seq IS NULL, seq, id");
    let mut stmt = tx.prepare(&ordered).map_err(|e| sql(&e))?;
    let rows = stmt
        .query_map(args, |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Vec<u8>>(3)?,
            ))
        })
        .map_err(|e| sql(&e))?;

    let mut out = Vec::new();
    for row in rows {
        out.push(row_to_event(row.map_err(|e| sql(&e))?)?);
    }
    Ok(out)
}

fn row_to_event(row: (String, String, String, Vec<u8>)) -> Result<Event> {
    let (id, member, device, body) = row;
    Ok(Event {
        id: parse_id::<EventId>(&id, "event.id")?,
        member: parse_id::<MemberId>(&member, "event.member")?,
        device: parse_id::<DeviceId>(&device, "event.device")?,
        body: wire::decode::<EventBody>("EventBody", &body)?,
    })
}

fn parse_id<T: FromStr>(raw: &str, column: &str) -> Result<T>
where
    T::Err: core::fmt::Display,
{
    raw.parse::<T>()
        .map_err(|e| Error::Storage(format!("{column} holds {raw:?}, which is not a ULID: {e}")))
}

fn sql(e: &rusqlite::Error) -> Error {
    Error::Storage(e.to_string())
}
