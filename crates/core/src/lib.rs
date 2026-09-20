//! Shared core for the point management app.
//!
//! Every platform shell is a thin adapter over this crate. Windows reaches it
//! through Tauri commands, Android through UniFFI, the browser through
//! wasm-bindgen. None of them hold business logic; if a rule about points
//! lives anywhere else, it is in the wrong place.
//!
//! # Shape
//!
//! - [`event`] is the log: immutable facts carrying client-minted ULIDs.
//! - [`domain`] folds the log into a projection and validates commands
//!   against it.
//! - [`store`] persists the log and the projection, on SQLite natively and
//!   on OPFS in the browser.
//! - [`wire`] is the MessagePack representation of everything that crosses
//!   the network.
//! - [`sync`] turns store state into requests and responses back into store
//!   state, without performing any IO itself.
//!
//! # Offline behaviour
//!
//! A device records events whether or not it can reach the server, and the
//! server is the arbiter when they disagree. That means a device can do work
//! the server later refuses. The engine surfaces those as rejections rather
//! than hiding them, because a point balance that quietly differs between a
//! till and head office is worse than one that visibly failed.

pub mod domain;
pub mod error;
pub mod event;
pub mod id;
pub mod store;
pub mod sync;
pub mod wire;

pub use domain::{Command, Ledger, Member, admit, decide};
pub use error::{Error, Result};
pub use event::{Event, EventBody, SequencedEvent};
pub use id::{DeviceId, EventId, MemberId, Seq};
pub use store::EventStore;
pub use sync::{PullOutcome, PushOutcome, SyncEngine};

#[cfg(feature = "sqlite")]
pub use store::sqlite::SqliteStore;

/// Wire-format version. Sent as the `x-pm-protocol` header; the server
/// refuses a client that does not match on the major component.
pub const PROTOCOL_VERSION: &str = "1.0";
