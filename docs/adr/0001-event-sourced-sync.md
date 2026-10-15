# 1. An event log with server-side re-validation

Status: superseded by ADR 0005 (2026-09-23). Written for an earlier design in which devices kept
a full event log and decided points locally; that design was replaced before any event used it.

## Context

Tills, phones and browsers all record point transactions, and they cannot
count on a network. A shop with a flaky uplink still has to serve customers,
so "block until the server answers" is not available to us.

That forces a choice about what happens when two devices act on the same
member while neither can see the other. Two tills can each redeem the last
50 points on an account. Both are correct given what they know. Only one can
be right afterwards.

## Decision

State is an append-only log of immutable events. Every device keeps its own
copy plus a projection folded from it. Event ids are client-minted ULIDs.

A command is checked against the local projection and, if it holds, produces
one event. When the device reaches the server, the server replays the same
check against its own state and either accepts the event into the global
order or rejects it.

Rejected events are deleted locally and the projection is rebuilt without
them. The shell shows the rejection to the operator.

## Consequences

The device stays usable with no network, which was the requirement.

A device can do work that later turns out to be void. We surface that
loudly rather than reconciling it silently. A point balance that quietly
differs between a till and head office is worse than one that visibly
failed, because the first is discovered by a customer and the second by an
operator who can still fix it.

Validation logic exists once, in `pm_core::domain`, and both sides call it:
`decide` on the way in, `admit` on the server. If those could drift, a
device could write something the server would accept but the device itself
would have refused, or the reverse.

ULIDs give us ids without coordination and a sort order that matches
creation time. That second property is load-bearing for the local fold, and
it is why minting goes through one monotonic generator rather than
`Ulid::generate`; see the module docs in `crates/core/src/id.rs`.

## Alternatives considered

**CRDTs.** A counter CRDT converges without a server and never rejects
anything. That is exactly wrong here: a balance that silently goes negative
because two tills both spent it is not a merge conflict, it is a loss. We
want the rejection.

**Last-write-wins on a mutable row.** Simpler, and it discards one of the
two sales with no record that it happened.

**Blocking writes on server acknowledgement.** Correct, and unusable in the
shops this is for.
