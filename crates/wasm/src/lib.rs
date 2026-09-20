//! wasm-bindgen surface for the browser shell.
//!
//! This runs the same [`SqliteStore`] the Windows and Android shells run.
//! rusqlite builds for `wasm32-unknown-unknown` against sqlite-wasm-rs, and
//! the database file lives in the Origin Private File System through the
//! SyncAccessHandle pool VFS.
//!
//! # This module must run in a Web Worker
//!
//! OPFS `createSyncAccessHandle` is only available off the main thread. On
//! the main thread [`init_storage`] will fail, and every store call after it
//! would block the UI thread anyway. The shell in `apps/web` loads this
//! inside a dedicated worker and talks to it by message.
//!
//! # Order of operations
//!
//! ```js
//! await init();              // wasm-bindgen module init
//! await initStorage();       // registers the OPFS VFS
//! const client = new PointClient("point.db");
//! ```
//!
//! Constructing a client before `initStorage` resolves opens the database on
//! the in-memory VFS instead, which works and then silently loses everything
//! on reload. The constructor guards against it.

// Everything here is wasm-only. On a host target the crate compiles to
// nothing, so `cargo check` over the workspace stays green without a
// wasm toolchain.
#![cfg(target_family = "wasm")]

use std::cell::Cell;

use pm_core::domain::Command;
use pm_core::store::EventStore;
use pm_core::sync::SyncEngine;
use pm_core::wire::{self, PullResponse, PushResponse};
use pm_core::{MemberId, SqliteStore};
use wasm_bindgen::prelude::*;

/// Name the VFS registers under, and the one the store opens against.
const VFS_NAME: &str = "opfs-sahpool";

/// OPFS directory holding the pool metadata and the backing files.
const VFS_DIRECTORY: &str = ".point-management";

thread_local! {
    /// Whether [`init_storage`] has completed on this worker.
    static STORAGE_READY: Cell<bool> = const { Cell::new(false) };
}

/// Install the panic hook so a Rust panic shows up as a readable console
/// trace rather than `unreachable executed`.
#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
}

/// Register the OPFS-backed VFS and make it the default.
///
/// Idempotent: calling it twice returns the existing pool. Must resolve
/// before any [`PointClient`] is constructed.
#[wasm_bindgen(js_name = initStorage)]
pub async fn init_storage() -> Result<(), JsError> {
    let cfg = sqlite_wasm_vfs::sahpool::OpfsSAHPoolCfgBuilder::new()
        .vfs_name(VFS_NAME)
        .directory(VFS_DIRECTORY)
        // Never wipe on init. The default is already false; it is spelled
        // out because flipping it silently destroys every local event that
        // has not been pushed.
        .clear_on_init(false)
        .build();

    sqlite_wasm_vfs::sahpool::install::<sqlite_wasm_rs::WasmOsCallback>(&cfg, true)
        .await
        .map_err(|e| JsError::new(&format!("could not install the OPFS VFS: {e}")))?;

    STORAGE_READY.with(|r| r.set(true));
    Ok(())
}

/// Handle on the local database and sync state.
///
/// Single-threaded, like everything else in a worker, so no lock is needed.
#[wasm_bindgen]
pub struct PointClient {
    engine: SyncEngine<SqliteStore>,
}

impl std::fmt::Debug for PointClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The engine holds a live SQLite connection; there is nothing useful
        // to print and plenty to accidentally leak.
        f.debug_struct("PointClient").finish_non_exhaustive()
    }
}

#[wasm_bindgen]
impl PointClient {
    /// Open or create `file_name` in the OPFS pool.
    #[wasm_bindgen(constructor)]
    pub fn new(file_name: &str) -> Result<PointClient, JsError> {
        if !STORAGE_READY.with(Cell::get) {
            return Err(JsError::new(
                "initStorage() must resolve before constructing a PointClient; \
                 otherwise the database would open in memory and be lost on reload",
            ));
        }

        let store = SqliteStore::open(file_name).map_err(js_err)?;
        Ok(Self {
            engine: SyncEngine::new(store),
        })
    }

    /// Identity of this browser profile, stable across reloads.
    #[wasm_bindgen(js_name = deviceId)]
    pub fn device_id(&self) -> String {
        self.engine.store().device().to_string()
    }

    pub fn register(
        &mut self,
        display_name: String,
        external_ref: Option<String>,
    ) -> Result<String, JsError> {
        self.run(Command::Register {
            display_name,
            external_ref,
        })
    }

    pub fn rename(&mut self, member: &str, display_name: String) -> Result<String, JsError> {
        self.run(Command::Rename {
            member: parse_member(member)?,
            display_name,
        })
    }

    pub fn earn(&mut self, member: &str, amount: u32, reason: String) -> Result<String, JsError> {
        self.run(Command::Earn {
            member: parse_member(member)?,
            amount,
            reason,
        })
    }

    pub fn spend(&mut self, member: &str, amount: u32, reason: String) -> Result<String, JsError> {
        self.run(Command::Spend {
            member: parse_member(member)?,
            amount,
            reason,
        })
    }

