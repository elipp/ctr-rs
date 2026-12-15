//! What a panic leaves behind: with no console window (a release build on Windows) it would go
//! unseen, so the message and a backtrace are written to `crash.log` (see `paths.rs`), and a
//! panic of the main thread is also shown in a dialog on Windows. A panic of another thread
//! (the network's, say) only goes to the log; the program may well go on without it.
//!
//! In a browser there are no files, and a panic ends the program whichever task it is in: the
//! message goes to the browser's console, and to the page (`web.rs`), which says the game has
//! crashed and offers to start it again.

use std::sync::OnceLock;

use bevy::prelude::*;

use crate::command::Action;
use crate::toast::Toast;

/// Whether the run before this one left a `crash.log`; set once by `install`, before the app.
static CRASHED_LAST_TIME: OnceLock<bool> = OnceLock::new();

pub fn crashed_last_time() -> bool {
    CRASHED_LAST_TIME.get().copied().unwrap_or(false)
}

pub struct CrashPlugin;

impl Plugin for CrashPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, tell).add_systems(Update, (copy, panic));
    }
}

fn tell(mut toasts: MessageWriter<Toast>) {
    if crashed_last_time() {
        toasts.write(Toast::warning(
            "The game crashed last time.\nUse Copy crash log in the menu to send the details.",
            8000,
        ));
    }
}

/// `/crashlog`.
fn copy(mut actions: MessageReader<Action>, mut toasts: MessageWriter<Toast>) {
    if !actions.read().any(|action| matches!(action, Action::CopyCrashLog)) {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(text) = std::fs::read_to_string(crate::paths::last_crash_log()) {
        crate::clipboard::copy(text);
        toasts.write(Toast::success("Crash log copied to the clipboard", 3000));
        return;
    }
    toasts.write(Toast::new("No crash log to copy", 2500));
}

/// `/debug panic`.
fn panic(mut actions: MessageReader<Action>) {
    if actions.read().any(|action| matches!(action, Action::DebugPanic)) {
        panic!("/debug panic");
    }
}

#[cfg(target_arch = "wasm32")]
pub fn install() {
    std::panic::set_hook(Box::new(|info| {
        console_error_panic_hook::hook(info);
        crate::web::crashed(&info.to_string());
    }));
}

#[cfg(not(target_arch = "wasm32"))]
pub fn install() {
    use std::io::Write;
    // Fresh per run, then appended to: a panic in a destructor while unwinding panics again, and
    // the first panic is the one that tells what went wrong. Moved aside, not removed, so that
    // `/crashlog` can still copy it, and only when there is one: a clean run keeps the last.
    let crashed =
        std::fs::rename(crate::paths::crash_log(), crate::paths::last_crash_log()).is_ok();
    let _ = CRASHED_LAST_TIME.set(crashed);
    // Natively, before the game: a game that crashes early never gets to show its own menu.
    // `CrashActivity.java` is in a process of its own, as `DiscActivity.java` is (`android_disc.rs`).
    #[cfg(target_os = "android")]
    if crashed {
        let log = crate::paths::last_crash_log();
        match crate::android_activity::call(jni::jni_str!("showCrash"), &log.to_string_lossy()) {
            Ok(()) => std::process::exit(0),
            Err(e) => tell!("Could not show the crash log: {e}"),
        }
    }
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let path = crate::paths::crash_log();
        let thread = std::thread::current();
        let text = format!(
            "ctr-rs {}, thread '{}': {info}\n\n{}\n",
            crate::version::VERSION,
            thread.name().unwrap_or("<unnamed>"),
            backtrace()
        );
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = file.write_all(text.as_bytes());
        }
        #[cfg(all(windows, not(debug_assertions)))]
        if std::thread::current().name() == Some("main") {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("ctr-rs")
                .set_description(format!(
                    "ctr-rs crashed: {info}\n\nDetails: {}",
                    path.display()
                ))
                .show();
        }
    }));
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn backtrace() -> String {
    std::backtrace::Backtrace::force_capture().to_string()
}

/// As a tombstone has it, which `ndk-stack -sym` and `llvm-addr2line` take: the APK's `libctr.so`
/// is stripped, so std's backtrace has no names, and it prints no addresses to look them up by.
#[cfg(target_os = "android")]
fn backtrace() -> String {
    use std::ffi::{CStr, c_void};
    use std::fmt::Write;
    let mut ips = Vec::new();
    backtrace::trace(|frame| {
        ips.push(frame.ip() as usize);
        ips.len() < 256
    });
    let mut text = String::new();
    for (i, ip) in ips.into_iter().enumerate() {
        // SAFETY: `dladdr` only fills `info`, which is plain data.
        let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
        let found = unsafe { libc::dladdr(ip as *const c_void, &mut info) } != 0;
        if !found || info.dli_fname.is_null() {
            let _ = writeln!(text, "  #{i:02} pc {ip:016x}  <unknown>");
            continue;
        }
        // SAFETY: a C string of the loader's, for as long as the library stays loaded.
        let file = unsafe { CStr::from_ptr(info.dli_fname) }.to_string_lossy();
        let pc = ip - info.dli_fbase as usize;
        let _ = writeln!(text, "  #{i:02} pc {pc:016x}  {file}");
    }
    text
}
