# 2. MessagePack with named fields, and a closed event set

Status: superseded by ADR 0007 (2026-09-23). Named MessagePack fields were replaced by
positional ones to minimise bytes on slow connections.

## Context

Three clients, on release cycles we do not control. An Android install can
sit unopened for months and then sync against a server several versions
ahead. The wire format has to survive that, or every server change becomes a
forced upgrade.

## Decision

Everything crossing the network is MessagePack, encoded with named fields
via `rmp_serde::to_vec_named`. The content type is `application/msgpack`.

`EventBody` is a closed enum. Adding a variant is a protocol change.

Clients send `x-pm-protocol`. The server refuses a mismatched major
component and allows a missing header.

## Consequences

Named encoding costs a few bytes per message against positional arrays. In
exchange, adding an optional field to a request or response does not break
a client compiled against the older struct. For a sync protocol that ships
to devices we cannot force-update, that trade is not close.

The closed enum is the uncomfortable half. An old client that receives an
event kind it has never heard of fails to decode the whole pull page, not
just that event. We accepted this because the alternative, keeping each
event body as an opaque blob decoded lazily, pushes type errors from compile
time to run time everywhere in the domain, and the domain is where the value
of this design lives.

If that becomes a real operational problem, the fix is a `kind` string plus
a raw payload at the *store* boundary only, so unknown kinds can be stored
and forwarded without being understood. That is a bigger change than it
looks and should not be done speculatively.

## When you add an event variant

1. Bump the minor component of `PROTOCOL_VERSION`.
2. Deploy the server first. It must be able to accept and store the new
   kind before any client can mint one.
3. Ship the clients.

Never reorder or rename existing variants. Serde's external tagging uses the
variant name, so a rename silently breaks every stored and in-flight event.
