//! `PrepareActivity.java`'s natives: the picked disc image for `client::android_disc`, and making
//! the files from it (`client::android_prepare`), on a thread of its own.

use std::path::PathBuf;

use jni::EnvUnowned;
use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{JClass, JString};
use jni::sys::jint;

/// `fd` is -1 when the document could not be opened, and `error` says why ("" otherwise).
#[unsafe(no_mangle)]
pub extern "system" fn Java_elipp_ctr_1rs_PrepareActivity_discPicked<'caller>(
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

/// What to tell the player when asking for the image again, "" once all is made.
#[unsafe(no_mangle)]
pub extern "system" fn Java_elipp_ctr_1rs_PrepareActivity_prepare<'caller>(
    mut env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    external: JString<'caller>,
    internal: JString<'caller>,
) -> JString<'caller> {
    env.with_env(|env| -> jni::errors::Result<_> {
        // ("" when Android has no external folder for the app.)
        let external = Some(external.to_string())
            .filter(|e| !e.is_empty())
            .map(PathBuf::from);
        let internal = PathBuf::from(internal.to_string());
        let why = client::android_prepare::run(external, internal).err();
        env.new_string(why.unwrap_or_default())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// The step `prepare` is at, as it would be told.
#[unsafe(no_mangle)]
pub extern "system" fn Java_elipp_ctr_1rs_PrepareActivity_status<'caller>(
    mut env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
) -> JString<'caller> {
    env.with_env(|env| -> jni::errors::Result<_> {
        env.new_string(client::android_prepare::status())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
