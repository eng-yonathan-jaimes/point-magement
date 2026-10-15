# 7. Compact MessagePack, with a protocol version header

Status: accepted (2026-09-23). Supersedes ADR 0002.

## Context

The venue's internet may be very slow. The organiser asked for the lightest
option, so the app keeps working when very little data gets through.

## Decision

Messages are MessagePack encoded with `rmp_serde::to_vec`, which writes a
struct as an array: fields go by position and their names never cross the
network. Ids and chip codes travel as raw bytes, times as milliseconds, small
enums as one integer. A single scan request is held to 50 bytes by a test in
`crates/core/src/wire.rs`.

Positional fields mean both ends must agree on field order. Every request
carries `x-pm-protocol` with `wire::PROTOCOL_VERSION`. The server refuses any
other value with "Actualice la aplicación". **Bump the version whenever a
field is added, removed or reordered.**

## Consequences

Every phone must run the same app version as the server. Before the event,
all phones get the same build.

The bytes are unreadable without the code. Debugging at the venue relies on
server logs and the admin panel rather than reading traffic.

The format is the smaller half of the saving. Reusing one connection per
phone, one round trip per action, and "not modified" answers for idle checks
matter more; see section 3 of `docs/implementation_plan.md`.
