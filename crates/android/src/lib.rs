//! The game as Android loads it: `#[bevy_main]` makes the `android_main` that GameActivity calls,
//! which keeps the `AndroidApp` (`bevy::android::ANDROID_APP`) before `run`. Empty elsewhere, so
//! that the workspace still builds on the desktop.
#![cfg(target_os = "android")]

mod disc;
mod keyboard;
mod pad;

#[bevy::prelude::bevy_main]
fn main() {
    client::run();
}
