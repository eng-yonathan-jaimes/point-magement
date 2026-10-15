/// Every fallible operation in the core crate returns this.
///
/// Platform shells map it across their own boundary: UniFFI turns it into a
/// Kotlin exception, the server into an HTTP error body.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("could not encode {what}: {source}")]
    Encode {
        what: &'static str,
        #[source]
        source: rmp_serde::encode::Error,
    },

    #[error("could not decode {what}: {source}")]
    Decode {
        what: &'static str,
        #[source]
        source: rmp_serde::decode::Error,
    },

    /// A chip or QR payload that is not ours, was damaged, or was sealed with
    /// a key this device does not have.
    #[error("chip payload rejected: {0}")]
    Chip(&'static str),

    /// The operating system could not supply random bytes.
    #[error("no randomness available: {0}")]
    Random(String),

    #[error("storage failure: {0}")]
    Storage(String),

    #[error("{0}")]
    Invalid(String),
}

pub type Result<T, E = Error> = core::result::Result<T, E>;
