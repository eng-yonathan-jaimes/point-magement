# 3. Serialising sequence assignment with an advisory lock

Status: superseded by ADR 0005 (2026-09-23). Written for an earlier design in which devices kept
a full event log and decided points locally; that design was replaced before any event used it.

## Context

Clients page through the global log with "give me everything after seq N".
That only works if sequences become visible in order.

A `BIGSERIAL` does not give us that. Sequence values are handed out before
commit and outside transaction control, so this ordering is possible:

1. Transaction A takes seq 4.
2. Transaction B takes seq 5.
3. B commits.
4. A client pulls, sees 5, stores watermark 5.
5. A commits.

Event 4 is now permanently invisible to that client. It will never ask for
anything at or below 5 again. The bug is silent, and it only appears under
concurrent pushes, which is to say in production and not in testing.

## Decision

The push handler takes `pg_advisory_xact_lock` on a fixed key as its first
statement. The lock is held until the transaction commits or rolls back, so
sequence assignment and commit are ordered together.

The watermark returned to the client is read inside that same transaction.

## Consequences

Pushes are serialised. For this workload that is fine: a push is a small
batch of inserts, and the shops using this generate a few events per second
across all tills, not a few thousand.

If push throughput ever becomes the bottleneck, the options in rough order
of preference are: batch more events per push so there are fewer
transactions, then hand out sequences from a dedicated table row under the
same lock so the lock is held for less of the transaction, then move to a
scheme where clients page by `(received_at, id)` with a safety lag instead
of a strict sequence.

Do not remove the lock without replacing the ordering guarantee. The failure
it prevents is data loss that nothing else in the system will catch.

## Related

The `event_seq_idx` unique index in the local SQLite schema enforces the
same one-sequence-one-event property on the client, so a server bug here
surfaces as a constraint violation rather than a quietly wrong balance.
