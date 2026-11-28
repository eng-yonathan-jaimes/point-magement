# Gestión de Puntos

Points tracking for a multi-day church event. Staff phones scan NFC chips in
participants' shirts, helpers enter team results by hand, and a public
leaderboard shows the totals. All user-facing text is in Spanish.

The requirements are in [docs/coding_agent_prompt.md](docs/coding_agent_prompt.md).
Every decision taken with the organiser, and the build plan, are in
[docs/implementation_plan.md](docs/implementation_plan.md).

## Layout

| Path | What it is |
| --- | --- |
| `migrations/` | The PostgreSQL schema and **every point rule**, as SQL functions. |
| `crates/server` | axum API over those functions. Its own Cargo workspace; see ADR 0004. |
| `crates/core` | Shared by phone and server: wire format, chip codec, clock correction, the phone's outbox. |
| `crates/ffi` | UniFFI layer the Android app calls. |
| `apps/android` | Staff app: scanning and team results. Kotlin and Jetpack Compose. |
| `apps/web` | Admin panel and public leaderboard. |
| `apps/windows` | The admin panel in a Tauri desktop window. |
| `docs/adr` | Why things are the way they are. |

## How it works

- **The server decides every point.** Scans, team results, manual changes and
  cancellations all go through SQL functions in `migrations/`, each in one
  transaction. The ledger `point_audit` is the source of truth. See ADR 0005.
- **The admin runs the event live.** One activity runs at a time, started and
  ended with "Iniciar ahora" and "Terminar ahora". Every scan and result goes
  to the running activity automatically.
- **Two kinds of activity.** In a scan activity staff scan shirts and each
  person earns points. In a team activity staff enter one result per team,
  and every member gets the full points.
- **Rankings follow tap time.** A late scan from a slow phone can move others
  down, with a visible correction. See ADR 0006.
- **Phones record first.** Every tap is saved on the phone before any network
  call, then sent. Retries reuse the same id, so nothing counts twice.
- **Small messages.** Compact MessagePack keeps one scan near 45 bytes for slow
  connections. See ADR 0007.

## Getting started

Setup, prerequisites and per-platform commands are in
[docs/development.md](docs/development.md). Once the event's server runs on
the VPS, [docs/local_server.md](docs/local_server.md) covers working on
your PC beside it and sending changes up. The short version:

```sh
cargo test --workspace --all-features                  # core, phone layer
cargo test --manifest-path crates/server/Cargo.toml    # server + database rules
cargo run  --manifest-path crates/server/Cargo.toml    # the API
```

## Status

Phases 0 to 3 of the plan are built and tested, and most of Phase 4: the
database and its rules, the API, the admin panel, the desktop app and the
Android app, which runs on a real phone. What remains before the event is
setting up the server, building the apps against its address, and the venue
tests with real tags; see Phase 4 in docs/implementation_plan.md.
