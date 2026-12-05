//! Gamepads on Android, where gilrs has no backend (and isn't built: `Cargo.toml`). `MainActivity.java` takes the pads' keys,
//! sticks and (dis)connections before GameActivity sees them and hands them over through
//! `ctr-android`'s JNI functions, on the UI thread: they wait here for the next frame. They have
//! to be taken in Java: GameActivity's glue drops every motion event that isn't the touchscreen's,
//! and winit gives the keys it does pass on no pad to belong to.

use std::collections::HashMap;
use std::sync::Mutex;

use bevy::input::InputSystems;
use bevy::input::gamepad::{
    GamepadAxis, GamepadButton, GamepadConnection, GamepadConnectionEvent,
    RawGamepadAxisChangedEvent, RawGamepadButtonChangedEvent, RawGamepadEvent,
};
use bevy::prelude::*;

enum PadEvent {
    Connected {
        id: i32,
        descriptor: String,
        name: String,
        vendor: u16,
        product: u16,
    },
    Disconnected(i32),
    Key {
        id: i32,
        code: i32,
        pressed: bool,
    },
    Motion {
        id: i32,
        motion: Motion,
    },
}

/// One `MotionEvent`'s axes, as Android has them: y is down. `None` for a pad without them: their
/// buttons are keys instead, which 0s from every move of a stick would let go of.
pub struct Motion {
    pub left: [f32; 2],
    pub right: [f32; 2],
    pub triggers: Option<[f32; 2]>,
    pub hat: Option<[f32; 2]>,
}

static QUEUE: Mutex<Vec<PadEvent>> = Mutex::new(Vec::new());

fn push(event: PadEvent) {
    QUEUE.lock().unwrap().push(event);
}

/// `id` is Android's `InputDevice` id, which is new each time a pad connects; `descriptor` stays
/// the pad's. Vendor and product are 0 when Android doesn't know them.
pub fn connected(id: i32, descriptor: String, name: String, vendor: u16, product: u16) {
    push(PadEvent::Connected {
        id,
        descriptor,
        name,
        vendor,
        product,
    });
}

pub fn disconnected(id: i32) {
    push(PadEvent::Disconnected(id));
}

/// `code` is Android's `KeyEvent` key code.
pub fn key(id: i32, code: i32, pressed: bool) {
    push(PadEvent::Key { id, code, pressed });
}

pub fn motion(id: i32, motion: Motion) {
    push(PadEvent::Motion { id, motion });
}

pub struct AndroidPadPlugin;

impl Plugin for AndroidPadPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Pads>()
            .add_systems(PreUpdate, drain.before(InputSystems));
    }
}

/// A pad's entity is kept for when it comes back, as gilrs does: a split-screen player holds on
/// to theirs (`Device::Pad`). Android gives it a new id then, so it is found by its descriptor.
#[derive(Resource, Default)]
struct Pads {
    by_descriptor: HashMap<String, Entity>,
    /// The connected ones.
    by_id: HashMap<i32, Entity>,
}

fn drain(
    mut commands: Commands,
    mut pads: ResMut<Pads>,
    mut raw: MessageWriter<RawGamepadEvent>,
    mut connections: MessageWriter<GamepadConnectionEvent>,
) {
    let events = std::mem::take(&mut *QUEUE.lock().unwrap());
    for event in events {
        let connection = |pad, connection| {
            let event = GamepadConnectionEvent::new(pad, connection);
            (event.clone().into(), event)
        };
        match event {
            PadEvent::Connected {
                id,
                descriptor,
                name,
                vendor,
                product,
            } => {
                let pad = *(pads.by_descriptor)
                    .entry(descriptor)
                    .or_insert_with(|| commands.spawn_empty().id());
                pads.by_id.insert(id, pad);
                let (r, c) = connection(
                    pad,
                    GamepadConnection::Connected {
                        name,
                        vendor_id: (vendor != 0).then_some(vendor),
                        product_id: (product != 0).then_some(product),
                    },
                );
                raw.write(r);
                connections.write(c);
            }
            PadEvent::Disconnected(id) => {
                let Some(pad) = pads.by_id.remove(&id) else { continue };
                let (r, c) = connection(pad, GamepadConnection::Disconnected);
                raw.write(r);
                connections.write(c);
            }
            PadEvent::Key { id, code, pressed } => {
                let (Some(&pad), Some(button)) = (pads.by_id.get(&id), button(code)) else {
                    continue;
                };
                let value = if pressed { 1.0 } else { 0.0 };
                raw.write(RawGamepadButtonChangedEvent::new(pad, button, value).into());
            }
            PadEvent::Motion { id, motion } => {
                let Some(&pad) = pads.by_id.get(&id) else { continue };
                let axes = [
                    (GamepadAxis::LeftStickX, motion.left[0]),
                    (GamepadAxis::LeftStickY, -motion.left[1]),
                    (GamepadAxis::RightStickX, motion.right[0]),
                    (GamepadAxis::RightStickY, -motion.right[1]),
                ];
                for (axis, value) in axes {
                    raw.write(RawGamepadAxisChangedEvent::new(pad, axis, value).into());
                }
                let triggers = motion.triggers.into_iter().flat_map(|[l, r]| {
                    [
                        (GamepadButton::LeftTrigger2, l),
                        (GamepadButton::RightTrigger2, r),
                    ]
                });
                let on = |b: bool| if b { 1.0 } else { 0.0 };
                let hat = motion.hat.into_iter().flat_map(|[x, y]| {
                    [
                        (GamepadButton::DPadLeft, on(x < -0.5)),
                        (GamepadButton::DPadRight, on(x > 0.5)),
                        (GamepadButton::DPadUp, on(y < -0.5)),
                        (GamepadButton::DPadDown, on(y > 0.5)),
                    ]
                });
                for (button, value) in triggers.chain(hat) {
                    raw.write(RawGamepadButtonChangedEvent::new(pad, button, value).into());
                }
            }
        }
    }
}

/// Android's `KEYCODE_BUTTON_*` and `KEYCODE_DPAD_*`. Its X is the left face button and Y the top.
fn button(code: i32) -> Option<GamepadButton> {
    Some(match code {
        19 => GamepadButton::DPadUp,
        20 => GamepadButton::DPadDown,
        21 => GamepadButton::DPadLeft,
        22 => GamepadButton::DPadRight,
        96 => GamepadButton::South,
        97 => GamepadButton::East,
        98 => GamepadButton::C,
        99 => GamepadButton::West,
        100 => GamepadButton::North,
        101 => GamepadButton::Z,
        102 => GamepadButton::LeftTrigger,
        103 => GamepadButton::RightTrigger,
        104 => GamepadButton::LeftTrigger2,
        105 => GamepadButton::RightTrigger2,
        106 => GamepadButton::LeftThumb,
        107 => GamepadButton::RightThumb,
        108 => GamepadButton::Start,
        109 => GamepadButton::Select,
        110 => GamepadButton::Mode,
        _ => return None,
    })
}
