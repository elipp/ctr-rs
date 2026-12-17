//! The disc image on Android, which the system's picker gives as a document, not a path: read in
//! place through its file descriptor (`loader::disc::keep_external`), as a browser reads the
//! image the page holds.
//!
//! The picker cannot be shown while the game waits for it: GameActivity's glue blocks the UI
//! thread until this thread takes each lifecycle event (the surface's without a timeout), and
//! taking them here would keep them from winit. So `ask` hands over to `DiscActivity.java`, in a
//! process of its own, and this one exits; that starts `PrepareActivity.java` with the picked
//! document, which it opens and hands to `picked` before making the files from it
//! (`android_prepare`), and then starts the game again.

use std::fs::File;
use std::io;
use std::os::fd::{FromRawFd, RawFd};
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use jni::jni_str;

enum Picked {
    Open { file: File, name: String },
    Failed(String),
}

static PICKED: Mutex<Option<Picked>> = Mutex::new(None);
/// The picked image once it is kept: `read` is a plain `fn`, so it is found here.
static IMAGE: OnceLock<File> = OnceLock::new();

/// `PrepareActivity.java` opened the document it was started with: `fd`, which is ours from now on,
/// or -1 and why it could not (`error`).
pub fn picked(fd: RawFd, name: String, error: String) {
    let picked = if fd < 0 {
        Picked::Failed(format!("Could not open {name}: {error}"))
    } else {
        // SAFETY: Java detached the descriptor from its `ParcelFileDescriptor` for us.
        let file = unsafe { File::from_raw_fd(fd) };
        Picked::Open { file, name }
    };
    *PICKED.lock().unwrap() = Some(picked);
}

/// The picked image, kept to be read in place at a path of its name. `Err` with why there is none
/// to read.
pub(crate) fn take() -> Result<PathBuf, String> {
    match PICKED.lock().unwrap().take() {
        None => Err("No disc image was picked.".to_string()),
        Some(Picked::Failed(why)) => Err(why),
        Some(Picked::Open { file, name }) => {
            let meta = file.metadata();
            bevy::log::debug!(target: loader::fs::TARGET, "picked {name}: {meta:?}");
            // A cloud document comes as a pipe, which cannot be read at an offset.
            let len = match meta {
                Ok(meta) if meta.is_file() => meta.len(),
                _ => {
                    return Err(format!(
                        "{name} can't be read where it is. Copy it onto the device first."
                    ));
                }
            };
            IMAGE.set(file).expect("a picked image is kept once");
            let path = PathBuf::from(&name);
            loader::disc::keep_external(path.clone(), len, read);
            match loader::disc::open_usa(&path) {
                Ok(_) => Ok(path),
                Err(e) => Err(format!(
                    "{name} is not a Crash Team Racing (USA) disc image: {e}"
                )),
            }
        }
    }
}

fn read(at: u64, buf: &mut [u8]) -> io::Result<()> {
    IMAGE.get().expect("read once kept").read_exact_at(buf, at)
}

/// Shows the picker, with `why` if it isn't empty, and ends this process: `PrepareActivity.java`
/// takes it from there.
pub(crate) fn ask(why: &str) -> ! {
    let asked = crate::android_activity::call(jni_str!("askForDisc"), why);
    match asked {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            tell!("Could not ask for the disc image: {e}");
            std::process::exit(1)
        }
    }
}
