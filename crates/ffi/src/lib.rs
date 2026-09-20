//! UniFFI surface for the Android shell.
//!
//! Kotlin owns the HTTP client and the lifecycle; this layer owns the data.
//! Sync is exposed as four byte-shuffling calls rather than a single
//! `sync()`, so no async runtime has to cross the FFI boundary: Rust decides
//! what to send, Kotlin sends it with OkHttp on whatever dispatcher it likes,
//! Rust folds the answer back in.
//!
//! Every call takes the object lock, so the whole surface is safe to call
//! from any thread. The calls are short; the long-running part is the HTTP
//! request, which happens on the Kotlin side with no lock held.

// UniFFI-exported methods have to take owned values. The generated
// scaffolding materialises each argument out of the FFI buffer immediately
// before the call, so there is no longer-lived borrow to hand over, and
// switching a parameter to `&str` would simply fail to generate.
#![allow(clippy::needless_pass_by_value)]

use std::sync::{Arc, Mutex, MutexGuard};

use pm_core::domain::{Command, Member};
use pm_core::store::EventStore;
use pm_core::sync::SyncEngine;
use pm_core::wire::{self, PullResponse, PushResponse};
use pm_core::{MemberId, SqliteStore};

uniffi::setup_scaffolding!();

/// Errors crossing into Kotlin.
///
/// Deliberately coarse. Kotlin needs to know whether to retry, whether to
/// show the operator something, or whether this is a bug; the exact Rust
/// error is in the message for the log.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum FfiError {
    /// The request was not valid, for example spending more than the balance.
    /// Showing the message to the operator is appropriate.
    #[error("{message}")]
    Rejected { message: String },

    /// The local database failed. Retrying will not help.
    #[error("storage: {message}")]
    Storage { message: String },

    /// A server response could not be read. Usually a version skew.
    #[error("protocol: {message}")]
    Protocol { message: String },
}

impl From<pm_core::Error> for FfiError {
    fn from(e: pm_core::Error) -> Self {
        let message = e.to_string();
        match e {
            pm_core::Error::Storage(_) => Self::Storage { message },
            pm_core::Error::Encode { .. } | pm_core::Error::Decode { .. } => {
                Self::Protocol { message }
            }
            _ => Self::Rejected { message },
        }
    }
}

/// A member, flattened for Kotlin.
#[derive(Clone, Debug, uniffi::Record)]
pub struct MemberView {
    pub id: String,
    pub display_name: String,
    pub external_ref: Option<String>,
    pub balance: i64,
    pub active: bool,
    pub updated_at_ms: i64,
}

impl From<&Member> for MemberView {
    fn from(m: &Member) -> Self {
        Self {
            id: m.id.to_string(),
            display_name: m.display_name.clone(),
            external_ref: m.external_ref.clone(),
            balance: m.balance,
            active: m.active,
            updated_at_ms: i64::try_from(m.updated_at_ms).unwrap_or(i64::MAX),
        }
    }
}

/// One event the server refused.
#[derive(Clone, Debug, uniffi::Record)]
pub struct RejectionView {
    pub event_id: String,
    /// Matches `pm_core::wire::RejectCode`, as a string so adding a code on
    /// the server does not require an app release to parse the response.
    pub code: String,
    pub detail: String,
}

/// Result of folding a push response in.
#[derive(Clone, Debug, uniffi::Record)]
pub struct PushSummary {
    pub accepted: u32,
    pub duplicates: u32,
    /// Work this device did that the server would not take. These have been
    /// removed locally and the operator has to be told.
    pub rejected: Vec<RejectionView>,
}

/// Result of folding a pull response in.
#[derive(Clone, Debug, uniffi::Record)]
pub struct PullSummary {
    pub applied: u32,
    pub watermark: i64,
    /// True when the server has more pages. Call pull again.
    pub more: bool,
}

/// Handle on the local database and sync state.
#[derive(uniffi::Object)]
pub struct PointClient {
    engine: Mutex<SyncEngine<SqliteStore>>,
}

impl std::fmt::Debug for PointClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PointClient").finish_non_exhaustive()
    }
}

#[uniffi::export]
impl PointClient {
    /// Open or create the database at `db_path`.
    ///
    /// Kotlin should pass a path inside `Context.filesDir`. A path on
    /// external storage will appear to work and then corrupt under WAL,
    /// because the locking primitives SQLite needs are not reliable there.
    #[uniffi::constructor]
    pub fn open(db_path: String) -> Result<Arc<Self>, FfiError> {
        let store = SqliteStore::open(&db_path)?;
        Ok(Arc::new(Self {
            engine: Mutex::new(SyncEngine::new(store)),
        }))
    }

    /// Identity of this installation, stable across restarts.
    pub fn device_id(&self) -> Result<String, FfiError> {
        Ok(self.lock()?.store().device().to_string())
    }

    /// Register a member and return the new id.
    pub fn register(
        &self,
        display_name: String,
        external_ref: Option<String>,
    ) -> Result<String, FfiError> {
        self.run(Command::Register {
            display_name,
            external_ref,
        })
    }

