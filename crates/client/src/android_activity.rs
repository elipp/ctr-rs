//! Calls on `MainActivity.java` from the game's thread.

use bevy::android::ANDROID_APP;
use jni::objects::{JObject, JValue};
use jni::refs::Global;
use jni::strings::JNIStr;
use jni::{JavaVM, jni_sig};

/// `MainActivity.method(arg)`, a `void` method taking a `String`.
pub(crate) fn call(method: &JNIStr, arg: &str) -> Result<(), String> {
    let app = ANDROID_APP.get().ok_or("no app")?;
    // SAFETY: the app's VM, valid while `app` is.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let raw = app.activity_as_ptr() as jni::sys::jobject;
        // SAFETY: a global reference that `app` owns, valid while it is.
        let activity = unsafe { env.as_cast_raw::<Global<JObject>>(&raw)? };
        let arg = env.new_string(arg)?;
        env.call_method(
            &activity,
            method,
            jni_sig!("(Ljava/lang/String;)V"),
            &[JValue::Object(&arg)],
        )?;
        Ok(())
    })
    .map_err(|e| e.to_string())
}
