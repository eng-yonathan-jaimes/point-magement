# Development

Written for engineers joining this repo who have not set up the toolchain yet.

## Prerequisites

| Tool | Why | Install |
| --- | --- | --- |
| Rust 1.98.1 | Pinned in `rust-toolchain.toml`; rustup installs it and the Android targets on first use | `winget install Rustlang.Rustup` |
| MSVC C++ build tools | Rust links through `link.exe` on Windows, and SQLite is compiled from C | `winget install Microsoft.VisualStudio.2022.BuildTools --override "--add Microsoft.VisualStudio.Workload.VCTools"` |
| PostgreSQL 18 | The server and every point rule | `winget install PostgreSQL.PostgreSQL.18` |
| Node 20+ | Admin panel and desktop app | `winget install OpenJS.NodeJS.LTS` |
| JDK 17 | Gradle and the Android build | `winget install EclipseAdoptium.Temurin.17.JDK` |
| Android SDK 36 and NDK 27 | Android app | Android Studio, or `sdkmanager --install "ndk;27.2.12479018"` |
| `cargo-ndk` | Cross-compiles the Rust core for Android | `cargo install cargo-ndk` |

### A Windows trap

If you run `cargo` from Git Bash, `/usr/bin/link` from coreutils shadows MSVC's
`link.exe` and every build fails with `link: extra operand`. Run cargo from
PowerShell, or put the MSVC tools ahead of `/usr/bin` on `PATH`.

## Local settings

Copy `.env.example` to `.env` and fill it in. `.env` is gitignored. The server
and the database tests read `DATABASE_URL` from it.

The database named in `DATABASE_URL` must exist, and its user must be able to
create databases, because each database test runs in a fresh one:

```sh
psql -U postgres -c "CREATE DATABASE point_management"
```

## Two workspaces

`crates/server` has its own lockfile, because sqlx and rusqlite cannot share
one; see [adr/0004](adr/0004-separate-server-workspace.md).

```sh
cargo test --workspace --all-features                  # core and phone layer
cargo test --manifest-path crates/server/Cargo.toml    # server and database
```

A change in `crates/core` needs both: the server builds it without the phone
outbox, and the phone layer builds it with it.

Both must stay clean under:

```sh
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo clippy --manifest-path crates/server/Cargo.toml --all-targets -- -D warnings
```

## The database

The schema and every point rule are in `migrations/`: `0001_schema.sql` has
most of them, and each later file changes them in order. The server applies
migrations when it starts.

`crates/server/tests/db_functions.rs` tests the rules against a real
PostgreSQL. Each test ends by calling `check_invariants()`, which returns
nothing when the ledger, cached totals and rankings agree. The same function
can be run by hand during the event:

```sql
SELECT * FROM check_invariants();
```

`docs/schema.sql` is the organiser's original design, kept for reference. The
migration is the source of truth.

## Server

```sh
cargo run --manifest-path crates/server/Cargo.toml
```

It listens on `BIND_ADDR` from `.env`. It needs `CHIP_KEY` there too: 64 hex
characters, generated once with `openssl rand -hex 32`.

A fresh database has no users. Create the first admin, who then creates
everyone else from the admin panel:

```sh
PM_ADMIN_PASSWORD='at-least-8-chars' cargo run --manifest-path crates/server/Cargo.toml -- create-admin admin
```

On the event's server the migrations run separately, as the database owner,
with `pm-server migrate`, and the API logs in as a restricted role that can
change points only through the point functions (migration 0007). Setting
`MIGRATE_ON_START=false` stops the server migrating as it starts. All of
that is set up by `deploy/docker-compose.yml`; see deploy/README.md.

### Live updates

Every client keeps `GET /v1/events` open, a server-sent event stream. After
each successful change the server sends the names of what it touched
(`churches`, `participants`, `schedule`, `activity`, `teams`, `scores`,
`users`), and each open screen reloads just those parts, so nothing needs a
manual refresh. Notices carry no data. Which paths publish which topics is
one table in `crates/server/src/events.rs`; a new endpoint is covered by its
path, and a new section of the API needs a line there.

The rule for every screen, on every platform: it listens to the topic of
**everything it shows**, not just its main subject. A participant list shows
point totals, so it needs `scores` as well as `participants`. Web pages
subscribe with `onChange` or `liveLoad` (`apps/web/src/lib/live.ts`), phone
admin screens with `ReloadOn` (`ui/Parts.kt`), and the phone's own loops in
`Controller.onChanged`.

Each reload is told which topics changed since the last one (`all` the
first time and after a reconnection), so a screen can fetch less. A
participant's points history, open while every scan anywhere sends
`scores`, fetches only the rows newer than its newest
(`/v1/participants/{id}/history?after=…&revision=…`), and everything again
after `schedule` or `users`, whose names its rows show. The server answers
in full by itself when rows already sent have changed: a cancelled scan or
a wiped activity moves the `revision` (migration 0009).

## Admin panel and desktop app

```sh
cd apps/web && npm install && npm run dev        # browser, port 5173
cd apps/windows && npm install && npm run dev    # same panel in a desktop window
```

The panel talks to `VITE_API_URL`, default `http://localhost:8080`. The
public leaderboard is at `#/tablero` and needs no login.

### The Windows installer

The installed app has no address bar to say where the server is, so the
address is fixed when it is built:

```sh
cd apps/windows
VITE_API_URL=https://puntos.example.org npx tauri build
```

This writes an MSI and a setup `.exe` under `target/release/bundle/`. The
app's content security policy allows any `https:` server and
`http://localhost:8080`; a plain-`http` test server elsewhere, such as a
PC on the local network, must be added to `connect-src` for that build
with `--config`, rather than loosening the committed policy.

