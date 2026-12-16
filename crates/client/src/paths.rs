//! Where the client keeps its files. A debug build (`cargo run`) uses the checkout's `assets/`;
//! a release build keeps them per user, in `%APPDATA%\ctr-rs` on Windows,
//! `~/Library/Application Support/ctr-rs` on macOS and `~/.config/ctr-rs` elsewhere. On Android,
//! in either build, the app's folder on shared storage (`/sdcard/Android/data/<package>/files`),
//! which `adb push` and a file manager reach.

use std::path::PathBuf;

#[cfg(all(debug_assertions, not(target_os = "android")))]
pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

#[cfg(all(not(debug_assertions), not(target_os = "android")))]
pub fn root() -> PathBuf {
    directories::BaseDirs::new()
        .map(|dirs| dirs.config_dir().join("ctr-rs"))
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(target_os = "android")]
static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// `PrepareActivity.java`'s process has no `AndroidApp` to ask: it gives the same folder.
#[cfg(target_os = "android")]
pub fn set_root(root: PathBuf) {
    ROOT.set(root).expect("the root is set once, before it is read");
}

#[cfg(target_os = "android")]
pub fn root() -> PathBuf {
    ROOT.get_or_init(|| {
        let app = bevy::android::ANDROID_APP
            .get()
            .expect("`android_main` keeps the app before `run`");
        app.external_data_path()
            .or_else(|| app.internal_data_path())
            .expect("an Android app has a folder of its own")
    })
    .clone()
}

/// The settings, see `config.rs`. (Not in a browser, which keeps them in the page's storage.)
pub fn config_file() -> PathBuf {
    cache().join("config.json")
}

/// The player key (`player.rs`), beside the settings. (Not in a browser: the page's storage.)
#[cfg(not(target_arch = "wasm32"))]
pub fn player_key() -> PathBuf {
    cache().join("player.key")
}

/// Where the panic that ended the last run is written, see `crash.rs`. (Not in a browser.)
#[cfg(not(target_arch = "wasm32"))]
pub fn crash_log() -> PathBuf {
    root().join("crash.log")
}

/// Where stdout and stderr go on Android, which has neither (`android_output.rs`), and the run
/// before this one's: in the shared `Documents/`, which any file manager shows, when `root` is
/// in shared storage (`<storage>/Android/data/<package>/files`).
#[cfg(target_os = "android")]
pub fn shared_output_logs() -> Option<(PathBuf, PathBuf)> {
    let root = root();
    let storage = root.ancestors().nth(4)?;
    if !root.starts_with(storage.join("Android/data")) {
        return None;
    }
    let documents = storage.join("Documents");
    Some((
        documents.join("ctr-rs.output.txt"),
        documents.join("ctr-rs.last-output.txt"),
    ))
}

/// `shared_output_logs` when those can't be written: before Android 11, which wants a permission
/// for them, or after a reinstall, as the files are the old install's.
#[cfg(target_os = "android")]
pub fn private_output_logs() -> (PathBuf, PathBuf) {
    (root().join("output.log"), root().join("last-output.log"))
}

/// `crash_log` of the last run that had one, moved aside when the next run starts.
#[cfg(not(target_arch = "wasm32"))]
pub fn last_crash_log() -> PathBuf {
    root().join("last-crash.log")
}

/// What is made from the disc image (`prepare`'s output), which can all go to make it again.
pub fn disc() -> PathBuf {
    root().join("disc")
}

/// The maps of the game's own tracks, made from the disc.
pub fn builtin_maps() -> PathBuf {
    disc().join("maps")
}

/// The maps that other players sent and the ones dropped on the window: everything in it may go
/// (`/cache purge` deletes this folder whole), and so do the ones `ctr-map import` makes.
pub fn cached_maps() -> PathBuf {
    root().join(".cache").join("custom-tracks")
}

/// The pictures we took of the maps (`track_picture.rs`): everything in it may go.
#[cfg(not(target_arch = "wasm32"))]
pub fn track_pictures() -> PathBuf {
    root().join(".cache").join("track_pictures")
}

/// The solo runs' personal bests (`pb.rs`). Lost with the folder, but nothing else depends on
/// them.
#[cfg(not(target_arch = "wasm32"))]
pub fn pbs() -> PathBuf {
    root().join(".cache").join("pbs")
}

/// The recordings of the races that weren't solo runs (`recordings.rs`), the latest few.
#[cfg(not(target_arch = "wasm32"))]
pub fn recordings() -> PathBuf {
    root().join("races")
}

/// The boards' #1 runs (`world_record.rs`), in `loader::store`: everything in it may go.
pub fn world_records() -> PathBuf {
    root().join(".cache").join("world-records")
}

fn cache() -> PathBuf {
    if cfg!(debug_assertions) {
        root().join(".cache")
    } else {
        root()
    }
}
