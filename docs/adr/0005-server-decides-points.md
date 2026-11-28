# 5. The server decides every point, in PL/pgSQL

Status: accepted (2026-09-23). Supersedes ADRs 0001 and 0003.

## Context

The brief (`docs/coding_agent_prompt.md`) requires at least ten staff phones
scanning at once against one database, with no lost or double-counted points.
The attached schema already serialised scans per activity and enforced
duplicates in the database, and the brief asked to keep that logic
server-side.

The earlier scaffold had phones deciding points locally and the server
re-checking them. That is the wrong shape here: scan order and the running
activity are facts only the server can know.

## Decision

All point rules live in SQL functions in `migrations/`: `record_scan`,
`award_team_points`, `adjust_points`, `cancel_scan`, `start_activity` and
`end_activity` in `0001_schema.sql`, joined later by `wipe_activity` and
`reset_activity` (0003) and `adjust_points_once` (0006); a later migration
that changes one replaces it whole. Each runs in one transaction under the
locks it needs. `point_audit` is the append-only ledger; `participant_score`
is a cache updated in the same transaction.

The API authenticates, checks permissions and calls these functions. It does
not write points with plain SQL. The phone is an outbox: it records taps
durably, sends them, and shows what the server answered.

`check_invariants()` states every rule the data must obey. The test suite
calls it after every test, and it can be run live during the event.

## Consequences

Correctness under concurrency comes from PostgreSQL locks, which the
ten-phone test in `crates/server/tests/db_functions.rs` exercises.

A phone with no signal can record but cannot know points. That was accepted
when the requirements were settled: recording comes first.

Rules are written in PL/pgSQL rather than Rust. They are tested only against a
real database, so the server tests need `DATABASE_URL`.
