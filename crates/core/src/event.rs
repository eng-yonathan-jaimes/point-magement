//! The event log.
//!
//! Everything the app knows is derived by folding these in order. Nothing
//! mutates state directly; a command validates against the current projection
//! and, if it holds, appends one event.

use serde::{Deserialize, Serialize};

pub use crate::id::{DeviceId, EventId, MemberId, Seq};

/// One immutable fact, minted on a device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// Identity and idempotency key. Also carries the creation timestamp.
    pub id: EventId,
    /// The member this fact is about. Events are ordered per member.
    pub member: MemberId,
    /// Which installation minted it, for audit and conflict attribution.
    pub device: DeviceId,
    /// What happened.
    pub body: EventBody,
}

impl Event {
    #[must_use]
    pub fn new(member: MemberId, device: DeviceId, body: EventBody) -> Self {
        Self {
            id: EventId::new(),
            member,
            device,
            body,
        }
    }

    /// When the originating device believed this happened, in milliseconds
    /// since the Unix epoch. Read out of the ULID, so it cannot drift from
    /// the sort order of the id.
    #[must_use]
    pub fn recorded_at_ms(&self) -> u64 {
        self.id.timestamp_ms()
    }

    /// Signed effect on the balance held by the member, zero for events that
    /// do not touch the ledger.
    #[must_use]
    pub fn balance_delta(&self) -> i64 {
        match &self.body {
            EventBody::PointsEarned { amount, .. } => i64::from(*amount),
            EventBody::PointsSpent { amount, .. } => -i64::from(*amount),
            EventBody::PointsAdjusted { delta, .. } => *delta,
            EventBody::MemberRegistered { .. }
            | EventBody::MemberRenamed { .. }
            | EventBody::MemberDeactivated { .. } => 0,
        }
    }
}

/// The closed set of facts the system records.
///
/// Adding a variant is a wire-format change: older clients reject events they
/// cannot name. See `docs/adr/0002-event-versioning.md` before extending it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventBody {
    MemberRegistered {
        display_name: String,
        /// Optional id from whatever system the operator already runs, so a
        /// member can be reconciled against it later.
        external_ref: Option<String>,
    },
    MemberRenamed {
        display_name: String,
    },
    PointsEarned {
        amount: u32,
        reason: String,
    },
    PointsSpent {
        amount: u32,
        reason: String,
    },
    /// Manual correction by an operator. Signed, and always carries a reason
    /// because these are the entries an audit asks about.
    PointsAdjusted {
        delta: i64,
        reason: String,
    },
    MemberDeactivated {
        reason: Option<String>,
    },
}

impl EventBody {
    /// Stable discriminator, used for the SQLite index and for server-side
    /// filtering without decoding the whole payload.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::MemberRegistered { .. } => "member_registered",
            Self::MemberRenamed { .. } => "member_renamed",
            Self::PointsEarned { .. } => "points_earned",
            Self::PointsSpent { .. } => "points_spent",
            Self::PointsAdjusted { .. } => "points_adjusted",
            Self::MemberDeactivated { .. } => "member_deactivated",
        }
    }
}

/// An event after the server has placed it in the global order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SequencedEvent {
    pub seq: Seq,
    pub event: Event,
}
