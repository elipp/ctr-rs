//! Which of our own input (`Device::Primary`: the keys and the pads) we last
//! used, keys or a pad, for the prompts to show its buttons: a keyboard player with a pad plugged
//! in reads keys until they pick the pad up. (Not retail.) Android always shows a pad's: the
//! touch pad draws its buttons, and a keyboard there is rare.

use bevy::input::ButtonState;
use bevy::input::gamepad::{GamepadAxisChangedEvent, GamepadButtonChangedEvent};
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::MouseButtonInput;
use bevy::picking::PickingSystems;
use bevy::picking::pointer::{PointerId, PointerLocation};
use bevy::prelude::*;
use bevy::window::{CursorMoved, CursorOptions, PrimaryWindow};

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

/// The mouse is out of use: a key or a pad was used since it last moved or clicked. Hidden and
/// hovering nothing until then ([`park_mouse`]). Touches are unaffected.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct MouseParked(bool);

/// Off every viewport.
const PARKED_AT: Vec2 = Vec2::splat(-1e6);

pub struct LastInputPlugin;

impl Plugin for LastInputPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LastInput>()
            .init_resource::<MouseParked>()
            .add_systems(
                PreUpdate,
                (
                    track.after(bevy::input::InputSystems),
                    // After the pointers take their moves, before the hover is made of them.
                    park_mouse
                        .after(track)
                        .after(PickingSystems::ProcessInput)
                        .before(PickingSystems::Backend),
                ),
            );
    }
}

/// A key or a mouse button pressed is the keys; a button pressed or a stick pushed is a pad. From the messages, not `ButtonInput`: a reader may have
/// consumed the press before this sees it.
pub(crate) fn track(
    mut keys: MessageReader<KeyboardInput>,
    mut mouse: MessageReader<MouseButtonInput>,
    mut buttons: MessageReader<GamepadButtonChangedEvent>,
    mut axes: MessageReader<GamepadAxisChangedEvent>,
    mut moves: MessageReader<CursorMoved>,
    held: Res<ButtonInput<MouseButton>>,
    pads: Pads,
    mut last: ResMut<LastInput>,
    mut parked: ResMut<MouseParked>,
) {
    // (`Pads` has none while the window is not focused.)
    let ours = |pad: Entity| pads.entities().any(|(entity, _)| entity == pad);
    let pressed = |state: ButtonState| state == ButtonState::Pressed;
    let button = buttons.read().filter(|b| pressed(b.state)).map(|b| b.entity);
    let axis = (axes.read())
        .filter(|a| a.value.abs() > crate::drive::MENU_STICK)
        .map(|a| a.entity);
    let pad = button.chain(axis).filter(|&pad| ours(pad)).last();
    let (mut key, mut tapped) = (false, false);
    for k in keys.read().filter(|k| pressed(k.state)) {
        key = true;
        tapped |= !k.repeat;
    }
    let clicked = mouse.read().filter(|m| pressed(m.state)).count() > 0;
    // (Some platforms send moves that go nowhere.)
    let moved = moves.read().filter(|m| m.delta != Some(Vec2::ZERO)).count() > 0;
    if moved || clicked {
        parked.set_if_neq(MouseParked(false));
    } else if (tapped || pad.is_some()) && held.get_pressed().next().is_none() {
        // (Not in a drag: its release would miss what it holds.)
        parked.set_if_neq(MouseParked(true));
    }
    let now = if pad.is_some() {
        LastInput::Pad
    } else if key || clicked {
        LastInput::Keys
    } else {
        return;
    };
    // (Not set unchanged: readers may go by its change ticks.)
    last.set_if_neq(now);
}

/// Hiding alone is not enough: menus respawn their rows, and one that appears under a still mouse
/// gets a `PointerOver`, which would take the pick from the keys or the pad.
fn park_mouse(
    parked: Res<MouseParked>,
    mut windows: Query<(&Window, &mut CursorOptions), With<PrimaryWindow>>,
    mut pointers: Query<(&PointerId, &mut PointerLocation)>,
) {
    let Ok((window, mut cursor)) = windows.single_mut() else {
        return;
    };
    if cursor.visible == parked.0 {
        cursor.visible = !parked.0;
    }
    for (id, mut pointer) in &mut pointers {
        if *id != PointerId::Mouse {
            continue;
        }
        // Moved away, not `None`: without a location Bevy sends no `PointerOut`, and what was
        // hovered would stay lit.
        let at = match &pointer.location {
            Some(at) if parked.0 && at.position != PARKED_AT => PARKED_AT,
            // A click without a move: back to where the mouse is.
            Some(at) if !parked.0 && at.position == PARKED_AT => match window.cursor_position() {
                Some(at) => at,
                None => continue,
            },
            _ => continue,
        };
        if let Some(location) = &mut pointer.location {
            location.position = at;
        }
    }
}