    pub fn rename(&self, member: String, display_name: String) -> Result<String, FfiError> {
        self.run(Command::Rename {
            member: parse_member(&member)?,
            display_name,
        })
    }

    pub fn earn(&self, member: String, amount: u32, reason: String) -> Result<String, FfiError> {
        self.run(Command::Earn {
            member: parse_member(&member)?,
            amount,
            reason,
        })
    }

    pub fn spend(&self, member: String, amount: u32, reason: String) -> Result<String, FfiError> {
        self.run(Command::Spend {
            member: parse_member(&member)?,
            amount,
            reason,
        })
    }

    pub fn adjust(&self, member: String, delta: i64, reason: String) -> Result<String, FfiError> {
        self.run(Command::Adjust {
            member: parse_member(&member)?,
            delta,
            reason,
        })
    }

    pub fn deactivate(&self, member: String, reason: Option<String>) -> Result<String, FfiError> {
        self.run(Command::Deactivate {
            member: parse_member(&member)?,
            reason,
        })
    }

    /// Every member, ordered by id.
    pub fn members(&self) -> Result<Vec<MemberView>, FfiError> {
        let guard = self.lock()?;
        let ledger = guard.store().ledger()?;
        Ok(ledger.members().map(MemberView::from).collect())
    }

    pub fn member(&self, id: String) -> Result<Option<MemberView>, FfiError> {
        let guard = self.lock()?;
        Ok(guard
            .store()
            .member(parse_member(&id)?)?
            .as_ref()
            .map(MemberView::from))
    }

    /// True when this device has events the server has not acknowledged.
    pub fn has_pending(&self) -> Result<bool, FfiError> {
        Ok(self.lock()?.has_pending()?)
    }

    // ------------------------------------------------------- sync plumbing

    /// MessagePack body to POST to `/v1/sync/push`, or null when there is
    /// nothing queued.
    pub fn next_push_body(&self) -> Result<Option<Vec<u8>>, FfiError> {
        let guard = self.lock()?;
        match guard.next_push()? {
            None => Ok(None),
            Some(req) => Ok(Some(wire::encode("PushRequest", &req)?)),
        }
    }

    /// Fold the response body from `/v1/sync/push` back in.
    pub fn on_push_response(&self, body: Vec<u8>) -> Result<PushSummary, FfiError> {
        let resp: PushResponse = wire::decode("PushResponse", &body)?;
        let mut guard = self.lock()?;
        let outcome = guard.on_push_response(&resp)?;

        Ok(PushSummary {
            accepted: u32::try_from(outcome.accepted).unwrap_or(u32::MAX),
            duplicates: u32::try_from(outcome.duplicates).unwrap_or(u32::MAX),
            rejected: outcome
                .rejected
                .iter()
                .map(|r| RejectionView {
                    event_id: r.event.to_string(),
                    code: format!("{:?}", r.code),
                    detail: r.detail.clone(),
                })
                .collect(),
        })
    }

    /// MessagePack body to POST to `/v1/sync/pull`.
    pub fn next_pull_body(&self) -> Result<Vec<u8>, FfiError> {
        let guard = self.lock()?;
        Ok(wire::encode("PullRequest", &guard.next_pull()?)?)
    }

    /// Fold the response body from `/v1/sync/pull` back in.
    pub fn on_pull_response(&self, body: Vec<u8>) -> Result<PullSummary, FfiError> {
        let resp: PullResponse = wire::decode("PullResponse", &body)?;
        let mut guard = self.lock()?;
        let outcome = guard.on_pull_response(&resp)?;

        Ok(PullSummary {
            applied: u32::try_from(outcome.applied).unwrap_or(u32::MAX),
            watermark: outcome.watermark.0,
            more: outcome.more,
        })
    }
}

impl PointClient {
    fn lock(&self) -> Result<MutexGuard<'_, SyncEngine<SqliteStore>>, FfiError> {
        // A poisoned lock means a previous call panicked while holding it.
        // The store is transactional, so the database is intact, but this
        // process is not trustworthy; surface it instead of papering over it.
        self.engine.lock().map_err(|_| FfiError::Storage {
            message: "client lock is poisoned after an earlier panic".to_owned(),
        })
    }

    /// Validate a command, append the event it produces, and return the id
    /// of the member it touched.
    fn run(&self, cmd: Command) -> Result<String, FfiError> {
        let mut guard = self.lock()?;
        let device = guard.store().device();
        let ledger = guard.store().ledger()?;
        let event = pm_core::decide(&ledger, device, cmd)?;
        let member = event.member;
        guard.store_mut().append_local(&event)?;
        Ok(member.to_string())
    }
}

fn parse_member(raw: &str) -> Result<MemberId, FfiError> {
    raw.parse::<MemberId>().map_err(|e| FfiError::Rejected {
        message: format!("{raw:?} is not a valid member id: {e}"),
    })
}
