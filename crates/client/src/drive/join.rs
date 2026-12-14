//! Press to join: a local player with nothing to drive with ([`Device::Unclaimed`], as each new
//! one of `/players` starts) takes the first pad pressed that nobody has, or the keyboard's
//! second set of keys. Their view says so until then, and their kart coasts. A pad pressed while
//! nobody waits becomes ours. (Not retail: there the pads are the ports.)

use bevy::prelude::*;
use render::font::{Font, Gradient};

use super::Drive;
use super::input::{Device, Pads, Seats};
use crate::config::Config;
use crate::controls::{Control, Controls};
use crate::font::CtrText;
use crate::hud;
use crate::hud_view::ViewTexts;

/// In `PreUpdate`, before the tick reads the pads: the press that joins is taken from the pad.
pub(super) fn claim(
    mut seats: ResMut<Seats>,
    mut pads: Pads,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    config: Res<Config>,
) {
    if seats.others().is_empty() {
        return;
    }
    let free =
        |pad: Entity| seats.own() != Some(pad) && !seats.others().contains(&Device::Pad(pad));
    let Some(waiting) = seats.others().iter().position(|d| *d == Device::Unclaimed) else {
        if let Some(pad) = pads.take_press(free) {
            seats.set_own(pad);
        }
        return;
    };
    let device = match pads.take_press(free) {
        Some(pad) => Device::Pad(pad),
        None if !keys_taken(&seats) => {
            let second = Controls::second();
            // (A key the config binds too is ours.)
            let pressed: Vec<KeyCode> = (Control::ALL.iter())
                .flat_map(|&control| second.keys(control))
                .copied()
                .filter(|&key| keys.just_pressed(key))
                .filter(|&key| {
                    !Control::ALL
                        .iter()
                        .any(|&c| config.controls.keys(c).contains(&key))
                })
                .collect();
            if pressed.is_empty() {
                return;
            }
            for key in pressed {
                keys.reset(key);
            }
            Device::Keys(Box::new(second))
        }
        None => return,
    };
    seats.others_mut()[waiting] = device;
}

/// Whether a player has the second set of keys.
fn keys_taken(seats: &Seats) -> bool {
    seats.others().iter().any(|d| matches!(d, Device::Keys(_)))
}

/// The prompt's blink, on for the first half.
const BLINK_MS: u128 = 1500;

#[derive(Component, Default)]
pub(super) struct JoinPrompt;

pub(super) fn prompt(
    seats: Res<Seats>,
    drive: Res<Drive>,
    time: Res<Time<Real>>,
    mut lines: ViewTexts<JoinPrompt>,
) {
    let on = time.elapsed().as_millis() % BLINK_MS < BLINK_MS / 2;
    let gradient = Gradient::ORANGE;
    let key = Controls::second().keys(Control::Hop).first().copied();
    let text = match key.filter(|_| crate::last_input::KEYCAPS && !keys_taken(&seats)) {
        Some(key) => format!(
            "PRESS ANY BUTTON OR {{key:{}}} TO JOIN",
            crate::controls::label(key)
        ),
        None => "PRESS ANY BUTTON TO JOIN".to_string(),
    };
    lines.show(
        |_| {
            crate::bands::line(
                crate::bands::Band::Join,
                CtrText::new("", Font::Large, gradient).fixed(hud::PIXEL),
            )
        },
        |kart| {
            let local = drive.views().get(kart.view)?;
            (on && local.device == Device::Unclaimed).then(|| (text.clone(), gradient))
        },
    );
}
