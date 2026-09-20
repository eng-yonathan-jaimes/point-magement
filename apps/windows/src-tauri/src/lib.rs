//! Tauri commands for the Windows shell.
//!
//! The same split as the other two shells: Rust owns the data, the host owns
//! the network. Here the host happens to also be Rust, but keeping the
//! boundary in the same shape means the sync logic is the code the other
//! shells already exercise rather than a third variant.
//!
//! The store is not `Sync`-friendly to share across await points, so it sits
//! behind a `Mutex` in Tauri state and every command takes it briefly. The
//! HTTP request in [`sync_now`] happens with the lock released.

// Tauri command handlers take their arguments by value. `State` is a cheap
// handle and the generated invoke shim constructs each argument for the
// call, so there is nothing to borrow from; switching to a reference stops
// the handler from being registrable.
#![allow(clippy::needless_pass_by_value)]

use std::path::PathBuf;
use std::sync::Mutex;

use pm_core::domain::{Command, Member};
use pm_core::store::EventStore;
use pm_core::sync::SyncEngine;
use pm_core::wire::{self, PullResponse, PushResponse, Rejection};
use pm_core::{MemberId, SqliteStore};
use serde::Serialize;
use tauri::{Manager, State};

/// Everything a command can fail with, as seen from the frontend.
#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    #[error("{0}")]
    Domain(#[from] pm_core::Error),

    #[error("could not reach the server: {0}")]
    Network(String),

    #[error("server returned {status}: {body}")]
    Server { status: u16, body: String },

    #[error("{0}")]
    Internal(String),
}

// Tauri needs errors to serialize. A string keeps the frontend contract
// simple; the variant is preserved in the message.
impl Serialize for CommandError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

type CommandResult<T> = Result<T, CommandError>;

/// Managed application state.
pub struct AppState {
    engine: Mutex<SyncEngine<SqliteStore>>,
    http: reqwest::Client,
    server_url: String,
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppState")
            .field("server_url", &self.server_url)
            .finish_non_exhaustive()
    }
}

impl AppState {
    fn with_engine<T>(
        &self,
        f: impl FnOnce(&mut SyncEngine<SqliteStore>) -> CommandResult<T>,
    ) -> CommandResult<T> {
        let mut guard = self.engine.lock().map_err(|_| {
            CommandError::Internal("state lock poisoned by an earlier panic".into())
        })?;
        f(&mut guard)
    }

