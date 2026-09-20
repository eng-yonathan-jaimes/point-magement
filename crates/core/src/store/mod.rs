//! Local persistence.
//!
//! One implementation covers all three platforms. rusqlite 0.40 builds for
//! `wasm32-unknown-unknown` through sqlite-wasm-rs, so the browser runs the
//! same [`sqlite::SqliteStore`] as Windows and Android; only the VFS differs,
//! with OPFS standing in for the filesystem. That is worth more than it
//! sounds: a second store written against a JavaScript SQLite would be a
//! second place for the projection to drift.
//!
//! The trait stays synchronous. OPFS exposes a synchronous access handle to a
//! Web Worker, so the browser shell runs the core in a worker and gets the
//! same blocking API. Making the trait async to suit a main-thread browser
//! build would push every native caller into an executor it does not need.
//!
//! [`EventStore`] remains a trait rather than a concrete type so tests can
//! substitute a failing or in-memory store, and so a future server-side
//! embedding is not forced through SQLite.

#[cfg(feature = "sqlite")]
pub mod sqlite;

use crate::domain::{Ledger, Member};
use crate::error::Result;
use crate::event::{DeviceId, Event, EventId, SequencedEvent};
use crate::id::{MemberId, Seq};

/// The local log plus the projection folded from it.
///
/// Implementations must keep three things true:
///
/// 1. Appending an event id that already exists is a no-op, not an error.
///    Retries after a crash depend on it.
/// 2. Applying a remote batch and advancing the watermark happen in one
///    transaction. A torn write here silently loses events.
/// 3. The projection returned by [`EventStore::ledger`] equals a fresh fold
///    over every stored event. The conformance suite in `tests/` checks this.
pub trait EventStore {
    /// Identity of this installation, minted on first run and persisted.
    fn device(&self) -> DeviceId;

    /// Record an event produced on this device and fold it into the
    /// projection. The event is queued for the next push.
    fn append_local(&mut self, event: &Event) -> Result<()>;

    /// Locally recorded events the server has not acknowledged, oldest first.
    fn pending(&self, limit: usize) -> Result<Vec<Event>>;

    /// Clear the pending flag for events the server accepted or already had.
    fn mark_pushed(&mut self, ids: &[EventId]) -> Result<()>;

    /// Remove events the server refused, and rebuild the projection without
    /// them. The caller is expected to surface the rejection to the operator
    /// first; this is the discard step, not the notification.
    fn discard(&mut self, ids: &[EventId]) -> Result<()>;

    /// Apply a page pulled from the server and advance the watermark, in one
    /// transaction. Events already held are skipped.
    fn apply_remote(&mut self, batch: &[SequencedEvent]) -> Result<()>;

    /// Highest server sequence this device has applied.
    fn watermark(&self) -> Result<Seq>;

    /// The full projection.
    fn ledger(&self) -> Result<Ledger>;

    /// One member from the projection.
    fn member(&self, id: MemberId) -> Result<Option<Member>>;

    /// Total events held, local and remote. Cheap; used by diagnostics.
    fn event_count(&self) -> Result<u64>;
}
