# 6. Rankings follow tap time, with visible corrections

Status: accepted (2026-09-23).

## Context

In a ranked scan activity, points depend on scan order. The organiser decided
that order means the moment the chip was read, not the moment the scan
reached the server. A phone on a slow connection must not cost someone first
place.

## Decision

- Each phone corrects its clock against the server's
  (`crates/core/src/clock.rs`) and stamps every tap with the corrected time.
- The server ranks scans by `(tapped_at, client_scan_id)`.
- When a scan arrives whose tap time is earlier than scans already ranked,
  those later scans move down one place. Anyone whose points change gets a
  correction row in the ledger with source `system` and a Spanish reason. The
  ledger is never rewritten.
- Positions are mutable, so they live in the `scan` table, not the ledger.
- Re-ranking is allowed until the activity's end plus a grace period, 30
  minutes by default (`app_setting.rank_grace_minutes`). After that the
  ranking is frozen, and a very late scan is appended at the end with the
  default points and marked `late`.
- A tap time in the future is clamped to the server's clock, never rejected.
  The phone's original value is kept in `tapped_at_reported`.
- Cancelling a scan removes only that person's points. Nobody else moves.

## Consequences

Points shown on a phone during a ranked activity are provisional. In practice
they rarely change, because phones are normally online.

A late correction touches at most as many people as the ladder has steps, so
the cost is bounded.

The clock correction is only as good as the phone's fastest round trip. A
phone that never had a good connection ranks with more uncertainty. Venue
testing must check this.
