//! Which of our own input (`Device::Primary`: the keys and the pads) we last
//! used, keys or a pad, for the prompts to show its buttons: a keyboard player with a pad plugged
//! in reads keys until they pick the pad up. (Not retail.) Android always shows a pad's: the
//! touch pad draws its buttons, and a keyboard there is rare.

use bevy::input::ButtonState;
use bevy::input::gamepad::{GamepadAxisChangedEvent, GamepadButtonChangedEvent};
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::MouseButtonInput;
use bevy::prelude::*;

use crate::drive::{Device, Pads};

/// Whether any prompt shows keycaps.
pub(crate) const KEYCAPS: bool = !cfg!(target_os = "android");

#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum LastInput {
    #[default]
    Keys,
    Pad,
}

impl LastInput {
    /// Whether our own prompts show a pad's buttons.
    pub(crate) fn pad(self) -> bool {
        !KEYCAPS || self == LastInput::Pad
    }

    /// Whether `device`'s prompts show a pad's buttons: a pad's always, a set of keys' never.
    pub(crate) fn pad_of(self, device: &Device) -> bool {
        match device {
            Device::Primary => self.pad(),
            Device::Bound | Device::Keys(_) => !KEYCAPS,
            Device::Pad(_) | Device::Unclaimed => true,
        }
    }
}

pub struct LastInputPlugin;

impl Plugin for LastInputPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LastInput>()
            .add_systems(PreUpdate, track.after(bevy::input::InputSystems));
    }
}

/// A key or a mouse button pressed is the keys; a button pressed or a stick pushed is a pad. From the messages, not `ButtonInput`: a reader may have
/// consumed the press before this sees it.
pub(crate) fn track(
    mut keys: MessageReader<KeyboardInput>,
    mut mouse: MessageReader<MouseButtonInput>,
    mut buttons: MessageReader<GamepadButtonChangedEvent>,
    mut axes: MessageReader<GamepadAxisChangedEvent>,
    pads: Pads,
    mut last: ResMut<LastInput>,
) {
    // (`Pads` has none while the window is not focused.)
    let ours = |pad: Entity| pads.entities().any(|(entity, _)| entity == pad);
    let pressed = |state: ButtonState| state == ButtonState::Pressed;
    let button = buttons.read().filter(|b| pressed(b.state)).map(|b| b.entity);
    let axis = (axes.read())
        .filter(|a| a.value.abs() > crate::drive::MENU_STICK)
        .map(|a| a.entity);
    let pad = button.chain(axis).filter(|&pad| ours(pad)).last();
    let key = keys.read().any(|k| pressed(k.state)) | mouse.read().any(|m| pressed(m.state));
    let now = if pad.is_some() {
        LastInput::Pad
    } else if key {
        LastInput::Keys
    } else {
        return;
    };
    // (Not set unchanged: readers may go by its change ticks.)
    last.set_if_neq(now);
}
