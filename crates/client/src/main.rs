// A release build on Windows has no console window; `crash.rs` tells of a panic instead.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    client::run();
}
