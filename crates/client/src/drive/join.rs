//! Press to join: while the screen is split, each local player ([`Device::Unclaimed`], as all
//! are after a change of `/players`) takes, in turn from the first, the first pad pressed that
//! nobody has, or a set of keys nobody has: the config's or the second. Their view says so until
//! then, and their kart coasts. One whose pad is gone ([`Device::lost`]) joins again the same way,
//! unless the pad comes back first. (Not retail: there the pads are the ports.)

use bevy::prelude::*;
use render::font::{Font, Gradient};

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
    let waiting = |d: &Device| *d == Device::Unclaimed || d.lost(&pads);
    let Some(waiting) = seats.all().iter().position(waiting) else {
        return;
    };
    let device = if let Some(pad) = pads.take_press(|pad| !seats.all().contains(&Device::Pad(pad)))
    {
        Device::Pad(pad)
    } else if !bound_taken(&seats) && take_keys(&mut keys, &config.controls, None) {
        Device::Bound
    } else if !second_taken(&seats)
        && take_keys(&mut keys, &Controls::second(), Some(&config.controls))
    {
        Device::Keys(Box::new(Controls::second()))
    } else {
        return;
    };
    seats.all_mut()[waiting] = device;
}

/// Whether a key of `controls` went down this frame, and forgets those that did (held, they would
/// drive the player who joined). Not the keys of `except`, whose they are.
fn take_keys(keys: &mut ButtonInput<KeyCode>, controls: &Controls, except: Option<&Controls>) -> bool {
    let theirs = |key: &KeyCode| {
        except.is_some_and(|other| Control::ALL.iter().any(|&c| other.keys(c).contains(key)))
    };
    let pressed: Vec<KeyCode> = (Control::ALL.iter())
        .flat_map(|&control| controls.keys(control))
        .filter(|&key| keys.just_pressed(*key) && !theirs(key))
        .copied()
        .collect();
    for &key in &pressed {
        keys.reset(key);
    }
    !pressed.is_empty()
}

fn bound_taken(seats: &Seats) -> bool {
    seats.all().contains(&Device::Bound)
}

fn second_taken(seats: &Seats) -> bool {
    seats.all().iter().any(|d| matches!(d, Device::Keys(_)))
}

/// The prompt's blink, on for the first half. For a lost pad the other half says so.
const BLINK_MS: u128 = 1500;

#[derive(Component, Default)]
pub(super) struct JoinPrompt;

pub(super) fn prompt(
    seats: Res<Seats>,
    pads: Pads,
    config: Res<Config>,
    time: Res<Time<Real>>,
    mut lines: ViewTexts<JoinPrompt>,
) {
    let on = time.elapsed().as_millis() % BLINK_MS < BLINK_MS / 2;
    let gradient = Gradient::ORANGE;
    let hop = |controls: &Controls| controls.keys(Control::Hop).first().copied();
    let key = if !bound_taken(&seats) {
        hop(&config.controls)
    } else if !second_taken(&seats) {
        hop(&Controls::second())
    } else {
        None
    };
    let text = match key.filter(|_| crate::last_input::KEYCAPS) {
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
            let lost = kart.device.lost(&pads);
            if on && (lost || *kart.device == Device::Unclaimed) {
                Some((text.clone(), gradient))
            } else if lost {
                Some(("CONTROLLER DISCONNECTED".to_string(), gradient))
            } else {
                None
            }
        },
    );
}