`npm run build` type-checks, runs the codec test, then builds. The codec test
decodes real messages that Rust encoded (`src/wire-fixtures.json`) and must
re-encode them byte for byte. After changing a wire type, regenerate them:

```sh
PM_UPDATE_FIXTURES=1 cargo test -p pm-core
```

and update `src/wire-schema.json`; a Rust test fails until both are current.

## Android

The app needs the server address and the same chip key as the server. Put
them in `apps/android/local.properties`, which is gitignored:

```properties
pm.serverUrl=http://10.0.2.2:8080
pm.chipKey=<the CHIP_KEY from .env>
pm.chipKeyVersion=1
```

`10.0.2.2` is the host machine as seen from the emulator; use the server's
LAN address for a real phone. Plain HTTP works only in debug builds.

Set `ANDROID_HOME` and `ANDROID_NDK_HOME`, then:

```sh
cd apps/android
./gradlew assembleDebug
```

Gradle compiles `crates/ffi` with `cargo-ndk`, then generates the Kotlin
bindings from the compiled library. Debug builds target `arm64-v8a` only;
release builds all three ABIs.

While the app is off screen it locks and stops everything that only keeps
the screen current: the activity check, the name list, the team board and
the change stream. The queue of scans keeps going out, since a scan that
arrives after its ranking froze gets the default points. Everything is
checked again the moment the app comes back.

To prepare shirts, log in on the phone as someone with the "Registrar
participantes" permission and use "Grabar chip de camiseta" in "Personas".

### The release app for the event

Release builds are signed, shrunk, speak HTTPS only, and carry all three
ABIs. The signing key lives outside the repository (on the development PC,
`C:\Users\Developer\llaves\puntos-release.jks`); its path and passwords go
in `local.properties`:

```properties
pm.serverUrl=https://puntos.example.org
pm.release.storeFile=C:/Users/Developer/llaves/puntos-release.jks
pm.release.storePassword=…
pm.release.keyAlias=puntos
pm.release.keyPassword=…
```

**Back up the key file and its passwords** somewhere safe: phones that have
the app accept an update only if it is signed with the same key. Then:

```sh
./gradlew assembleRelease     # app/build/outputs/apk/release/app-release.apk
```

The build refuses to start without an `https://` server address, the chip
key, or the signing key, rather than producing an app that fails on the day.
A release cannot be installed over a debug build (different keys): uninstall
the debug app from a phone first.

### A Windows editing trap

Do not edit repo files through PowerShell `Get-Content` and `Set-Content`.
Windows PowerShell 5.1 reads UTF-8 as Windows-1252 and garbles every accented
character, which in a Spanish-language app is most files.

## Load test

`crates/server/src/bin/loadtest.rs` plays many staff phones against a running
server over real HTTP: new taps, the same shirt again, retries reusing a scan
id, late uploads with earlier tap times, and the activity check every five
seconds. It then ends the activity and checks that every participant was
counted once, that places run without gaps, and `check_invariants()`.

**Never point it at a database holding the event's data.** It imports
participants, creates a stage, a contest and staff users, and starts an
activity. Give it a server and database of its own:

```sh
psql -U postgres -c "CREATE DATABASE pm_load"
# in one terminal: the server under test, on its own port and database
DATABASE_URL=postgres://…/pm_load BIND_ADDR=127.0.0.1:8081 PM_ADMIN_PASSWORD=… \
  cargo run --release --manifest-path crates/server/Cargo.toml -- create-admin admin
DATABASE_URL=postgres://…/pm_load BIND_ADDR=127.0.0.1:8081 \
  cargo run --release --manifest-path crates/server/Cargo.toml
# in another: the phones
cargo run --release --manifest-path crates/server/Cargo.toml --features loadtest --bin loadtest -- \
  --server http://127.0.0.1:8081 --password … --phones 50 --seconds 90 \
  --database-url postgres://…/pm_load
```

It passes when nothing failed, the p95 answer time is under `--p95-ms` (300 by
default), and every rule held. Run it once more on the event's server before
the real data goes in, then start that database again from empty; see
deploy/README.md.

## What is verified

- Core and phone layer: 52 tests, including a 50-byte budget for one scan,
  chip tamper detection, outbox durability, the offline name list, the
  phone's admin-screen codecs and its server clock.
- Database rules: 27 tests against PostgreSQL 18, including late-scan
  re-ranking, the ranking freeze, concurrent retries, ten phones at once,
  wiping an activity's points (`migrations/0003_wipe_activity.sql`), and
  shirt numbers typed on the phone, kept apart as `typed` for the audit, and
  a change by hand sent twice at once counting once.
- API: 31 tests over HTTP covering login, permissions, participants and
  import from CSV and Excel (numbers given and left blank, churches in any
  case), the schedule, deleting and resetting contests, live control,
  scanning (a batch recorded in order in one statement), team results, the
  name list, the public leaderboard, change notices reaching every open
  stream, points by hand, cancelling a scan, a participant's history loaded
  in full and then only what is new, logging out a lost phone, the audit
  history, and the event summary and its Excel export, opened back with
  calamine, and the whole event run through the restricted database role of
  the server.
- Admin panel: type-checked, and its codec proven against Rust with 14 tests.
- The server binary, run for real: login, CORS, Brotli compression and the
  protocol guard answer correctly over HTTP.
- Everything is clippy-clean and formatted; the APK builds.

The app has run on a real phone (Android 15) since 2026-10-14. Not yet
exercised: reading or writing real NFC tags, the camera QR path, and the
admin panel clicked through in a browser.
