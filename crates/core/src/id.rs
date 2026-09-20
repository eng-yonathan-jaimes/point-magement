//! Identifier newtypes.
//!
//! Every id is a ULID minted on the client. Two properties matter here: they
//! are collision-safe without coordinating with the server, so an offline
//! device can keep writing, and they sort by creation time, so the local log
//! has a stable order before the server ever sees it.
//!
//! # Ordering is load-bearing, so minting is not `Ulid::generate`
//!
//! The local log is ordered by event id, and a fold over it has to see a
//! registration before anything that refers to the member. Plain ULID
//! generation only orders by millisecond; two ids minted in the same
//! millisecond get independent random tails and can come out in either
//! order. At the rate a till records events that is not a rare case, it is
//! the common one, and it shows up as a fold failing with `UnknownStream`.
//!
//! So all minting goes through one process-wide monotonic generator, which
//! keeps the previous id and increments its random component when the clock
//! has not moved on. That also covers a clock stepping backwards mid-run.
//!
//! A clock that steps backwards *between* runs is the remaining hole: a
//! fresh generator would happily mint below ids already in the database. The
//! store closes it by calling [`observe`] with the highest id it holds when
//! it opens, which raises a floor no later id may fall below.

use core::fmt;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use ulid::{Generator, Ulid};

/// Monotonic minting state, shared by every id type.
struct Minter {
    generator: Generator,
    /// No id is ever handed out at or below this.
    floor: Ulid,
}

static MINTER: Mutex<Minter> = Mutex::new(Minter {
    generator: Generator::new(),
    floor: Ulid::nil(),
});

fn mint() -> Ulid {
    // A poisoned lock means some other thread panicked mid-mint. The state
    // is a counter, not a resource, so recovering it is safe and is much
    // better than making every subsequent write fail.
    let mut m = MINTER.lock().unwrap_or_else(PoisonError::into_inner);

    let candidate = match m.generator.generate() {
        Ok(u) => u,
        // The random component saturated inside a single millisecond, which
        // takes 2^80 ids. Re-randomising loses monotonicity for one id; the
        // floor check below catches that.
        Err(overflow) => overflow.commit_overflow_random(),
    };

    let next = if candidate > m.floor {
        candidate
    } else {
        // Either the clock went backwards across a restart, or the overflow
        // path above produced something low. Step just past the floor.
        step_past(m.floor)
    };

    m.floor = next;
    next
}

/// Smallest ULID strictly greater than `floor`.
fn step_past(floor: Ulid) -> Ulid {
    match floor.random().checked_add(1) {
        Some(random) => Ulid::from_parts(floor.timestamp_ms(), random),
        // Random part is all ones; roll into the next millisecond.
        None => Ulid::from_parts(floor.timestamp_ms().saturating_add(1), 0),
    }
}

/// Raise the floor to account for an id that already exists.
///
/// Called by a store when it opens, with the highest id it holds. Without
/// it, a device whose clock is corrected backwards between runs would mint
/// ids that sort before events it already has, and the next fold would fail.
pub fn observe(seen: Ulid) {
    let mut m = MINTER.lock().unwrap_or_else(PoisonError::into_inner);
    if seen > m.floor {
        m.floor = seen;
    }
}

macro_rules! ulid_newtype {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Ulid);

        impl $name {
            /// Mint a fresh id from the current clock.
            #[must_use]
            pub fn new() -> Self {
                Self(mint())
            }

            /// Milliseconds since the Unix epoch, read out of the ULID itself.
            #[must_use]
            pub fn timestamp_ms(&self) -> u64 {
                self.0.timestamp_ms()
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!(stringify!($name), "({})"), self.0)
            }
        }

        impl core::str::FromStr for $name {
            type Err = ulid::DecodeError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Ulid::from_string(s).map(Self)
            }
        }

        impl From<Ulid> for $name {
            fn from(u: Ulid) -> Self {
                Self(u)
            }
        }
    };
}

ulid_newtype!(
    /// Primary key of a single event. Doubles as the idempotency key the
    /// server dedupes pushes on.
    EventId
);

ulid_newtype!(
    /// A person holding a point balance.
    MemberId
);

ulid_newtype!(
    /// One installation of the app. Minted once and persisted, so the same
    /// phone keeps its identity across restarts.
    DeviceId
);

/// Server-assigned position in the global log.
///
/// Clients never mint one; it is how a client asks "what happened after the
/// last thing I saw". Starts at 1, so 0 is a safe "I have seen nothing".
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Seq(pub i64);

impl Seq {
    pub const ORIGIN: Self = Self(0);

    #[must_use]
    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

impl fmt::Display for Seq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}
