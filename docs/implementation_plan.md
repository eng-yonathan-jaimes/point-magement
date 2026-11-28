# Implementation plan: event points-tracking system

Response to `docs/coding_agent_prompt.md`, reviewed against `docs/schema.sql`
and `docs/er_diagram.mermaid`. Updated 2026-09-23 with the answers to every
requirements question. Each phase in section 5 records its status as it is
built.

---

## 0. First, the existing scaffold does not fit this brief

The repo was scaffolded before this brief existed, for a generic offline-first
loyalty ledger. Three of its core decisions contradict the brief:

| Scaffold assumption | What the brief needs |
| --- | --- |
| Devices decide points locally; the server re-checks and may reject. | Points are decided **only** on the server. Scan order and activity are server decisions. |
| Every client keeps a full copy of the log and pulls other devices' events. | Phones only need an outbox of their own scans plus a read-only roster cache. Nobody pulls a global log. |
| Members earn and spend a balance, with ULID ids and its own Postgres schema. | Participants, stages, teams, contests and activities, with integer ids and the attached schema. |

**What stays:** the Rust toolchain, the workspace layout, the axum server
skeleton, the Tauri and Android shell plumbing, CI, and the ULID crate. A ULID
is 128 bits and converts losslessly to the `UUID` that `client_scan_id` expects.
(The ULID crate went later, on 2026-10-15: a scan id is now 16 random bytes,
since nothing needs ids in time order.)

**What gets replaced:** the domain in `crates/core`, the pull side of the sync
engine, the browser wasm and OPFS layer, `migrations/0001_initial.sql`, and
ADRs 0001 and 0003. ADR 0004 (separate server workspace) still holds.

Phase 0 below does this rework before any feature work.

---

## 1. Decisions and open questions

### Decided

| # | Topic | Decision | What it changes |
| --- | --- | --- | --- |
| 1 | Overlapping activities | Never. One activity runs at a time. | The database allows only one running activity. The server picks the activity from the tap time alone. |
| 2 | Ranking in ranked-scan activities | By **tap time**, the moment the phone read the chip. Not by arrival at the server. | A late scan from a slow or offline phone can move others down. See section 3, "Ranking by tap time". |
| 3 | Slow or offline phones | Recording comes first. Showing points can wait. | The phone saves the tap, shows the name at once, and fills in the points when the server answers. Scanning never waits on the network. |
| 4 | Removing points and negative totals | Points are only removed by hand, by an admin or staff with the manual-points permission. A removal larger than the total leaves the participant at zero. | A database check keeps totals at zero or above. The ledger records the amount actually removed, and the admin sees it: "Tenía 5 puntos; se quitaron 5 y quedó en 0." |
| 5 | Repeat scans | Only the first read in an activity earns points. A second read of the same shirt adds nothing and removes nothing. | A cancelled scan still counts as "already scanned". If someone's scan was cancelled by mistake, an admin adds their points by hand. |
| 6 | Team results | Entered by hand during the running team activity, never scanned. Either a finishing position from the contest ladder or a number of points. Every member of the team gets the points individually. One result per team per activity. | New `team_award` table with a uniqueness rule, so a double click or a second staff member cannot award twice. |
| 7 | Size | A few hundred participants, 10 to 20 phones. | Comfortably inside one small VPS. |
| 8 | Connectivity | Venue Wi-Fi or mobile data. | Phones are normally online; offline is the fallback, not the main mode. |
| 9 | Desktop | A desktop app is needed, plus the web. | One admin web frontend, served in the browser and wrapped by Tauri for Windows. Built once. |
| 10 | Tags | My choice. | NTAG216 fabric laundry tags. See section 3, "Chip scheme". |
| 11 | Access code | One per staff member. | Stored on the user, not as a global setting. |
| 12 | Leaderboard privacy | Participant number, first name and last initial, for example "#27 Ana G.". | No document IDs and no full surnames on the public page. |
| 13 | Language | The user experience is in Spanish. | All interface text in Spanish from the first screen. Code and comments stay in English. |
| 14 | Participant numbers | Sequential: 1, 2, 3, up to the last participant. | The system assigns the next free number. Import may supply numbers. The chip code is a random value the system generates. |
| 15 | Event date | In about two months, so late November 2026. | Fixes the schedule in section 5. Phases 0 to 2 must be done before the event. |
| 16 | Time zone | Colombia, `America/Bogota`, UTC−5. | Colombia has no daylight saving, so there is no ambiguous hour to handle. All times are stored in UTC and shown in Bogotá time. |
| 17 | Starting and ending activities | Both decided live by the admin: "Iniciar ahora" and "Terminar ahora", then the next activity. | Planned times become a guide only. Activities get a state and an order. See section 3, "Running the event live". |
| 18 | Events per database | One event at a time. | Next year's event starts from a clean database; this one is kept as an archive. |
| 19 | Event structure | Three stages: blocks of 20, last digit, even and odd. About six contests in total, one activity each. | The admin screens treat a contest and its activity as one item. |
| 20 | Cancelling a scan | Only for mistakes, such as scanning the wrong shirt. Other people's positions stay as they were. | Points already shown to others never change because of someone else's mistake. |
| 21 | Two kinds of activity | **Scan activities**, only one or two in the event, where staff scan shirts and each person earns points individually. **Team activities**, the rest, where points are entered by hand per team. An activity is one kind or the other, never both. | Team results are the main way points are earned, so they move into Phase 1. |
| 22 | Who enters team results | The admin can enter results for every team. The admin assigns each staff member one or more teams, and that staff member can only enter results for those teams. Assignments are per stage, because the teams change between stages. | New staff-to-team assignment table, managed in the admin panel. |
| 23 | Late taps after a scan activity ends | Taps made before "Terminar ahora" still count, and can still change the ranking, for 30 minutes after the end. After that the ranking is frozen and a very late tap gets the default points. | One grace-period setting for the event. |
| 24 | Team results after the end | Only the admin can enter or correct a team result once the activity has ended, for example one that was missed. | Staff are refused after the end; admins are not. |
| 25 | Unlocking without signal | Staff can unlock the app with their own access code with no signal. | The phone keeps a hash of the code from the last login. After 5 wrong attempts it demands the full username and password. |
| 26 | Data format and slow internet | The lightest option, so the app keeps working when very little data gets through. | MessagePack in compact form, plus the connection and round-trip measures in section 3, "Working on a slow connection". |

