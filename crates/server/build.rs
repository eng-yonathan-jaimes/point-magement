//! `sqlx::migrate!` embeds the migrations when the server is compiled, and
//! on its own notices edits to files it already embeds but not a new one.
//! Without this, a server built after adding a migration could start
//! without it.

fn main() {
    println!("cargo:rerun-if-changed=../../migrations");
}