    /// Validate a command and append the event it produces.
    fn run(&self, cmd: Command) -> CommandResult<String> {
        self.with_engine(|engine| {
            let device = engine.store().device();
            let ledger = engine.store().ledger()?;
            let event = pm_core::decide(&ledger, device, cmd)?;
            let member = event.member;
            engine.store_mut().append_local(&event)?;
            Ok(member.to_string())
        })
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub pushed: usize,
    pub pulled: usize,
    pub rejected: Vec<RejectionReport>,
    pub watermark: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RejectionReport {
    pub event_id: String,
    pub code: String,
    pub detail: String,
}

impl From<&Rejection> for RejectionReport {
    fn from(r: &Rejection) -> Self {
        Self {
            event_id: r.event.to_string(),
            code: format!("{:?}", r.code),
            detail: r.detail.clone(),
        }
    }
}

// ------------------------------------------------------------- commands

#[tauri::command]
fn device_id(state: State<'_, AppState>) -> CommandResult<String> {
    state.with_engine(|e| Ok(e.store().device().to_string()))
}

#[tauri::command]
fn members(state: State<'_, AppState>) -> CommandResult<Vec<Member>> {
    state.with_engine(|e| Ok(e.store().ledger()?.members().cloned().collect()))
}

#[tauri::command]
fn member(state: State<'_, AppState>, id: String) -> CommandResult<Option<Member>> {
    let id = parse_member(&id)?;
    state.with_engine(|e| Ok(e.store().member(id)?))
}

#[tauri::command]
fn has_pending(state: State<'_, AppState>) -> CommandResult<bool> {
    state.with_engine(|e| Ok(e.has_pending()?))
}

#[tauri::command]
fn register(
    state: State<'_, AppState>,
    display_name: String,
    external_ref: Option<String>,
) -> CommandResult<String> {
    state.run(Command::Register {
        display_name,
        external_ref,
    })
}

#[tauri::command]
fn rename(
    state: State<'_, AppState>,
    member: String,
    display_name: String,
) -> CommandResult<String> {
    state.run(Command::Rename {
        member: parse_member(&member)?,
        display_name,
    })
}

#[tauri::command]
fn earn(
    state: State<'_, AppState>,
    member: String,
    amount: u32,
    reason: String,
) -> CommandResult<String> {
    state.run(Command::Earn {
        member: parse_member(&member)?,
        amount,
        reason,
    })
}

#[tauri::command]
fn spend(
    state: State<'_, AppState>,
    member: String,
    amount: u32,
    reason: String,
) -> CommandResult<String> {
    state.run(Command::Spend {
        member: parse_member(&member)?,
        amount,
        reason,
    })
}

#[tauri::command]
fn adjust(
    state: State<'_, AppState>,
    member: String,
    delta: i64,
    reason: String,
) -> CommandResult<String> {
    state.run(Command::Adjust {
        member: parse_member(&member)?,
        delta,
        reason,
    })
}

#[tauri::command]
fn deactivate(
    state: State<'_, AppState>,
    member: String,
    reason: Option<String>,
) -> CommandResult<String> {
    state.run(Command::Deactivate {
        member: parse_member(&member)?,
        reason,
    })
}

/// Push anything queued, then pull until caught up.
///
/// Push happens before pull. Pulling first would fold remote events on top
/// of local ones the server has not seen, and any spend validated against
/// the result would have been checked against a state no server ever held.
#[tauri::command]
async fn sync_now(state: State<'_, AppState>) -> CommandResult<SyncReport> {
    let mut report = SyncReport {
        pushed: 0,
        pulled: 0,
        rejected: Vec::new(),
        watermark: 0,
    };

    // Build the push body under the lock, send it with the lock released.
    if let Some(body) = state.with_engine(|e| {
        Ok(match e.next_push()? {
            None => None,
            Some(req) => Some(wire::encode("PushRequest", &req)?),
        })
    })? {
        let bytes = state.post("/v1/sync/push", body).await?;
        let resp: PushResponse = wire::decode("PushResponse", &bytes)?;
        let outcome = state.with_engine(|e| Ok(e.on_push_response(&resp)?))?;

        report.pushed = outcome.accepted;
        report.rejected = outcome.rejected.iter().map(RejectionReport::from).collect();
    }

    loop {
        let body = state.with_engine(|e| Ok(wire::encode("PullRequest", &e.next_pull()?)?))?;
        let bytes = state.post("/v1/sync/pull", body).await?;
        let resp: PullResponse = wire::decode("PullResponse", &bytes)?;
        let outcome = state.with_engine(|e| Ok(e.on_pull_response(&resp)?))?;

        report.pulled += outcome.applied;
        report.watermark = outcome.watermark.0;

        if !outcome.more {
            break;
        }
    }

    Ok(report)
}

impl AppState {
    async fn post(&self, path: &str, body: Vec<u8>) -> CommandResult<Vec<u8>> {
        let url = format!("{}{path}", self.server_url.trim_end_matches('/'));

        let resp = self
            .http
            .post(&url)
            .header(reqwest::header::CONTENT_TYPE, wire::CONTENT_TYPE)
            .header("x-pm-protocol", pm_core::PROTOCOL_VERSION)
            .body(body)
            .send()
            .await
            .map_err(|e| CommandError::Network(e.to_string()))?;

        let status = resp.status();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| CommandError::Network(e.to_string()))?;

        if !status.is_success() {
            // The error body is MessagePack too; decode it so the operator
            // sees the server's reason rather than a bare status code.
            let detail = wire::decode::<wire::ErrorBody>("ErrorBody", &bytes)
                .map_or_else(|_| "unreadable error body".to_owned(), |e| e.message);
            return Err(CommandError::Server {
                status: status.as_u16(),
                body: detail,
            });
        }

        Ok(bytes.to_vec())
    }
}

fn parse_member(raw: &str) -> CommandResult<MemberId> {
    raw.parse::<MemberId>()
        .map_err(|e| CommandError::Internal(format!("{raw:?} is not a valid member id: {e}")))
}

/// Entry point, called from `main.rs`.
///
/// # Panics
///
/// Panics if the local database cannot be opened. There is no meaningful
/// degraded mode: without the store the app cannot read or record anything.
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let db: PathBuf = dir.join("point.db");

            let store = SqliteStore::open(&db)
                .unwrap_or_else(|e| panic!("could not open {}: {e}", db.display()));

            let server_url = std::env::var("PM_SERVER_URL")
                .unwrap_or_else(|_| "http://localhost:8080".to_owned());

            app.manage(AppState {
                engine: Mutex::new(SyncEngine::new(store)),
                http: reqwest::Client::new(),
                server_url,
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            device_id,
            members,
            member,
            has_pending,
            register,
            rename,
            earn,
            spend,
            adjust,
            deactivate,
            sync_now,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