### Still open

Nothing.

---

## 2. Recommended stack

| Part | Choice | Why |
| --- | --- | --- |
| API | Rust, axum 0.8, tokio, sqlx 0.9 | Already scaffolded. One small binary, low memory on a VPS. |
| Database | PostgreSQL 18 | The point logic stays in PL/pgSQL functions, which serialise scans correctly inside one transaction, as the brief asks. |
| Auth | Argon2id hashing in the API, opaque session tokens in a table | Hashing in SQL with `crypt()` sends plaintext passwords through query logs. Table sessions can be revoked when a phone is lost. |
| Wire format | MessagePack, compact form, everywhere: phone, admin web, desktop | Chosen for very slow connections. The compact form sends fields by position instead of by name, ids and codes as raw bytes, and times as numbers. A scan body shrinks to about a third of the JSON equivalent. See section 3, "Working on a slow connection", for the measures that matter even more. |
| Android | Kotlin, Jetpack Compose, NFC reader mode, CameraX with ML Kit barcode scanning, OkHttp | Reader mode gives continuous button-free reads. ML Kit decodes QR offline. |
| Shared Rust core | Thin: request and response types, the chip payload codec, outbox rules. Reached from Android through UniFFI. | Worth keeping only for what the phone and server both need. It holds no point rules. |
| Admin frontend | Vite, TypeScript, one component framework (React or Svelte), Spanish text in a translation file | One codebase for browser and desktop. Mostly forms and tables. |
| Desktop | Tauri 2 wrapping the admin frontend | The desktop app is the same screens with an installer and a window. No local database is needed. |
| Live updates | Server-sent change notices for every screen, built in Phase 1; the plan was polling first | Each screen reloads what changed the moment it changes, with no polling. |
| Hosting | One VPS with Docker Compose: Caddy for automatic HTTPS, the API, Postgres | Few moving parts during a live event. Hourly `pg_dump` plus WAL archiving to off-box storage. |

