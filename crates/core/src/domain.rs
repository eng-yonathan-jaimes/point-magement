//! Projections and commands.
//!
//! A projection is a fold over the log. A command reads the projection,
//! decides whether the request is legal, and returns the event to append.
//! Commands never write; the caller appends what they return. That split is
//! what lets the same logic run on a device and be re-checked on the server.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::event::{DeviceId, Event, EventBody, MemberId};

/// Current state of one member, folded from their events.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub id: MemberId,
    pub display_name: String,
    pub external_ref: Option<String>,
    pub balance: i64,
    pub active: bool,
    /// Milliseconds since the Unix epoch of the most recent event applied.
    pub updated_at_ms: u64,
}

/// In-memory fold of the whole log.
///
/// The SQLite and Postgres stores keep the same numbers in a table so a cold
/// start does not have to replay everything. This type is the reference
/// implementation both of those are checked against.
#[derive(Clone, Debug, Default)]
pub struct Ledger {
    members: BTreeMap<MemberId, Member>,
}

impl Ledger {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn get(&self, id: MemberId) -> Option<&Member> {
        self.members.get(&id)
    }

    pub fn members(&self) -> impl Iterator<Item = &Member> {
        self.members.values()
    }

    #[must_use]
    pub fn balance(&self, id: MemberId) -> i64 {
        self.members.get(&id).map_or(0, |m| m.balance)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.members.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// Insert an already-folded member.
    ///
    /// Used by stores that keep the projection in a table: they load the one
    /// member an incoming event touches and fold onto that, rather than
    /// replaying the whole log for every append.
    pub fn seed(&mut self, member: Member) {
        self.members.insert(member.id, member);
    }

    /// Fold one event in.
    ///
    /// Applying assumes the caller has already rejected duplicate event ids.
    /// It deliberately does not re-run command validation: a past event is a
    /// fact even if the rule that allowed it has since changed.
    pub fn apply(&mut self, event: &Event) -> Result<()> {
        let at = event.recorded_at_ms();

        if let EventBody::MemberRegistered {
            display_name,
            external_ref,
        } = &event.body
        {
            self.members.entry(event.member).or_insert(Member {
                id: event.member,
                display_name: display_name.clone(),
                external_ref: external_ref.clone(),
                balance: 0,
                active: true,
                updated_at_ms: at,
            });
            return Ok(());
        }

        let member = self
            .members
            .get_mut(&event.member)
            .ok_or_else(|| Error::UnknownStream {
                event: event.id,
                member: event.member.to_string(),
            })?;

        match &event.body {
            EventBody::MemberRegistered { .. } => unreachable!("handled above"),
            EventBody::MemberRenamed { display_name } => {
                member.display_name.clone_from(display_name);
            }
            EventBody::PointsEarned { amount, .. } => {
                member.balance += i64::from(*amount);
            }
            EventBody::PointsSpent { amount, .. } => {
                member.balance -= i64::from(*amount);
            }
            EventBody::PointsAdjusted { delta, .. } => {
                member.balance += *delta;
            }
            EventBody::MemberDeactivated { .. } => {
                member.active = false;
            }
        }

        member.updated_at_ms = at;
        Ok(())
    }

    /// Fold a batch in log order.
    pub fn apply_all<'a>(&mut self, events: impl IntoIterator<Item = &'a Event>) -> Result<()> {
        for e in events {
            self.apply(e)?;
        }
        Ok(())
    }
}

/// What a caller asks for. Validated against a [`Ledger`] into an [`Event`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    Register {
        display_name: String,
        external_ref: Option<String>,
    },
    Rename {
        member: MemberId,
        display_name: String,
    },
    Earn {
        member: MemberId,
        amount: u32,
        reason: String,
    },
    Spend {
        member: MemberId,
        amount: u32,
        reason: String,
    },
    Adjust {
        member: MemberId,
        delta: i64,
        reason: String,
    },
    Deactivate {
        member: MemberId,
        reason: Option<String>,
    },
}

