//! Android throws stdout and stderr away: they go to `ctr-rs.output.txt` in `Documents/` instead
//! (see `paths.rs`), and with them Bevy's log, which goes to stderr as well as to logcat. Fresh
//! per run, the last run's moved to `ctr-rs.last-output.txt`, so a start after a hang still has
//! it. `PrepareActivity.java`'s process is a run of its own, so the game starting after it moves
//! its log aside.

use std::os::fd::AsRawFd;
use std::path::Path;

pub fn redirect() {
    let file = crate::paths::shared_output_logs()
        .and_then(|(path, last)| create(&path, &last))
        .or_else(|| {
            let (path, last) = crate::paths::private_output_logs();
            create(&path, &last)
        });
    // (Not made: nowhere to say so.)
    let Some(file) = file else {
        return;
    };
    // SAFETY: `file` is open; 1 and 2 are then the same file as it, which they stay once it closes.
    unsafe {
        libc::dup2(file.as_raw_fd(), libc::STDOUT_FILENO);
        libc::dup2(file.as_raw_fd(), libc::STDERR_FILENO);
    }
    if let Some(external) = crate::paths::unwritable_external() {
        eprintln!(
            "{} can't be written to: the game's files are in {} instead",
            external.display(),
            crate::paths::root().display()
        );
    }
}

fn create(path: &Path, last: &Path) -> Option<std::fs::File> {
    let _ = std::fs::rename(path, last);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::File::create(path).ok()
}

/// What logs before Bevy's `LogPlugin` does, and instead of it in `PrepareActivity.java`'s process,
/// which has no Bevy: stderr, filtered as `LogPlugin` does (`info`, ours, then `RUST_LOG`).
pub fn early_logger() -> impl bevy::log::tracing::Subscriber + Send + Sync {
    use bevy::log::tracing_subscriber::{EnvFilter, fmt};
    fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter(EnvFilter::new(format!(
            "info,{},{}",
            crate::log_filter(),
            std::env::var(EnvFilter::DEFAULT_ENV).unwrap_or_default()
        )))
        .finish()
}