The browser wasm and OPFS layer from the scaffold is dropped. Nothing in the
browser needs to work offline, so it adds build cost with no benefit.

---

## 3. Architecture

```
 Staff phone (Android)                 VPS                          Browser / Windows
 ┌────────────────────┐   HTTPS   ┌─────────────────────┐   HTTPS   ┌──────────────┐
 │ reader mode / QR   │ ────────▶ │ Caddy (TLS)         │ ◀──────── │ admin panel  │
 │ outbox (SQLite)    │           │ axum API            │           │ leaderboard  │
 │ roster cache       │ ◀──────── │  auth, permissions  │           └──────────────┘
 │ clock offset       │           │  calls SQL funcs    │
 └────────────────────┘           │ PostgreSQL          │
                                  │  record_scan, ...   │
                                  └─────────────────────┘
```

### Scan path

Scanning never waits on the network. Recording comes first.

1. The chip or QR is read. The phone decodes the participant code and stamps
   the **tap time**.
2. The phone writes the scan to its outbox and fsyncs: a random 16-byte
   `client_scan_id`, stored as a UUID, the code, the source and the tap time.
3. The screen immediately shows the participant's name from the roster cache,
   marked "Enviando…". The reader is already armed for the next tap.
4. The phone sends the scan. The API takes the user id from the session, never
   from the request, and calls `record_scan`.
5. When the answer arrives, the card updates with previous total, points
   awarded and new total. On a fast connection this happens before staff look
   up. On a slow one, staff keep scanning and the cards fill in behind them.
6. A duplicate shows as a clear "Ya registrado en esta actividad" card with a
   distinct sound.

If the network is down, step 4 retries with backoff. The pending badge shows
how many scans the phone still holds. Every retry reuses the same
`client_scan_id`, so it can never double-count.

A phone can catch a repeat tap of the same person on itself. Only the server
can catch a repeat across two phones, so that card may arrive later on a slow
connection.

### Ranking by tap time

Your answer to question 2 means the order of arrival at the server does not
decide the ranking. Example, with a ladder of 1st = 10 and 2nd = 9:

- 10:00:05. Phone A taps Ana, but its connection is slow.
- 10:00:08. Phone B taps Luis. It arrives first and Luis is shown 1st, 10 points.
- 10:00:20. Ana's scan arrives. She tapped earlier, so she is 1st.

Proposed rule:

- Each scan's position is its rank by tap time within the activity. Exact ties
  are broken by `client_scan_id`.
- When an earlier scan arrives late, everyone tapped after it moves down one
  place. Anyone whose points change gets a **correction entry** in the ledger,
  for example "Reclasificación: llegó un registro anterior, 2.º puesto: −1".
  Nothing in the ledger is rewritten, so the audit trail stays complete.
- Only positions inside the ladder can change points. With a 10-step ladder, a
  late scan causes at most 10 small corrections. It all happens in the same
  locked transaction as the scan itself.
- Corrections are allowed until the activity's end plus a grace period
  (open question A, proposed 30 minutes). After that the ranking is frozen, and a
  very late scan gets the default points.
- Points shown on a phone during a ranked activity are therefore provisional.
  In practice they almost never change, because phones are normally online.
- A correction that would take a total below zero stops at zero and is flagged
  for an admin.

This needs one schema change: positions become mutable, so they move out of the
append-only ledger into a new `scan` table. See section 4.

### Clock handling

Tap time is now the ranking key, so every phone's clock has to agree with the
server's to well under a second.

- At login and at every successful request, the phone measures
  `offset = server_now - phone_now` from the response, correcting for half the
  round-trip time.
- Every tap is stamped `phone_now + offset`, whether the phone is online or not.
- The server refuses tap times in the future.
- Phones measure on time since boot (`SystemClock.elapsedRealtime()`), not
  the wall clock, so a clock changed by hand or by the network cannot move
  tap times; the kept sample is renewed every few minutes against drift
  (`crates/core/src/clock.rs`). Bounding taps by the phone's last contact
  was dropped (2026-10-15): a phone back from an outage asks what is running
  before it sends its queue, so that bound would push every offline tap to
  the moment of reconnection and lose their order.

### Working on a slow connection

