//! The phone's queue of scans the server has not confirmed yet.
//!
//! Every tap is written here **before** the phone tries the network
//! [decision 3 in docs/implementation_plan.md]. A crash, a dead battery or a
//! lost signal therefore never loses a scan: it stays pending until the
//! server answers, and retries reuse the same client scan id, so the server
//! can never count it twice.
//!
//! Finished scans are kept with their result, so the scan screen can show
//! recent history and the "sync issues" list.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{Error, Result};
use crate::ids::ClientScanId;
use crate::wire::{
    self, MAX_SCAN_BATCH, RosterResponse, ScanBatch, ScanRequest, ScanResult, ScanStatus, Source,
};

const SCHEMA: &str = "
PRAGMA journal_mode = WAL;
-- FULL, not NORMAL: a scan acknowledged on screen must survive a power cut.
PRAGMA synchronous = FULL;

CREATE TABLE IF NOT EXISTS outbox (
    client_scan_id  BLOB    PRIMARY KEY,
    code            BLOB    NOT NULL,
    source          INTEGER NOT NULL,
    tapped_at_ms    INTEGER NOT NULL,
    queued_at_ms    INTEGER NOT NULL,
    status          INTEGER,          -- NULL while pending, else wire::ScanStatus
    result          BLOB              -- the encoded wire::ScanResult
) STRICT;

CREATE INDEX IF NOT EXISTS outbox_pending_idx
    ON outbox (tapped_at_ms, client_scan_id) WHERE status IS NULL;

CREATE INDEX IF NOT EXISTS outbox_code_idx
    ON outbox (code, tapped_at_ms);

-- Every participant's name by chip code, so a tap shows who was scanned
-- before, or without, any answer from the server.
CREATE TABLE IF NOT EXISTS roster (
    code    BLOB    PRIMARY KEY,
    number  INTEGER NOT NULL,
    name    TEXT    NOT NULL,
    active  INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS meta (
    key    TEXT PRIMARY KEY,
    value  INTEGER NOT NULL
) STRICT;
";

/// A participant as the phone knows them from the cached roster.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    pub number: i32,
    pub name: String,
    pub active: bool,
}

/// Durable scan queue on top of SQLite.
#[derive(Debug)]
pub struct Outbox {
    conn: Connection,
}

