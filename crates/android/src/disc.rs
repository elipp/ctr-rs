//! `MainActivity.java`'s disc image native, for `client::android_disc`. Called on the UI thread,
//! before the game starts.

use jni::EnvUnowned;
use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{JClass, JString};
use jni::sys::jint;

/// `fd` is -1 when the document could not be opened, and `error` says why ("" otherwise).
#[unsafe(no_mangle)]
pub extern "system" fn Java_elipp_ctr_1rs_MainActivity_discPicked<'caller>(
    mut env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    fd: jint,
    name: JString<'caller>,
    error: JString<'caller>,
) {
    env.with_env(|_| -> jni::errors::Result<()> {
        client::android_disc::picked(fd, name.to_string(), error.to_string());
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