On a weak mobile signal, a scan's own data is not the main cost. The expensive
parts are opening a new secure connection, which exchanges several kilobytes and
waits for two or more round trips, and making requests that did not need to
happen. So the plan attacks those first, and the data format second.

Rough sizes for one scan, estimated and to be measured in Phase 1:

| | JSON | MessagePack, compact |
| --- | --- | --- |
| Scan sent by the phone | about 150 bytes | about 45 bytes |
| Answer from the server | about 200 bytes | about 60 bytes |
| Opening a new secure connection, if the old one dropped | 4 to 6 KB | 4 to 6 KB |

Measures, most important first:

1. **One connection, kept open.** Each phone keeps a single HTTP/2 connection to
   the server and reuses it for every request, so a scan is one small round
   trip. If the signal drops, TLS 1.3 session resumption makes reconnecting
   cheaper than a first connection.
2. **One round trip per action.** The answer to a scan carries everything the
   screen needs: the name, previous total, points, new total and the current
   activity. Nothing is fetched separately.
3. **Headers sent once.** HTTP/2 remembers repeated headers on an open
   connection. The session token and other fixed headers cost only a few bytes
   after the first request.
4. **Compact MessagePack bodies.** Fields go by position, not by name. Ids and
   chip codes travel as raw bytes, and times as whole numbers of
   milliseconds.
5. **Cheap "what is running now" checks.** When the phone is idle it asks every
   few seconds with the version it already has. If nothing changed, the server
   answers "not modified" with no body.
6. **The roster downloads once.** Names for the whole event download at login,
   compressed. After that the phone only receives changes, such as a
   participant added at the registration desk.
7. **Backlogs go in batches.** If scans piled up while the signal was gone, the
   phone sends them several per request, oldest first. The server records a
   batch in one database statement and one commit.
8. **Compression only for large answers.** The leaderboard, roster and admin
   lists are compressed with Brotli. Tiny scan answers are not, because
   compression would make them larger.
9. **The leaderboard page stays small.** It loads the top of the list plus a
   search, rather than every participant at once.
10. **Nothing is ever lost to a timeout.** Timeouts are generous, and the outbox
    keeps every scan until the server confirms it.

Sending fields by position means a phone and server built with different field
layouts would misread each other. The phone therefore sends its protocol version
with every request, and the server refuses a mismatch with "Actualice la
aplicación". Before the event, every phone gets the same app version.

### Running the event live

The admin drives the event. Planned times are only a guide. What counts is when
the admin actually presses start and end.

The event, as described:

| Stage | Teams | Contests |
| --- | --- | --- |
| 1 | Blocks of 20: 1–20, 21–40, 41–60, … | about 2 |
| 2 | Last digit: ends in 0, ends in 1, … ends in 9 | about 2 |
| 3 | Even and odd | about 2 |

About six contests in total, each run as one activity. The admin screen treats a
contest and its activity as one thing.

Each activity moves through three states: **pendiente**, **en curso**,
**terminada**.

1. The admin screen shows the activities in their planned order, with the
   current one on top.
2. The admin presses **"Iniciar ahora"**. The activity starts at that moment,
   in server time. Only one activity can be running at a time, so the button
   is disabled while another one is running.
3. While it runs, the whole system works on that activity. Every phone's scan
   goes to it. Manual points and team results are attached to it
   automatically. Nobody picks it from a list.
4. The admin presses **"Terminar ahora"**. The activity ends at that moment.
   Phones then answer taps with "No hay actividad activa".
5. The screen offers **"Iniciar siguiente actividad"** for the next one in order.

Details:

- An admin, or staff with the schedule permission, can start and end
  activities from the phone or from the admin panel.
- Every phone shows the running activity at the top of the scan screen. It
  refreshes every few seconds, so a phone that is not scanning still learns
  that the activity ended.
- Tap times still decide which activity a scan belongs to. A tap made before
  "Terminar ahora" counts even if a slow phone delivers it afterwards, within
  the grace period of open question A.
- Who started or ended an activity, and when, goes into the audit history.

### Team results on the phone

The phone shows a different screen depending on which kind of activity is
running.