impl Outbox {
    /// Opens queue file.
    /// "files/outbox.db" -> Outbox
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::init(Connection::open(path).map_err(|e| sql(&e))?)
    }

    /// Opens memory queue.
    /// () -> Outbox (in RAM)
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory().map_err(|e| sql(&e))?)
    }

    /// Creates queue tables.
    /// Connection -> Outbox
    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(SCHEMA).map_err(|e| sql(&e))?;
        Ok(Self { conn })
    }

    /// Queues one tap.
    /// (scan, 1700000000000) -> true (false if already queued)
    pub fn enqueue(&self, scan: &ScanRequest, queued_at_ms: i64) -> Result<bool> {
        let changed = self
            .conn
            .execute(
                "INSERT INTO outbox (client_scan_id, code, source, tapped_at_ms, queued_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (client_scan_id) DO NOTHING",
                params![
                    scan.client_scan_id.as_slice(),
                    scan.code.as_slice(),
                    scan.source as u8,
                    scan.tapped_at_ms,
                    queued_at_ms
                ],
            )
            .map_err(|e| sql(&e))?;
        Ok(changed == 1)
    }

    /// Checks recent read.
    /// (code, since 10:00) -> true if read after 10:00
    pub fn seen_since(&self, code: &[u8; 16], since_ms: i64) -> Result<bool> {
        self.conn
            .query_row(
                "SELECT 1 FROM outbox WHERE code = ?1 AND tapped_at_ms >= ?2 LIMIT 1",
                params![code.as_slice(), since_ms],
                |_| Ok(()),
            )
            .optional()
            .map(|hit| hit.is_some())
            .map_err(|e| sql(&e))
    }

    /// Takes next batch.
    /// limit 50 -> Some(ScanBatch with oldest 50 scans)
    pub fn next_batch(&self, limit: usize) -> Result<Option<ScanBatch>> {
        let limit = limit.clamp(1, MAX_SCAN_BATCH);
        let mut stmt = self
            .conn
            .prepare(
                "SELECT client_scan_id, code, source, tapped_at_ms FROM outbox
                 WHERE status IS NULL
                 ORDER BY tapped_at_ms, client_scan_id
                 LIMIT ?1",
            )
            .map_err(|e| sql(&e))?;

        let rows = stmt
            .query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, u8>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })
            .map_err(|e| sql(&e))?;

        let mut scans = Vec::new();
        for row in rows {
            let (id, code, source, tapped_at_ms) = row.map_err(|e| sql(&e))?;
            scans.push(ScanRequest {
                client_scan_id: sixteen(&id, "client_scan_id")?,
                code: sixteen(&code, "code")?,
                source: match source {
                    0 => Source::Nfc,
                    1 => Source::Qr,
                    2 => Source::Typed,
                    other => {
                        return Err(Error::Storage(format!("unknown source {other} in outbox")));
                    }
                },
                tapped_at_ms,
            });
        }

        Ok((!scans.is_empty()).then_some(ScanBatch { scans }))
    }

    /// Stores server answers.
    /// [ScanResult ok] -> scan no longer pending
    pub fn apply_results(&mut self, results: &[ScanResult]) -> Result<()> {
        let tx = self.conn.transaction().map_err(|e| sql(&e))?;
        {
            let mut stmt = tx
                .prepare("UPDATE outbox SET status = ?2, result = ?3 WHERE client_scan_id = ?1")
                .map_err(|e| sql(&e))?;
            for r in results {
                let encoded = wire::encode("ScanResult", r)?;
                stmt.execute(params![
                    r.client_scan_id.as_slice(),
                    r.status as u8,
                    encoded
                ])
                .map_err(|e| sql(&e))?;
            }
        }
        tx.commit().map_err(|e| sql(&e))
    }

    /// Counts pending scans.
    /// outbox -> 3
    pub fn pending_count(&self) -> Result<u64> {
        let n: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM outbox WHERE status IS NULL",
                [],
                |r| r.get(0),
            )
            .map_err(|e| sql(&e))?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// Lists problem scans.
    /// limit 10 -> [duplicate, unknown_code, ...]
    pub fn issues(&self, limit: usize) -> Result<Vec<ScanResult>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT result FROM outbox
                 WHERE status IN (?1, ?2, ?3)
                 ORDER BY tapped_at_ms DESC
                 LIMIT ?4",
            )
            .map_err(|e| sql(&e))?;
        let rows = stmt
            .query_map(
                params![
                    ScanStatus::Duplicate as u8,
                    ScanStatus::UnknownCode as u8,
                    ScanStatus::NoActiveActivity as u8,
                    i64::try_from(limit).unwrap_or(i64::MAX)
                ],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .map_err(|e| sql(&e))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(wire::decode("ScanResult", &row.map_err(|e| sql(&e))?)?);
        }
        Ok(out)
    }

    /// Saves roster download.
    /// RosterResponse { version: 42, .. } -> rows upserted
    pub fn apply_roster(&mut self, roster: &RosterResponse) -> Result<()> {
        let tx = self.conn.transaction().map_err(|e| sql(&e))?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO roster (code, number, name, active) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (code) DO UPDATE SET
                         number = excluded.number, name = excluded.name, active = excluded.active",
                )
                .map_err(|e| sql(&e))?;
            for e in &roster.entries {
                stmt.execute(params![e.code.as_slice(), e.number, e.name, e.active])
                    .map_err(|e| sql(&e))?;
            }
        }
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('roster_version', ?1)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [roster.version],
        )
        .map_err(|e| sql(&e))?;
        tx.commit().map_err(|e| sql(&e))
    }

    /// Reads roster version.
    /// outbox -> Some(42) (None = full download)
    pub fn roster_version(&self) -> Result<Option<i64>> {
        self.conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'roster_version'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| sql(&e))
    }

    /// Finds code owner.
    /// [16-byte code] -> Some(Known { name: "Ana", .. })
    pub fn known(&self, code: &[u8; 16]) -> Result<Option<Known>> {
        self.conn
            .query_row(
                "SELECT number, name, active FROM roster WHERE code = ?1",
                [code.as_slice()],
                |r| {
                    Ok(Known {
                        number: r.get(0)?,
                        name: r.get(1)?,
                        active: r.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(|e| sql(&e))
    }

    /// Finds shirt number.
    /// 17 -> Some((code, Known { name: "Ana", .. }))
    pub fn by_number(&self, number: i32) -> Result<Option<([u8; 16], Known)>> {
        self.conn
            .query_row(
                "SELECT code, number, name, active FROM roster WHERE number = ?1
                  ORDER BY active DESC LIMIT 1",
                [number],
                |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        Known {
                            number: r.get(1)?,
                            name: r.get(2)?,
                            active: r.get(3)?,
                        },
                    ))
                },
            )
            .optional()
            .map_err(|e| sql(&e))?
            .map(|(code, known)| Ok((sixteen(&code, "code")?, known)))
            .transpose()
    }

    /// Clears cached roster.
    /// 120 participants -> 0 participants
    pub fn clear_roster(&self) -> Result<()> {
        self.conn
            .execute_batch("DELETE FROM roster; DELETE FROM meta WHERE key = 'roster_version';")
            .map_err(|e| sql(&e))
    }

    /// Checks scan pending.
    /// scan id -> true
    pub fn is_pending(&self, id: &ClientScanId) -> Result<bool> {
        self.conn
            .query_row(
                "SELECT status IS NULL FROM outbox WHERE client_scan_id = ?1",
                [id.as_slice()],
                |r| r.get::<_, bool>(0),
            )
            .optional()
            .map(|v| v.unwrap_or(false))
            .map_err(|e| sql(&e))
    }
}

