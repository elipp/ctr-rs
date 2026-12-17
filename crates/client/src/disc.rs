//! Finding the disc image. In order: the image the page holds (in a browser, see `web.rs`), `CTR_BIN`,
//! the `iso` of the config, and, in a debug build, `assets/ctr-u.bin`. If there is none, and
//! everything the client reads from the disc has been made already (`prepare`,
//! `maps::make_builtins`), it runs without one. Otherwise a file dialog asks for it and the
//! answer is kept in the config (on Android the picked document is not: see `android_disc.rs`); if
//! that is cancelled, the client says how to give the path and exits.

use std::path::PathBuf;
use std::sync::OnceLock;

use loader::disc::open_usa;

use crate::config::Config;
use crate::paths;

static DISC: OnceLock<Option<PathBuf>> = OnceLock::new();

/// The disc image, if the client has one; `locate` has to have run.
pub fn image() -> Option<PathBuf> {
    DISC.get().expect("the disc is located first").clone()
}

/// Where the client reads the files of the disc from: the folder it makes from the image
/// (`paths::disc`), and the image behind it, if there is one.
pub fn source() -> loader::source::Source {
    loader::source::Source::new(paths::disc(), image())
}

/// Whether everything the client reads from the disc has been made, so that it needs no image.
pub(crate) fn made() -> bool {
    use loader::source::{Check, Source};
    Source::new(paths::disc(), None).check() == Check::Ready
        && map::builtin::missing_count(&paths::builtin_maps()) == 0
}

/// Makes the files of the disc that the client reads, if the folder lacks any: the first start
/// does (it takes a while), and so does the first after an update that reads more. What went
/// wrong is printed (and `false` returned); the files that are missing are then made as they are
/// asked for.
pub fn prepare() -> bool {
    use loader::source::Check;
    let source = source();
    let why = match source.check() {
        Check::Ready => return true,
        Check::NotPrepared => "Making the files of the disc (this is done once)".to_string(),
        Check::Stale(why) => format!("Making the files of the disc again: {why}"),
        Check::Missing(needs) => format!("Making {} more files of the disc", needs.len()),
    };
    progress!("{why}...");
    let mut told = 0;
    let made = source.prepare(|done, of| {
        let tenth = (done * 10).checked_div(of).unwrap_or(10);
        if tenth > told {
            told = tenth;
            progress!("{why}... {}%", tenth * 10);
        }
    });
    match made {
        Ok(made) => {
            progress!("Made {made} files in {}", paths::disc().display());
            true
        }
        Err(e) => {
            progress!("{}", could_not_make("the files of the disc", &e));
            false
        }
    }
}

/// What to tell the player when making `what` failed with `e`.
pub(crate) fn could_not_make(what: &str, e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::StorageFull {
        tell!("{e}");
        "There isn't enough free space to set up the game (it needs around 100 MB on top of the \
         app itself). Free up some space and try again."
            .to_string()
    } else {
        format!("Could not make {what}: {e}")
    }
}

/// Finds the disc and keeps the answer for `image`, or exits the program if it is needed and
/// there is none.
pub fn locate(config: &mut Config) {
    // (A saved one that is gone was moved: no reason to stop.)
    let given = loader::disc::external()
        .or_else(|| std::env::var_os("CTR_BIN").map(PathBuf::from))
        .or_else(|| config.iso.clone().filter(|p| p.exists()))
        .or_else(dev_default);
    // A given image that is not the USA disc is told of and another asked for, rather than the
    // files made before used without it as if none was given.
    let mut why = None;
    let found = given.filter(|p| match open_usa(p) {
        Ok(_) => true,
        Err(e) => {
            why = Some(format!("{}: {e}", p.display()));
            false
        }
    });
    if found.is_none() && why.is_none() && made() {
        DISC.set(None).expect("the disc is located once");
        return;
    }
    if let Some(why) = &why {
        tell!("{why}");
    }
    let found = found.or_else(|| {
        let picked = ask(why)?;
        // (One read in place is not there to open again on the next start.)
        if loader::disc::external().as_ref() != Some(&picked) {
            config.iso = Some(picked.clone());
            if let Err(why) = config.save() {
                tell!("{why}");
            }
        }
        Some(picked)
    });
    let Some(path) = found else {
        tell!(
            "No Crash Team Racing (USA) disc image. Set CTR_BIN to its path, or \"iso\" in {}\n\
             (it is read once, to make the files of the game in {})",
            crate::paths::config_file().display(),
            paths::disc().display()
        );
        std::process::exit(1);
    };
    keep(path);
}

/// The disc image from now on, instead of `locate`'s. Every path here has passed `open_usa`.
pub(crate) fn keep(path: PathBuf) {
    tell!(
        "{}: Crash Team Racing (USA), BIGFILE.BIG {:016x}",
        path.display(),
        loader::disc::USA_FINGERPRINT
    );
    DISC.set(Some(path)).expect("the disc is located once");
}

#[cfg(debug_assertions)]
fn dev_default() -> Option<PathBuf> {
    Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/ctr-u.bin"))
        .filter(|p| p.exists())
}

#[cfg(not(debug_assertions))]
fn dev_default() -> Option<PathBuf> {
    None
}

/// Asks until the file is a disc, saying `why` first if there is a reason to; none if the
/// dialog is cancelled.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn ask(mut why: Option<String>) -> Option<PathBuf> {
    loop {
        if let Some(why) = why.take() {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("ctr-rs")
                .set_description(why)
                .show();
        }
        let file = rfd::FileDialog::new()
            .set_title("Select your Crash Team Racing (USA) disc image")
            .add_filter("Disc image", &["bin", "iso", "chd"])
            .pick_file()?;
        match open_usa(&file) {
            Ok(_) => return Some(file),
            Err(e) => {
                why = Some(format!(
                    "{}: {e}\n\nThat is not a CTR (USA) disc image.",
                    file.display()
                ))
            }
        }
    }
}

/// The system's picker, which `PrepareActivity.java` gets the answer of (`android_prepare`).
#[cfg(target_os = "android")]
fn ask(why: Option<String>) -> Option<PathBuf> {
    crate::android_disc::ask(why.as_deref().unwrap_or_default())
}

/// The page asks on a reload: there is nothing to wait for here.
#[cfg(target_arch = "wasm32")]
fn ask(why: Option<String>) -> Option<PathBuf> {
    crate::web::need_disc(
        why.as_deref()
            .unwrap_or("The files made from the disc are missing or out of date"),
    );
    None
}
