//! `MainActivity.java`'s gamepad natives, for `client::android_pad`. Called on the UI thread.

use client::android_pad::{self, Motion};
use jni::EnvUnowned;
use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jfloat, jint};

#[unsafe(no_mangle)]
pub extern "system" fn Java_elipp_ctr_1rs_MainActivity_padConnected<'caller>(
    mut env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    id: jint,
    descriptor: JString<'caller>,
    name: JString<'caller>,
    vendor: jint,
    product: jint,
) {
    env.with_env(|_| -> jni::errors::Result<()> {
        android_pad::connected(
            id,
            descriptor.to_string(),
            name.to_string(),
            vendor as u16,
            product as u16,
        );
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_elipp_ctr_1rs_MainActivity_padDisconnected(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    id: jint,
) {
    android_pad::disconnected(id);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_elipp_ctr_1rs_MainActivity_padKey(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    id: jint,
    code: jint,
    pressed: jboolean,
) {
    android_pad::key(id, code, pressed);
}

/// NaN in `l2` and `hat_x` for a pad without triggers or a hat.
#[unsafe(no_mangle)]
pub extern "system" fn Java_elipp_ctr_1rs_MainActivity_padMotion(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    id: jint,
    x: jfloat,
    y: jfloat,
    z: jfloat,
    rz: jfloat,
    l2: jfloat,
    r2: jfloat,
    hat_x: jfloat,
    hat_y: jfloat,
) {
    let motion = Motion {
        left: [x, y],
        right: [z, rz],
        triggers: (!l2.is_nan()).then_some([l2, r2]),
        hat: (!hat_x.is_nan()).then_some([hat_x, hat_y]),
    };
    android_pad::motion(id, motion);
}
