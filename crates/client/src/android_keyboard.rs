//! The on-screen keyboard on Android, for the command line (`command.rs`): what the page's text
//! field is in a browser (`web.rs`), with the same calls. GameActivity's own text field takes the
//! typing, but winit drops its text events, so the field is read whole each frame instead. The
//! keyboard's action key comes as an event winit drops too: the field is multi-line, so that
//! Return types a line break in it instead.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use bevy::android::ANDROID_APP;
use bevy::android::android_activity::input::{
    ImeOptions, InputType, TextInputAction, TextInputState, TextSpan,
};

/// What the field held when last read or set: what it holds that differs was typed.
static FIELD: Mutex<String> = Mutex::new(String::new());
static OPEN: AtomicBool = AtomicBool::new(false);
/// In physical pixels, from `MainActivity.java`'s insets.
static INSET: AtomicI32 = AtomicI32::new(0);

/// `EditorInfo.IME_FLAG_NO_EXTRACT_UI`, which `ImeOptions` lacks: in landscape the keyboard would
/// otherwise cover the whole screen with its own copy of the field.
const NO_EXTRACT_UI: u32 = 0x1000_0000;

/// What the field holds, once each time it changes.
pub fn take_typed() -> Option<String> {
    let app = ANDROID_APP.get()?;
    let text = app.text_input_state().text;
    let mut field = FIELD.lock().unwrap();
    (*field != text).then(|| {
        field.clone_from(&text);
        text
    })
}

/// Shows the keyboard while the line is open, and keeps the field's text the line's. (`_menu_open`
/// is for the page's touch buttons, which Android doesn't have.)
pub fn show_line(open: bool, text: &str, _menu_open: bool) {
    let Some(app) = ANDROID_APP.get() else { return };
    // (Set before it shows: the keyboard reads the editor info as it attaches.)
    if open && !OPEN.load(Ordering::Relaxed) {
        app.set_ime_editor_info(
            InputType::TYPE_CLASS_TEXT
                | InputType::TYPE_TEXT_FLAG_MULTI_LINE
                | InputType::TYPE_TEXT_FLAG_NO_SUGGESTIONS,
            TextInputAction::None,
            ImeOptions::IME_FLAG_NO_FULLSCREEN | ImeOptions::from_bits_retain(NO_EXTRACT_UI),
        );
    }
    let mut field = FIELD.lock().unwrap();
    if *field != text {
        // (Java's offsets are UTF-16 units.)
        let end = text.encode_utf16().count();
        app.set_text_input_state(TextInputState {
            text: text.to_string(),
            selection: TextSpan { start: end, end },
            compose_region: None,
        });
        *field = text.to_string();
    }
    drop(field);
    if OPEN.swap(open, Ordering::Relaxed) != open {
        show(open);
    }
}

/// The touch button that opens the line brings the keyboard back too, after Back hid it.
pub fn show(shown: bool) {
    let Some(app) = ANDROID_APP.get() else { return };
    if shown {
        app.show_soft_input(true);
    } else {
        app.hide_soft_input(false);
    }
}

pub fn set_inset(px: i32) {
    INSET.store(px, Ordering::Relaxed);
}

/// How far up from the bottom of the window the keyboard reaches, in physical pixels.
pub fn keyboard_inset() -> f32 {
    INSET.load(Ordering::Relaxed) as f32
}