/// Converts sixteen bytes.
/// &[u8] (len 16) -> [u8; 16]
fn sixteen(bytes: &[u8], column: &str) -> Result<[u8; 16]> {
    bytes
        .try_into()
        .map_err(|_| Error::Storage(format!("{column} in outbox is {} bytes", bytes.len())))
}

/// Wraps SQLite error.
/// rusqlite::Error -> Error::Storage("...")
fn sql(e: &rusqlite::Error) -> Error {
    Error::Storage(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::new_client_scan_id;

    fn tap(code: u8, at: i64) -> ScanRequest {
        ScanRequest {
            client_scan_id: new_client_scan_id(),
            code: [code; 16],
            source: Source::Nfc,
            tapped_at_ms: at,
        }
    }

    fn answer(scan: &ScanRequest, status: ScanStatus) -> ScanResult {
        ScanResult {
            client_scan_id: scan.client_scan_id,
            status,
            participant_name: Some("Ana G".into()),
            activity_name: None,
            previous_total: Some(0),
            points_awarded: Some(0),
            new_total: Some(0),
            position: None,
        }
    }

    #[test]
    fn a_queued_scan_is_pending_until_answered() {
        let mut q = Outbox::open_in_memory().unwrap();
        let s = tap(1, 100);
        assert!(q.enqueue(&s, 100).unwrap());
        assert_eq!(q.pending_count().unwrap(), 1);

        q.apply_results(&[answer(&s, ScanStatus::Ok)]).unwrap();
        assert_eq!(q.pending_count().unwrap(), 0);
        assert!(!q.is_pending(&s.client_scan_id).unwrap());
        assert!(q.next_batch(10).unwrap().is_none());
    }

    #[test]
    fn enqueueing_the_same_scan_twice_keeps_one() {
        let q = Outbox::open_in_memory().unwrap();
        let s = tap(1, 100);
        assert!(q.enqueue(&s, 100).unwrap());
        assert!(!q.enqueue(&s, 101).unwrap());
        assert_eq!(q.pending_count().unwrap(), 1);
    }

    #[test]
    fn batches_come_oldest_tap_first_and_respect_the_limit() {
        let q = Outbox::open_in_memory().unwrap();
        for (code, at) in [(3, 300), (1, 100), (2, 200)] {
            q.enqueue(&tap(code, at), 400).unwrap();
        }
        let batch = q.next_batch(2).unwrap().unwrap();
        let times: Vec<_> = batch.scans.iter().map(|s| s.tapped_at_ms).collect();
        assert_eq!(times, vec![100, 200]);
    }

    #[test]
    fn a_batch_survives_the_round_trip_through_sqlite() {
        let q = Outbox::open_in_memory().unwrap();
        let scans: Vec<_> = [Source::Nfc, Source::Qr, Source::Typed]
            .into_iter()
            .zip(1..)
            .map(|(source, at)| ScanRequest {
                source,
                ..tap(9, at)
            })
            .collect();
        for s in &scans {
            q.enqueue(s, 555).unwrap();
        }
        assert_eq!(q.next_batch(10).unwrap().unwrap().scans, scans);
    }

    #[test]
    fn a_repeat_read_on_this_phone_is_noticed() {
        let q = Outbox::open_in_memory().unwrap();
        q.enqueue(&tap(7, 1_000), 1_000).unwrap();
        assert!(
            q.seen_since(&[7; 16], 500).unwrap(),
            "read after the activity started"
        );
        assert!(
            !q.seen_since(&[7; 16], 2_000).unwrap(),
            "read before it started"
        );
        assert!(!q.seen_since(&[8; 16], 0).unwrap());
    }

    #[test]
    fn issues_list_only_what_needs_attention() {
        let mut q = Outbox::open_in_memory().unwrap();
        let fine = tap(1, 1);
        let dup = tap(2, 2);
        let unknown = tap(3, 3);
        for s in [&fine, &dup, &unknown] {
            q.enqueue(s, 0).unwrap();
        }
        q.apply_results(&[
            answer(&fine, ScanStatus::Ok),
            answer(&dup, ScanStatus::Duplicate),
            answer(&unknown, ScanStatus::UnknownCode),
        ])
        .unwrap();

        let issues: Vec<_> = q
            .issues(10)
            .unwrap()
            .into_iter()
            .map(|r| r.status)
            .collect();
        assert_eq!(issues, vec![ScanStatus::UnknownCode, ScanStatus::Duplicate]);
    }

    #[test]
    fn the_roster_answers_who_a_code_is_and_takes_updates() {
        let mut q = Outbox::open_in_memory().unwrap();
        assert_eq!(
            q.roster_version().unwrap(),
            None,
            "first sync is a full download"
        );

        let entry = |name: &str| crate::wire::RosterEntry {
            code: [5; 16],
            number: 27,
            name: name.into(),
            active: true,
        };
        q.apply_roster(&RosterResponse {
            version: 100,
            entries: vec![entry("Ana Gómez")],
        })
        .unwrap();
        assert_eq!(q.known(&[5; 16]).unwrap().unwrap().name, "Ana Gómez");
        assert_eq!(q.roster_version().unwrap(), Some(100));

        q.apply_roster(&RosterResponse {
            version: 200,
            entries: vec![entry("Ana María Gómez")],
        })
        .unwrap();
        let known = q.known(&[5; 16]).unwrap().unwrap();
        assert_eq!((known.number, known.name.as_str()), (27, "Ana María Gómez"));
        assert!(q.known(&[6; 16]).unwrap().is_none());

        let (code, typed) = q.by_number(27).unwrap().unwrap();
        assert_eq!((code, typed.name.as_str()), ([5; 16], "Ana María Gómez"));
        assert!(q.by_number(28).unwrap().is_none());

        q.clear_roster().unwrap();
        assert_eq!(q.roster_version().unwrap(), None);
    }

    #[test]
    fn queued_scans_survive_reopening_the_file() {
        let dir = std::env::temp_dir().join(format!(
            "pm-outbox-{}-{}",
            std::process::id(),
            crate::ids::to_hex(&new_client_scan_id())
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("outbox.db");

        let s = tap(4, 44);
        {
            let q = Outbox::open(&path).unwrap();
            q.enqueue(&s, 44).unwrap();
        }
        let q = Outbox::open(&path).unwrap();
        assert!(q.is_pending(&s.client_scan_id).unwrap());
        drop(q);
        let _ = std::fs::remove_dir_all(dir);
    }
}
