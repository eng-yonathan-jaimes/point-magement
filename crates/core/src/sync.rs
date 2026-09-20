//! The sync engine.
//!
//! This module performs no IO. It turns store state into requests and folds
//! responses back into the store, and the shell owns the actual transport.
//! That is deliberate: the Windows and Android shells have an async runtime
//! and reqwest, the browser shell has `fetch` inside a worker, and neither
//! needs to agree with the other about executors for the protocol logic to
//! be shared and tested once.
//!
//! A full round is push-then-pull:
//!
//! ```text
//! loop {
//!     if let Some(req) = engine.next_push()? {
//!         let resp = transport.push(req)?;
//!         engine.on_push_response(&resp)?;
//!     }
//!     let resp = transport.pull(engine.next_pull()?)?;
//!     if !engine.on_pull_response(&resp)?.more { break }
//! }
//! ```
//!
//! Pushing first matters. If we pulled first we would apply remote events on
//! top of local ones the server has not seen, and a spend validated against
//! the resulting balance would be checked against state no server ever held.

use crate::error::Result;
use crate::event::EventId;
use crate::id::Seq;
use crate::store::EventStore;
use crate::wire::{
    MAX_PULL_BATCH, MAX_PUSH_BATCH, PullRequest, PullResponse, PushRequest, PushResponse, Rejection,
};

/// Drives one device through a sync round against a store.
#[derive(Debug)]
pub struct SyncEngine<S> {
    store: S,
}

/// What a push accomplished.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PushOutcome {
    pub accepted: usize,
    /// Events the server already held. Not an error; the local rows are
    /// simply marked as no longer pending.
    pub duplicates: usize,
    /// Events the server refused and this device has now discarded.
    ///
    /// These are lost work and the shell must tell the operator. Each one is
    /// an action someone took offline that the server would not accept, most
    /// often a spend against points another till had already drawn down.
    pub rejected: Vec<Rejection>,
}

impl PushOutcome {
    /// True when something needs to reach a human.
    #[must_use]
    pub fn needs_attention(&self) -> bool {
        !self.rejected.is_empty()
    }
}

/// What a pull accomplished.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PullOutcome {
    /// Events new to this device. Excludes ones it already held.
    pub applied: usize,
    /// Cursor after applying this page.
    pub watermark: Seq,
    /// Whether the server has more beyond this page.
    pub more: bool,
}

impl<S: EventStore> SyncEngine<S> {
    pub fn new(store: S) -> Self {
        Self { store }
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    pub fn store_mut(&mut self) -> &mut S {
        &mut self.store
    }

    pub fn into_store(self) -> S {
        self.store
    }

    /// The next batch to send, or `None` when nothing is queued.
    pub fn next_push(&self) -> Result<Option<PushRequest>> {
        let events = self.store.pending(MAX_PUSH_BATCH)?;
        if events.is_empty() {
            return Ok(None);
        }
        Ok(Some(PushRequest {
            device: self.store.device(),
            events,
        }))
    }

    /// Fold a push response back in.
    ///
    /// Accepted and duplicate events stop being pending. Rejected ones are
    /// deleted and the projection is rebuilt without them, so the device
    /// converges on what the server actually holds rather than carrying a
    /// local balance the server will never agree with.
    pub fn on_push_response(&mut self, resp: &PushResponse) -> Result<PushOutcome> {
        let mut settled: Vec<EventId> =
            Vec::with_capacity(resp.accepted.len() + resp.duplicates.len());
        settled.extend_from_slice(&resp.accepted);
        settled.extend_from_slice(&resp.duplicates);
        self.store.mark_pushed(&settled)?;

        if !resp.rejected.is_empty() {
            let ids: Vec<EventId> = resp.rejected.iter().map(|r| r.event).collect();
            self.store.discard(&ids)?;
        }

        Ok(PushOutcome {
            accepted: resp.accepted.len(),
            duplicates: resp.duplicates.len(),
            rejected: resp.rejected.clone(),
        })
    }

    /// The next pull request, starting from the stored watermark.
    pub fn next_pull(&self) -> Result<PullRequest> {
        Ok(PullRequest {
            after: self.store.watermark()?,
            limit: MAX_PULL_BATCH,
        })
    }

    /// Apply a page of remote events and advance the cursor.
    pub fn on_pull_response(&mut self, resp: &PullResponse) -> Result<PullOutcome> {
        let before = self.store.event_count()?;
        self.store.apply_remote(&resp.events)?;
        let after = self.store.event_count()?;

        Ok(PullOutcome {
            applied: usize::try_from(after.saturating_sub(before)).unwrap_or(0),
            watermark: self.store.watermark()?,
            more: resp.more,
        })
    }

    /// True when this device has unsent work. Drives the "not yet synced"
    /// indicator in each shell.
    pub fn has_pending(&self) -> Result<bool> {
        Ok(!self.store.pending(1)?.is_empty())
    }
}