- **Scan activity running:** the scan screen described above.
- **Team activity running:** the team results screen. It lists only the teams
  the admin assigned to this staff member for the current stage, for example
  "Equipo 21–40 · 20 integrantes". The admin sees every team.
- **Nothing running:** "No hay actividad en curso".

Entering a result:

1. Staff tap their team.
2. They either choose the finishing position, "1.er puesto = 50 puntos" from the
   contest ladder, or type a number of points.
3. A confirmation shows the team, the points per person and how many people
   will receive them: "50 puntos a cada uno de los 20 integrantes de 1–20".
4. On confirm, every member of the team gets the points individually, in one
   transaction.
5. The team then shows as done, with who entered it. A second attempt, by the
   same person or anyone else, is refused with "Este equipo ya tiene
   resultado, registrado por Juan a las 3:42 p. m.".

**Every member gets the full team points; they are never split or ranked
inside the team.** A worked example for participant #21:

| Activity | #21's team | Team result | #21 gets | Every other member gets |
| --- | --- | --- | --- | --- |
| Stage 1 race | 21–40 | 1st to finish complete, 50 points | 50 | 50 each, #22 to #40 |
| Stage 1 race | 1–20 is a different team | 2nd, 40 points | nothing | 40 each, #1 to #20 |
| Stage 2 contest | Ends in 1: #1, #11, #21, #31, … | 2nd, 40 points | 40 | 40 each |
| Stage 3 contest | Odd | 1st, 50 points | 50 | 50 each |

#21's total is 50 + 40 + 50 = 140. Because the teams change between stages,
each participant ends up with a different total, which is what makes the
individual leaderboard meaningful. In the database each member gets their own
ledger row pointing at the one team result, so every person's history shows
exactly which team result their points came from.

Tied teams simply choose the same position. The screen shows the member count
so a mistake like the wrong team is easy to spot before confirming. Only the
admin can correct a result once it is saved.

Team results are entered online. There are few of them and each affects many
people, so the phone waits for the server's confirmation rather than queueing
them.

### Access code and login

- Staff log in once with username and password. The session lasts the event.
- Every time the app opens, staff enter **their own** access code.
- The phone checks it against a hash saved at login, so unlocking works with a
  weak signal. After 5 wrong attempts the phone demands the full login again.
- An admin can revoke a lost phone's session from the admin panel.

### Chip scheme

The realistic threats are a participant using an unlocked staff phone, which the
access code solves, and double scoring, which the database solves. Cloning a
friend's tag only earns the friend points, and the one-scan rule still applies.
So the main reason to protect the chip is **privacy**: minors' names should not
be readable by any NFC app.

- Put **no name on the chip**. Store only the opaque participant code, sealed
  with AES-256-GCM plus a one-byte key version. A reader app sees random bytes.
  A hand-made tag with a guessed code fails authentication.
- Names shown on the phone come from the roster cache, not the chip.
- Tag: **NTAG216 fabric laundry tags**, washable and cheap. Move to **NTAG 424
  DNA** only if cloning turns out to matter. That costs about 3 to 5 times more
  per tag and needs different reader code.
- The key ships inside the app. Anyone who decompiles the APK can extract it.
  That is acceptable for a privacy goal.
- The QR fallback carries the same sealed payload. A photo of a QR code is a
  perfect copy, so QR cannot be made clone-proof.
- **Writing totals back to the chip:** recommend dropping it. It adds 100 to
  300 ms per scan, risks corrupting a tag pulled away mid-write, and the ledger
  is already the backup.

---

## 4. Schema changes

The schema is solid: a ledger as the source of truth, a cached total updated in
the same transaction, database-enforced duplicates, and serialised scans. The
changes below follow from the review and from your answers. None is applied yet.

### Required by your answers

1. **New `scan` table.** One row per physical tap: `client_scan_id`,
   participant, activity, staff user, source, `tapped_at`, `received_at`,
   current position, current points, and a void marker. Positions can change
   under ranking by tap time, and `point_audit` must stay append-only, so the
   mutable position lives here. The one-scan-per-activity rule moves to a
   unique index on `scan (participant_id, activity_id)`, which still holds for
   voided scans (decision 5). Ledger rows point at their scan.
