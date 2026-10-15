//! Windows desktop shell.
//!
//! The desktop app is the admin panel from `apps/web` in its own window,
//! with an installer [decision 9 in docs/implementation_plan.md]. It holds no
//! data and no business logic; every screen talks to the API exactly as it
//! does in a browser. Keeping it this thin means the admin panel is built
//! and tested once.

/// Opens desktop window.
/// run() -> admin panel window
///
/// # Panics
///
/// If the window system cannot start the app, as on a machine without
/// WebView2; there is nothing to fall back to.
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .run(tauri::generate_context!())
        .expect("error while running the desktop app");
}
