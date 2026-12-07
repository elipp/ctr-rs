//! The disc image on Android, which the system's picker gives as a document, not a path: read in
//! place through its file descriptor (`loader::disc::keep_external`), as a browser reads the
//! image the page holds.
//!
//! The picker cannot be shown while the game waits for it: GameActivity's glue blocks the UI
//! thread until this thread takes each lifecycle event (the surface's without a timeout), and
//! taking them here would keep them from winit. So `ask` hands over to `DiscActivity.java`, in a
//! process of its own, and this one exits; that starts `MainActivity` again with the picked
//! document, which it opens and hands to `picked` before the game starts.

use std::fs::File;
use std::io;
use std::os::fd::{FromRawFd, RawFd};
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use bevy::android::ANDROID_APP;
use jni::objects::{JObject, JValue};
use jni::refs::Global;
use jni::{JavaVM, jni_sig, jni_str};

enum Picked {
    Open { file: File, name: String },
    Failed(String),
}

static PICKED: Mutex<Option<Picked>> = Mutex::new(None);
/// The picked image once it is kept: `read` is a plain `fn`, so it is found here.
static IMAGE: OnceLock<File> = OnceLock::new();

/// `MainActivity.java` opened the document it was started with: `fd`, which is ours from now on,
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
/// to read, if one was picked.
pub(crate) fn take() -> Result<PathBuf, Option<String>> {
    match PICKED.lock().unwrap().take() {
        None => Err(None),
        Some(Picked::Failed(why)) => Err(Some(why)),
        Some(Picked::Open { file, name }) => {
            // A cloud document comes as a pipe, which cannot be read at an offset.
            let len = match file.metadata() {
                Ok(meta) if meta.is_file() => meta.len(),
                _ => {
                    return Err(Some(format!(
                        "{name} can't be read where it is. Copy it onto the device first."
                    )));
                }
            };
            IMAGE.set(file).expect("a picked image is kept once");
            let path = PathBuf::from(name);
            loader::disc::keep_external(path.clone(), len, read);
            Ok(path)
        }
    }
}

fn read(at: u64, buf: &mut [u8]) -> io::Result<()> {
    IMAGE.get().expect("read once kept").read_exact_at(buf, at)
}

/// Shows the picker (saying `why`, if there is a reason), and ends this process: the game starts
/// again with the picked image.
pub(crate) fn ask(why: Option<String>) -> ! {
    let app = ANDROID_APP.get().expect("`android_main` keeps the app before `run`");
    // SAFETY: the app's VM, valid while `app` is.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let asked = vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let raw = app.activity_as_ptr() as jni::sys::jobject;
        // SAFETY: a global reference that `app` owns, valid while it is.
        let activity = unsafe { env.as_cast_raw::<Global<JObject>>(&raw)? };
        let why = env.new_string(why.unwrap_or_default())?;
        env.call_method(
            &activity,
            jni_str!("askForDisc"),
            jni_sig!("(Ljava/lang/String;)V"),
            &[JValue::Object(&why)],
        )?;
        Ok(())
    });
    match asked {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            tell!("Could not ask for the disc image: {e}");
            std::process::exit(1)
        }
    }
}