2. **Re-ranking inside `record_scan`.** Insert the scan, recompute positions
   after its tap time, and write correction entries for changed points, all
   under the existing activity lock and only before the grace deadline.
3. **Activities are started and ended live.** Add a state (`pendiente`,
   `en_curso`, `terminada`) and a run order to `activity`. `start_at` and
   `end_at` become the actual times, empty until the admin presses the
   buttons, and the planned times move to their own optional columns. A partial
   unique index allows only one running activity at a time. An exclusion
   constraint on the actual time ranges, using `btree_gist`, keeps them from
   overlapping, so every tap time maps to at most one activity. `record_scan`
   treats a running activity's end as open.
4. **Totals never negative.** `CHECK (total >= 0)` on `participant_score`.
   `adjust_points` caps a removal at the current total, records the amount
   actually removed, and returns both the requested and removed amounts so the
   admin screen can say what happened.
5. **New `team_award` table** with `UNIQUE (activity_id, team_id)`. Member
   ledger rows point at it. `award_team_points` also checks that the team
   belongs to the activity's stage, that the activity is a team activity
   (`manual` mode), and that it is running. After the end, only an admin may
   award or correct, per open question B. The two kinds of activity stay
   separate as the schema already has them: `record_scan` only uses
   `ranked_scan` and `fixed_scan` activities.
6. **New `staff_team` table**, `(user_id, team_id)`. `award_team_points`
    refuses a staff member who is not assigned to that team. Admins bypass it.
7. **Access code per staff member.** `app_user.access_code_hash`, replacing the
   global `app_access_code` setting.
8. **`start_activity` and `end_activity` functions.** They use server time,
   refuse to start while another activity is running, and write to the audit
   log.
9. **Cancelling a scan** marks it cancelled and removes that person's points
   with a correction entry. Nobody else's position or points change.

### Correctness fixes from the review

10. **Retries.** Check `client_scan_id` again after taking the lock, and answer a
   retry from the original scan row, not with zero points. Otherwise two copies
   of one retry can make staff see "already scored" for their own scan.
11. **Previous total** is read after the lock, not before.
12. **Late-registered participants get a team.** In block mode, `generate_teams`
   only covers numbers up to the highest one at call time. Teams are
   regenerated when a participant is added.
13. **Tap time is bounded** as described under clock handling.

### Security and audit

14. **Password and access-code hashing** moves from SQL `crypt()` to Argon2id
    in the API.
15. **Least privilege.** The API's database role gets `EXECUTE` on the point
    functions and no direct writes to `point_audit`, `scan`,
    `participant_score` or `team_award`.
16. **`session` table** with token hash, user, device label, expiry and a
    revoked flag.
17. **General audit log** for participant edits, schedule changes and
    permission grants. `point_audit` only covers points.
18. **No hard deletes.** An `is_active` flag on participants. Today a
    participant with points cannot be deleted anyway.

### Settings

19. Ranking grace period, one value for the event (open question A).

---

## 5. Phased build plan

### Schedule

The event is about two months away. This schedule assumes the last week of
November 2026. Send the exact date and the weeks can be pinned.

| Weeks from now | Work |
| --- | --- |
| 1 | Phase 0. Order the NFC tags this week. |
| 2 to 4 | Phase 1: live activity control, team results, scanning, setup and leaderboard. |
| 5 to 6 | Phase 2: manual points, cancelling, permissions, audit views, desktop app. |
| 7 | Load tests and the venue hardware test. Fix what they find. |
| 8 | Feature freeze and a full dress rehearsal with the real staff. |
| 9 | The event. |

Phase 3 waits until after the event unless weeks 2 to 6 finish early.

### Phase 0: realign the scaffold

**Status: done, 2026-09-23.** Built and tested:

- `migrations/0001_schema.sql`: the schema with every section 4 change
  except least privilege, plus `check_invariants()`. 24 tests against
  PostgreSQL 18 in `crates/server/tests/db_functions.rs`.
- `crates/core`: compact wire format, chip codec, clock correction and the
  phone outbox, with 32 tests. `crates/ffi` exposes them to Android, with 3
  more.
- The browser wasm layer and the old loyalty domain are removed. The desktop
  app now hosts the admin panel. ADRs 0005 to 0007 record the new decisions.

