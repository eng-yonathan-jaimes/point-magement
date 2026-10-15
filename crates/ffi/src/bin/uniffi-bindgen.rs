//! Binding generator, invoked by the Android Gradle build.
//!
//! UniFFI reads the exported surface out of the compiled library, so this
//! runs after the cdylib is built, not before.

/// Generates Kotlin bindings.
/// libpm_ffi.so -> pm_ffi.kt
fn main() {
    uniffi::uniffi_bindgen_main();
}
