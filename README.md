# Point Management

An offline-first point and loyalty ledger. One Rust core, three shells:
Windows (Tauri), Android (Compose over UniFFI), and the browser (wasm).
A single Rust server holds the authoritative log in PostgreSQL.

Devices keep working with no network. They record events locally, sync when
they can, and the server decides who wins when two devices disagree.

## Layout

| Path | What it is |
| --- | --- |
| `crates/core` | Domain, event log, local SQLite store, sync engine. All three shells run this. |
| `crates/server` | axum + sqlx sync server. Its own workspace; see `docs/adr/0004`. |
| `crates/ffi` | UniFFI surface the Android shell binds to. |
| `crates/wasm` | wasm-bindgen surface for the browser shell. |
| `apps/windows` | Tauri 2 desktop shell. |
| `apps/android` | Gradle + Jetpack Compose shell. |
| `apps/web` | Vite + TypeScript shell; the core runs in a Web Worker. |
| `migrations` | PostgreSQL migrations, applied by the server on start. |
| `docs/adr` | Why things are the way they are. |

## How it fits together

Nothing mutates state directly. A command is checked against the current
projection and, if it holds, appends one immutable event. Everything anyone
sees is a fold over those events.

```
command --> decide() --> event --> local log --> push --> server
                                        |                    |
                                   projection            global order
                                                              |
                                        <----- pull ----------+
```

Two details carry most of the weight:

- **Event ids are client-minted ULIDs.** An offline device can keep writing
  without asking anyone for an id, and the id doubles as the idempotency key
  the server dedupes pushes on. A retried push is reported as a duplicate,
  never as a failure.
- **The server re-checks every event.** A device that has been offline can
  produce something that was legal against its own view and is not legal
  against everyone else. That event is rejected, the device discards it and
  rebuilds its projection, and the operator is told. See
  `docs/adr/0001-event-sourced-sync.md`.

The sync engine performs no IO. It turns store state into request bodies and
folds response bodies back in, and each shell supplies its own transport:
reqwest on Windows, OkHttp on Android, `fetch` in the browser.

## Getting started

Prerequisites and per-platform build steps are in
[docs/development.md](docs/development.md).

The short version, once the toolchain is in place:

```sh
# Shared core and the client crates
cargo test --workspace

# Server (separate workspace)
cargo run --manifest-path crates/server/Cargo.toml

# Windows desktop
cd apps/windows && npm install && npm run tauri dev

# Browser
cd apps/web && npm install && npm run dev

# Android
cd apps/android && ./gradlew installDebug
```

## Status

The core, server, FFI and wasm layers compile and the core test suite passes,
including a test for two tills spending the same points while offline. The
three shells are scaffolded and have not been run end to end. See
[docs/development.md](docs/development.md) for what is verified and what is
not.