/// Check a command against current state and produce the event to append.
///
/// The device runs this before writing locally, and the server runs it again
/// on push. A device that has been offline can therefore produce an event the
/// server later rejects. That is the intended trade: the device stays usable
/// and the conflict surfaces at sync time rather than being silently kept.
pub fn decide(ledger: &Ledger, device: DeviceId, cmd: Command) -> Result<Event> {
    let (member, body) = match cmd {
        Command::Register {
            display_name,
            external_ref,
        } => (
            MemberId::new(),
            EventBody::MemberRegistered {
                display_name: validate_name(&display_name)?,
                external_ref,
            },
        ),

        Command::Rename {
            member,
            display_name,
        } => {
            require_active(ledger, member)?;
            (
                member,
                EventBody::MemberRenamed {
                    display_name: validate_name(&display_name)?,
                },
            )
        }

        Command::Earn {
            member,
            amount,
            reason,
        } => {
            require_active(ledger, member)?;
            require_positive(amount)?;
            (member, EventBody::PointsEarned { amount, reason })
        }

        Command::Spend {
            member,
            amount,
            reason,
        } => {
            let balance = require_active(ledger, member)?.balance;
            require_positive(amount)?;
            let requested = i64::from(amount);
            if balance < requested {
                return Err(Error::InsufficientPoints {
                    member: member.to_string(),
                    balance,
                    requested,
                });
            }
            (member, EventBody::PointsSpent { amount, reason })
        }

        Command::Adjust {
            member,
            delta,
            reason,
        } => {
            require_active(ledger, member)?;
            if delta == 0 {
                return Err(Error::Invalid("adjustment of zero has no effect".into()));
            }
            if reason.trim().is_empty() {
                return Err(Error::Invalid("adjustments require a reason".into()));
            }
            (member, EventBody::PointsAdjusted { delta, reason })
        }

        Command::Deactivate { member, reason } => {
            require_active(ledger, member)?;
            (member, EventBody::MemberDeactivated { reason })
        }
    };

    Ok(Event::new(member, device, body))
}

/// Re-check an event that already exists against current state.
///
/// [`decide`] answers "may this happen"; `admit` answers "may this, which
/// already happened somewhere else, be accepted here". The server runs it on
/// every pushed event. The two share their rules deliberately: if they could
/// drift, a device would be able to write something the server would take
/// but the device itself would have refused, or the reverse.
pub fn admit(ledger: &Ledger, event: &Event) -> Result<()> {
    match &event.body {
        EventBody::MemberRegistered { display_name, .. } => {
            validate_name(display_name)?;
            Ok(())
        }
        EventBody::MemberRenamed { display_name } => {
            require_active(ledger, event.member)?;
            validate_name(display_name)?;
            Ok(())
        }
        EventBody::PointsEarned { amount, .. } => {
            require_active(ledger, event.member)?;
            require_positive(*amount)
        }
        EventBody::PointsSpent { amount, .. } => {
            let balance = require_active(ledger, event.member)?.balance;
            require_positive(*amount)?;
            let requested = i64::from(*amount);
            if balance < requested {
                return Err(Error::InsufficientPoints {
                    member: event.member.to_string(),
                    balance,
                    requested,
                });
            }
            Ok(())
        }
        EventBody::PointsAdjusted { delta, reason } => {
            require_active(ledger, event.member)?;
            if *delta == 0 {
                return Err(Error::Invalid("adjustment of zero has no effect".into()));
            }
            if reason.trim().is_empty() {
                return Err(Error::Invalid("adjustments require a reason".into()));
            }
            Ok(())
        }
        EventBody::MemberDeactivated { .. } => {
            require_active(ledger, event.member)?;
            Ok(())
        }
    }
}

fn require_active(ledger: &Ledger, member: MemberId) -> Result<&Member> {
    let m = ledger
        .get(member)
        .ok_or_else(|| Error::Invalid(format!("no member {member}")))?;
    if !m.active {
        return Err(Error::Invalid(format!("member {member} is deactivated")));
    }
    Ok(m)
}

fn require_positive(amount: u32) -> Result<()> {
    if amount == 0 {
        Err(Error::Invalid("amount must be greater than zero".into()))
    } else {
        Ok(())
    }
}

fn validate_name(raw: &str) -> Result<String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(Error::Invalid("display name cannot be blank".into()));
    }
    if name.chars().count() > 120 {
        return Err(Error::Invalid(
            "display name is longer than 120 characters".into(),
        ));
    }
    Ok(name.to_owned())
}
