// A release build on Windows has no console window; `crash.rs` tells of a panic instead.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    // SAFETY: first thing, before any thread.
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    unsafe {
        client::pad_mappings::install();
    }
    client::run();
}