Left for later, on purpose:

- **Least privilege** (section 4, security item): done 2026-10-15. Migration
  0007 makes the point functions run as the owner and adds
  `grant_api_role`, which `pm-server migrate` calls on every deploy to
  create or refresh the API's role `pm_api` (see deploy/README.md).
- **Bounding tap times by last contact:** dropped on 2026-10-15 in favour of
  stamping taps from time since boot; see section 3, "Clock handling".
  `record_scan` still accepts `p_not_before`, unused.

- Adopt `schema.sql` with the section 4 changes as the first migration.
- Replace the domain in `crates/core` with shared request and response types,
  the chip codec, and outbox rules.
- Remove the pull sync and the browser wasm layer. Retire ADRs 0001 and 0003
  and record the new decisions, including ranking by tap time.
- **Risk:** throwing away more than needed. The toolchain, server skeleton and
  shell plumbing stay.

### Phase 1: the event can run

**Status: built 2026-09-23; running on a real phone (Android 15) since 2026-10-14.
Not yet tried with real NFC tags.** Added while testing it: live updates on
every screen (/v1/events), typed shirt numbers kept apart as `typed`,
fingerprint unlock, and admin screens on the phone (program, leaderboard,
participants, churches).

- API: every endpoint below, 19 HTTP tests plus the 24 database tests.
- Admin panel: live control, schedule, participants with import and QR,
  churches, users with team assignments, and the public leaderboard. Its
  MessagePack codec is checked byte for byte against Rust.
- Android: login, offline unlock, NFC reader mode, QR, the scan screen,
  team results, writing chips. Compiles to an APK, which has run on a real
  phone since 2026-10-14.
- One design fix found by the tests: the phone's name-list sync reaches
  back one minute, so an edit that commits late is never missed.

Team activities are most of the event, so they come first within this phase.
Scanning follows, because the tags have to arrive before it can be tested on
real shirts anyway.

- API: login, sessions, per-staff access codes, participants with CSV and XLSX
  import, churches, and stage, contest and activity setup including ladders.
- Live control: "Iniciar ahora", "Terminar ahora", and the current activity for
  every client.
- Team results: staff-to-team assignment, the team results screen on the phone
  and in the admin panel, ladder positions and typed points, one result per
  team.
- Scanning: `/scans` with ranking by tap time; on Android, NFC reader mode, QR
  fallback, the pipelined scan screen, outbox, clock offset and pending badge.
- Admin web: the setup screens above, and the public leaderboard.
- All text in Spanish.
- **Order NFC tags early.** Delivery is the longest lead item.
- **Risks:** tag read range through fabric, clock accuracy on cheap phones,
  Android vendors that kill background work, and the wrong team being
  selected when entering results.

### Phase 2: complete the brief

**Status: in progress, 2026-10-15.** Done: manual add and remove with reasons
and voiding a scan, on web and phone, retry-safe (migration 0006); session
revocation from the Users page; the audit history page, for points and for
everything else. Left: the Windows installer pointed at the real server,
which waits for the server to exist.

- Manual add and remove with reasons, from phone and web.
- Void a mistaken scan.
- Staff permissions UI and session revocation.
- Audit history views, for points and for everything else.
- The Windows desktop app, wrapping the finished admin frontend.
- **Risk:** permission gaps between phone and web. Both call the same API rules
  and are tested against them.

### Phase 3: enhancements

**Status: 2026-10-15.** Done: the live leaderboard (early, for every screen) and
exports and reports: a "Reportes" page with the event in numbers and the
churches ranked, and the whole event as one Excel workbook (standings,
churches, activities, results per activity, every change of points).
NTAG 424 DNA left out on purpose: cloning has not turned out to matter, and
the QR fallback can be copied by any photo anyway (section 3, "Chip scheme").

- ~~Live leaderboard over server-sent events.~~ Done early, for every screen.
- NTAG 424 DNA, only if cloning turns out to matter.
- Exports and reports.
- **Risk:** scope creep close to the event. Freeze features one week before.

### Phase 4: ready for the event

Added 2026-10-15, after Phase 3 finished early.

