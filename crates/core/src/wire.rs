//! Wire format.
//!
//! Everything crossing a network boundary is MessagePack, encoded with named
//! fields. Named costs a few bytes per message against positional arrays and
//! buys the ability to add an optional field without breaking a client that
//! has not shipped yet, which on mobile is the difference between a rollout
//! and a forced upgrade.
//!
//! The content type is `application/msgpack`.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::event::{DeviceId, Event, EventId, SequencedEvent};
use crate::id::Seq;

/// Media type sent and accepted by every sync endpoint.
pub const CONTENT_TYPE: &str = "application/msgpack";

/// Largest batch a client may push in one request.
pub const MAX_PUSH_BATCH: usize = 500;

/// Largest batch the server will return from a pull.
pub const MAX_PULL_BATCH: u16 = 500;

/// Encode a value as MessagePack with named fields.
pub fn encode<T: Serialize>(what: &'static str, value: &T) -> Result<Vec<u8>> {
    rmp_serde::to_vec_named(value).map_err(|source| Error::Encode { what, source })
}

/// Decode MessagePack produced by [`encode`].
pub fn decode<T: for<'de> Deserialize<'de>>(what: &'static str, bytes: &[u8]) -> Result<T> {
    rmp_serde::from_slice(bytes).map_err(|source| Error::Decode { what, source })
}

/// Client to server: here is everything I recorded while you were not looking.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushRequest {
    pub device: DeviceId,
    /// In local log order. At most [`MAX_PUSH_BATCH`] entries.
    pub events: Vec<Event>,
}

/// Server to client: what happened to each event you sent.
///
/// A push is idempotent. Re-sending an event the server already holds lands
/// it in `duplicates`, not `rejected`, so a client that lost the response to
/// a successful push can simply send again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushResponse {
    pub accepted: Vec<EventId>,
    pub duplicates: Vec<EventId>,
    pub rejected: Vec<Rejection>,
    /// Highest sequence the server holds now. The client pulls from here.
    pub watermark: Seq,
}

/// One event the server refused, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejection {
    pub event: EventId,
    pub code: RejectCode,
    /// Human-readable detail for logs and support, not for parsing.
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RejectCode {
    /// The event targets a member the server has never seen.
    UnknownMember,
    /// Replaying it against server state would break a domain rule, most
    /// often a spend that another device already drew the balance down for.
    ConflictsWithServerState,
    /// Structurally invalid: blank name, zero amount, missing reason.
    Malformed,
    /// The device is not permitted to write for this member.
    Forbidden,
}

/// Client to server: what has happened since I last checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    /// Exclusive lower bound. [`Seq::ORIGIN`] means "send me everything".
    pub after: Seq,
    /// Clamped server-side to [`MAX_PULL_BATCH`].
    pub limit: u16,
}

/// Server to client: a page of the global log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullResponse {
    /// Ascending by `seq`, contiguous, starting just after the requested
    /// cursor.
    pub events: Vec<SequencedEvent>,
    /// Highest sequence the server holds, whether or not it fit in this page.
    pub watermark: Seq,
    /// True when more pages remain past the last entry returned.
    pub more: bool,
}

/// Error body returned for a request that failed as a whole, as opposed to
/// individual events inside an otherwise valid push.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// Stable machine-readable token, for example `batch_too_large`.
    pub code: String,
    pub message: String,
}
