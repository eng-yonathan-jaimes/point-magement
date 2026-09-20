// Hide the console window on Windows release builds. Without this the app
// opens a terminal behind the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    pm_windows_lib::run();
}
