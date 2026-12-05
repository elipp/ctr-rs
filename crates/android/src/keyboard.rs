//! `MainActivity.java`'s keyboard native, for `client::android_keyboard`. Called on the UI thread.

use jni::EnvUnowned;
use jni::objects::JClass;
use jni::sys::jint;

#[unsafe(no_mangle)]
pub extern "system" fn Java_elipp_ctr_1rs_MainActivity_keyboardInset(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    bottom: jint,
) {
    client::android_keyboard::set_inset(bottom);
}