**Done:** taps stamped from time since boot, so a changed phone clock cannot
move them (section 3, "Clock handling"); the load test, passed on a
development PC (section 6, "Load"); the deployment kit in `deploy/` with
HTTPS, hourly backups and least privilege (migration 0007); signed release
builds of the phone app, refused without an HTTPS server; the printable
checklist `docs/lista_dia_del_evento.md`.

**Cleanup, 2026-10-15:** a scan backlog is recorded in one database
statement and an import in a handful; a participant's points history
reloads only its new rows, which changed the wire format (protocol 2: every
phone needs the new build); the phone app stops what only its screen needs
while it is off screen, reads answers off the main thread, and shows times
on Bogotá's clock whatever zone the phone is set to.

**Left, in order:** rent the VPS and domain and follow `deploy/README.md`;
run the load test there before the real data goes in; build the release app
and the Windows installer against the real address; try the release app on
one phone; the venue drills and the dress rehearsal from the checklist.
The deployment kit has not run yet: Docker is not on the development PC.

---

## 6. Testing strategy

### Unit

- Team key for every grouping mode, including edges: #1, #20, #21, #10.
- Ladder lookup, default points, and ties in team placement.
- Chip codec round trip, wrong key, tampered bytes, old key versions.
- Clock offset calculation, and outbox ordering and retry rules on Android.

### Database integration, against a real PostgreSQL

- Each `record_scan` outcome: `ok`, `duplicate`, `already_processed`,
  `unknown_code`, `no_active_activity`.
- Taps at exactly the start and end moments, and taps between two activities.
- Re-ranking: a late earlier scan moves others down, corrections equal the
  ladder differences, a late scan after the grace deadline gets the default
  points, and a correction that would go negative stops at zero.
- Starting and ending activities, and a refused start while another one runs.
- Cancelling a ranked scan: that person loses the points and nobody else moves.
- Team results: entered while the activity runs, refused for a team not
  assigned to that staff member, refused a second time, refused for staff
  after the end but accepted for an admin, and credited to exactly the team's
  current members.
- Team awards, including a wrong-stage team and a second award to the same team.
- A manual removal larger than the total leaves exactly zero, and the ledger
  records the smaller amount actually removed.
- A second read of the same shirt in an activity changes no points.

### Invariants, checked after every test and live during the event

- `participant_score.total` equals the ledger sum for every participant, and is
  never negative.
- One scan per participant per scan activity.
- Positions per ranked activity are exactly 1 to n, in tap-time order.
- Each participant's ranked points equal the ladder value for their current
  position.

### Load

A script (k6, or Rust with goose) runs 10 to 50 virtual staff against one
activity:

- Unique scans, repeated taps on the same participant, retries reusing the same
  `client_scan_id`, and deliberately late scans with earlier tap times, all
  concurrent.
- Pass criteria: every invariant holds, and p95 latency stays under 300 ms on
  the target VPS.

**Result, 2026-10-15, on a development PC** (`loadtest`, release build): 20
phones for 60 s gave p95 25 ms over 2,327 requests; 50 phones for 90 s gave p95
28 ms (max 535 ms) over 8,614 requests, 800 participants counted once each,
16,263 repeats and 350 retries handled, places 1 to 800 without gaps, and
every invariant held. To repeat on the VPS once it exists.

### Android

- Instrumented tests for the outbox under airplane-mode toggles, process death
  and server errors.
- Reader-mode recovery after forced tag I/O errors.
- A throttled network profile, about 50 kbit/s with half a second of delay:
  measure the bytes and the time per scan on a warm connection, and confirm
  scanning never stalls while the backlog drains.

### Real hardware at the venue, a week before

1. Every phone model against the real shirts: read distance through fabric,
   reads after a wash, and 100 consecutive taps timed.
2. A connectivity survey at the actual times and places activities happen.
3. A slow-network drill: throttle one phone, race it against a fast one, and
   confirm the ranking follows tap order.
4. An offline drill: cut the network mid-activity, keep scanning, restore it,
   and check the invariants.
5. A clock drill: set one phone's clock wrong and confirm the tap times are
   still corrected.
6. A four-hour battery run with the screen on and reader mode active.
7. A full dress rehearsal with the real staff, in Spanish, then fix what
   confused them.
