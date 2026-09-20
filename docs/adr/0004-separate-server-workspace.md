# 4. The server is its own Cargo workspace

Status: accepted (forced)

## Context

`crates/server` depends on sqlx 0.9. The client core depends on rusqlite
0.40 for the local store.

sqlx 0.9 carries an optional `sqlx-sqlite` driver requiring
`libsqlite3-sys >=0.30.1, <0.38`. rusqlite 0.40 requires `libsqlite3-sys
0.38`. Both versions of that crate declare `links = "sqlite3"`, and Cargo
enforces `links` uniqueness across the entire resolution graph, including
optional dependencies that no enabled feature activates.

So a single lockfile cannot hold both, even though no binary ever links
both, and `default-features = false` on sqlx does not help.

## Decision

`crates/server` is a workspace root of its own, listed under `exclude` in
the repo workspace. It keeps its own `Cargo.lock` and still depends on
`pm-core` by path.

## Consequences

Two lockfiles and two build commands:

```sh
cargo build                                          # clients
cargo build --manifest-path crates/server/Cargo.toml # server
```

CI has to run both. Anything touching `crates/core` has to be checked
against both, because the server builds it with `default-features = false`
and the clients build it with the SQLite store on.

This also happens to match how the two halves ship. The server is one
binary on one machine we control. The clients are three shells on devices
we do not. They were never going to release together.

## If this stops being necessary

Check whether sqlx has made its sqlite driver a hard opt-out, or whether
rusqlite and sqlx-sqlite have converged on one `libsqlite3-sys`. If either
happens, folding the server back into the workspace is a small change: move
the manifest's `[package]` fields back to `workspace = true`, delete the
`[workspace]` table, and move it from `exclude` to `members`.
