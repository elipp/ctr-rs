//! Where the client keeps its files. A debug build (`cargo run`) uses the checkout's `assets/`;
//! a release build keeps them per user, in `%APPDATA%\ctr-rs` on Windows,
//! `~/Library/Application Support/ctr-rs` on macOS and `~/.config/ctr-rs` elsewhere. On Android,
//! in either build, the app's folder on shared storage (`/sdcard/Android/data/<package>/files`),
//! which `adb push` and a file manager reach, or its internal one where that can't be written.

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

/// The app's external folder, if Android gave one, and the root picked from it (see [`pick`]).
#[cfg(target_os = "android")]
static ROOTS: std::sync::OnceLock<(Option<PathBuf>, PathBuf)> = std::sync::OnceLock::new();

/// `PrepareActivity.java`'s process has no `AndroidApp` to ask: it gives the same two folders.
#[cfg(target_os = "android")]
pub fn set_roots(external: Option<PathBuf>, internal: PathBuf) {
    let picked = pick(external, Some(internal));
    ROOTS.set(picked).expect("the root is set once, before it is read");
}

#[cfg(target_os = "android")]
fn roots() -> &'static (Option<PathBuf>, PathBuf) {
    ROOTS.get_or_init(|| {
        let app = bevy::android::ANDROID_APP
            .get()
            .expect("`android_main` keeps the app before `run`");
        pick(app.external_data_path(), app.internal_data_path())
    })
}

/// The external folder (`<storage>/Android/data/<package>/files`, which `adb push` and a file
/// manager reach) if a file can be written in it, else the internal one. Some devices fail to make
/// the external folder, and every file in it then fails as missing (os error 2). Both processes
/// pick alike.
#[cfg(target_os = "android")]
fn pick(external: Option<PathBuf>, internal: Option<PathBuf>) -> (Option<PathBuf>, PathBuf) {
    let writable = |dir: &PathBuf| {
        let probe = dir.join(".writable");
        std::fs::create_dir_all(dir)
            .and_then(|()| std::fs::write(&probe, b""))
            .and_then(|()| std::fs::remove_file(&probe))
            .is_ok()
    };
    let root = match (&external, internal) {
        (Some(external), _) if writable(external) => external.clone(),
        (_, Some(internal)) => internal,
        (Some(external), None) => external.clone(),
        (None, None) => panic!("an Android app has a folder of its own"),
    };
    (external, root)
}

#[cfg(target_os = "android")]
pub fn root() -> PathBuf {
    roots().1.clone()
}

/// The external folder when it could not be written, so the internal one is used instead: for the
/// output log to say.
#[cfg(target_os = "android")]
pub fn unwritable_external() -> Option<PathBuf> {
    let (external, root) = roots();
    external.clone().filter(|e| e != root)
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
/// before this one's: in the shared `Documents/`, which any file manager shows, of the storage
/// the external folder is in (`<storage>/Android/data/<package>/files`), even when the root is
/// the internal one.
#[cfg(target_os = "android")]
pub fn shared_output_logs() -> Option<(PathBuf, PathBuf)> {
    let external = roots().0.as_ref()?;
    let storage = external.ancestors().nth(4)?;
    if !external.starts_with(storage.join("Android/data")) {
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

/// What `/screenshot` saves (`screenshot.rs`).
#[cfg(not(target_arch = "wasm32"))]
pub fn screenshots() -> PathBuf {
    root().join("screenshots")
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
