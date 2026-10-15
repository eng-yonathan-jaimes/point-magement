//! Shared core for the event points system.
//!
//! Points are decided only on the server, by the SQL functions in
//! `migrations/`. This crate therefore holds no point rules. It holds what
//! the phone and the server must agree on byte for byte:
//!
//! - [`wire`]: the compact MessagePack messages between phone and server.
//! - [`chip`]: sealing and opening the participant code stored on NFC chips
//!   and in QR codes.
//! - [`clock`]: correcting a phone's clock against the server's, because tap
//!   time decides rankings.
//! - [`ids`]: the client-minted scan ids that make retries safe.
//! - [`secret`]: hashing passwords and access codes, on server and phone.
//! - [`outbox`]: the phone's durable queue of scans not yet confirmed by the
//!   server. Behind the `sqlite` feature, which the server does not enable.

pub mod chip;
pub mod clock;
pub mod error;
pub mod ids;
#[cfg(feature = "sqlite")]
pub mod outbox;
pub mod secret;
pub mod wire;

pub use error::{Error, Result};
