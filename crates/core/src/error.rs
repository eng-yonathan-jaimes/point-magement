use crate::event::EventId;

/// Every fallible operation in the core crate returns this.
///
/// Platform shells map it across their own boundary: UniFFI turns it into a
/// Kotlin sealed class, wasm-bindgen into a thrown JS error.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("storage failure: {0}")]
    Storage(String),

    #[error("could not encode {what} to MessagePack: {source}")]
    Encode {
        what: &'static str,
        #[source]
        source: rmp_serde::encode::Error,
    },

    #[error("could not decode {what} from MessagePack: {source}")]
    Decode {
        what: &'static str,
        #[source]
        source: rmp_serde::decode::Error,
    },

    /// An event arrived that refers to a member the log has never seen.
    #[error("event {event} targets unknown member {member}")]
    UnknownStream { event: EventId, member: String },

    /// The ledger refuses to go negative; spending more than the balance is a
    /// domain error, not a storage one.
    #[error("member {member} has {balance} points, cannot spend {requested}")]
    InsufficientPoints {
        member: String,
        balance: i64,
        requested: i64,
    },

    #[error("{0}")]
    Invalid(String),
}

pub type Result<T, E = Error> = core::result::Result<T, E>;
