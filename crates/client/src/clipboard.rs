//! Copying to the system clipboard, wherever the game runs. (Pasting is `command.rs`'s.)

/// Puts `text` on the system clipboard. It is done on a thread of its own: on Linux the clipboard's
/// owner has to stay up to serve the paste (until something else is copied), and a failure is only
/// reported on the console.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub(crate) fn copy(text: String) {
    std::thread::spawn(move || {
        let result = arboard::Clipboard::new().and_then(|mut clipboard| {
            #[cfg(target_os = "linux")]
            {
                use arboard::SetExtLinux;
                clipboard.set().wait().text(text)
            }
            #[cfg(not(target_os = "linux"))]
            {
                clipboard.set_text(text)
            }
        });
        if let Err(e) = result {
            bevy::log::warn!("could not copy to the clipboard: {e}");
        }
    });
}

/// The page's clipboard, in a browser.
#[cfg(target_arch = "wasm32")]
pub(crate) fn copy(text: String) {
    crate::web::copy(&text);
}

#[cfg(target_os = "android")]
pub(crate) fn copy(text: String) {
    if let Err(e) = crate::android_clipboard::copy(&text) {
        bevy::log::warn!("could not copy to the clipboard: {e}");
    }
}
