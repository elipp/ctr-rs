//! The first start on Android, which makes the files of the disc (`disc::prepare`,
//! `maps::make_builtins`) in `PrepareActivity.java`'s process, not the game's: the game's thread
//! holds GameActivity's UI thread until Bevy runs (see `android_disc.rs`), so nothing could be
//! shown while it took, only the window's gray. The game then starts with everything made.

use std::path::PathBuf;
use std::sync::Mutex;

/// The latest `progress!`, which `PrepareActivity.java` polls for.
static STATUS: Mutex<String> = Mutex::new(String::new());

pub(crate) fn show(text: String) {
    *STATUS.lock().unwrap() = text;
}

pub fn status() -> String {
    STATUS.lock().unwrap().clone()
}

/// Makes everything from the picked image, keeping it in `root` (the game's `paths::root`).
/// `Err` with what to tell the player when asking for the image again.
pub fn run(root: PathBuf) -> Result<(), String> {
    crate::paths::set_root(root);
    crate::android_output::redirect();
    let _ = bevy::log::tracing::subscriber::set_global_default(crate::android_output::early_logger());
    crate::disc::keep(crate::android_disc::take()?);
    // (Its error, not the maps' that would follow from the same cause, is the one to show.)
    if !crate::disc::prepare() {
        return Err(status());
    }
    let remade = crate::maps::make_builtins();
    if !crate::disc::made() {
        // (The last `progress!` says what went wrong.)
        return Err(status());
    }
    // The old maps' hashes are only known here, see `client::run`.
    if !remade.is_empty() {
        progress!("Moving your personal bests onto the remade tracks...");
        crate::maps::load();
        crate::pb::moved_maps(&remade);
    }
    Ok(())
}