    pub fn adjust(&mut self, member: &str, delta: i64, reason: String) -> Result<String, JsError> {
        self.run(Command::Adjust {
            member: parse_member(member)?,
            delta,
            reason,
        })
    }

    pub fn deactivate(&mut self, member: &str, reason: Option<String>) -> Result<String, JsError> {
        self.run(Command::Deactivate {
            member: parse_member(member)?,
            reason,
        })
    }

    /// Every member, as an array of plain objects.
    pub fn members(&self) -> Result<JsValue, JsError> {
        let ledger = self.engine.store().ledger().map_err(js_err)?;
        let list: Vec<_> = ledger.members().cloned().collect();
        serde_wasm_bindgen::to_value(&list).map_err(|e| JsError::new(&e.to_string()))
    }

    /// One member, or `undefined`.
    pub fn member(&self, id: &str) -> Result<JsValue, JsError> {
        let found = self
            .engine
            .store()
            .member(parse_member(id)?)
            .map_err(js_err)?;
        serde_wasm_bindgen::to_value(&found).map_err(|e| JsError::new(&e.to_string()))
    }

    /// True when this device has events the server has not acknowledged.
    #[wasm_bindgen(js_name = hasPending)]
    pub fn has_pending(&self) -> Result<bool, JsError> {
        self.engine.has_pending().map_err(js_err)
    }

    // ------------------------------------------------------- sync plumbing
    //
    // JavaScript owns `fetch`. These hand it the bytes to send and take the
    // bytes that come back, so the protocol logic stays in Rust and the
    // network stays in the host, exactly as on Android.

    /// Body to POST to `/v1/sync/push`, or `undefined` when nothing is
    /// queued.
    #[wasm_bindgen(js_name = nextPushBody)]
    pub fn next_push_body(&self) -> Result<Option<Vec<u8>>, JsError> {
        match self.engine.next_push().map_err(js_err)? {
            None => Ok(None),
            Some(req) => Ok(Some(wire::encode("PushRequest", &req).map_err(js_err)?)),
        }
    }

    /// Fold the `/v1/sync/push` response back in.
    #[wasm_bindgen(js_name = onPushResponse)]
    pub fn on_push_response(&mut self, body: &[u8]) -> Result<JsValue, JsError> {
        let resp: PushResponse = wire::decode("PushResponse", body).map_err(js_err)?;
        let outcome = self.engine.on_push_response(&resp).map_err(js_err)?;
        serde_wasm_bindgen::to_value(&PushSummary {
            accepted: outcome.accepted,
            duplicates: outcome.duplicates,
            rejected: outcome
                .rejected
                .iter()
                .map(|r| RejectionSummary {
                    event_id: r.event.to_string(),
                    code: format!("{:?}", r.code),
                    detail: r.detail.clone(),
                })
                .collect(),
        })
        .map_err(|e| JsError::new(&e.to_string()))
    }

    /// Body to POST to `/v1/sync/pull`.
    #[wasm_bindgen(js_name = nextPullBody)]
    pub fn next_pull_body(&self) -> Result<Vec<u8>, JsError> {
        let req = self.engine.next_pull().map_err(js_err)?;
        wire::encode("PullRequest", &req).map_err(js_err)
    }

    /// Fold the `/v1/sync/pull` response back in.
    #[wasm_bindgen(js_name = onPullResponse)]
    pub fn on_pull_response(&mut self, body: &[u8]) -> Result<JsValue, JsError> {
        let resp: PullResponse = wire::decode("PullResponse", body).map_err(js_err)?;
        let outcome = self.engine.on_pull_response(&resp).map_err(js_err)?;
        serde_wasm_bindgen::to_value(&PullSummary {
            applied: outcome.applied,
            watermark: outcome.watermark.0,
            more: outcome.more,
        })
        .map_err(|e| JsError::new(&e.to_string()))
    }
}

impl PointClient {
    fn run(&mut self, cmd: Command) -> Result<String, JsError> {
        let device = self.engine.store().device();
        let ledger = self.engine.store().ledger().map_err(js_err)?;
        let event = pm_core::decide(&ledger, device, cmd).map_err(js_err)?;
        let member = event.member;
        self.engine
            .store_mut()
            .append_local(&event)
            .map_err(js_err)?;
        Ok(member.to_string())
    }
}

#[derive(serde::Serialize)]
struct PushSummary {
    accepted: usize,
    duplicates: usize,
    rejected: Vec<RejectionSummary>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RejectionSummary {
    event_id: String,
    code: String,
    detail: String,
}

#[derive(serde::Serialize)]
struct PullSummary {
    applied: usize,
    watermark: i64,
    more: bool,
}

fn parse_member(raw: &str) -> Result<MemberId, JsError> {
    raw.parse::<MemberId>()
        .map_err(|e| JsError::new(&format!("{raw:?} is not a valid member id: {e}")))
}

fn js_err(e: pm_core::Error) -> JsError {
    JsError::new(&e.to_string())
}
