//! The legend of the keys worth knowing while no race is on (a free drive, or a lobby between
//! races), at the bottom right under the speedometer and the minimap: the scoreboard in a lobby,
//! the racer menu and the menu.
//! In every view, in its player's device's glyphs. (Not retail.)

use bevy::prelude::*;
use render::font::Font;

use crate::controls::{Control, Controls};
use crate::drive::{Device, Drive};
use crate::font::CtrText;
use crate::hud;
use crate::hud_view::ViewTexts;
use crate::pad_glyph::PadGlyph;
use crate::prompt::Prompt;

/// From the right and the bottom, in pixels and lines of retail's screen. The speedometer ends at
/// line 210, and a line of keycaps is about 11 tall.
const RIGHT: f32 = 12.0;
const BOTTOM: f32 = 4.0;
/// Where the legend ends, in lines of retail's screen from the bottom: the readouts go above it.
pub(crate) const TOP: f32 = BOTTOM + 11.0;
/// Between two entries of a line.
const ENTRY_GAP: &str = "   ";

#[derive(Component, Default)]
struct KeyHints;

pub struct KeyHintsPlugin;

impl Plugin for KeyHintsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, show.run_if(crate::drive::driving));
    }
}

/// What to press, and what it does.
/// `character`: the racer menu opens (not while a lobby's cup locks the characters).
/// `scoreboard`: its key shows it (in a lobby, not split).
/// `shared`: the scoreboard's keys, which are read from the config's controls only.
fn legend(
    controls: &Controls,
    shared: &Controls,
    pad: bool,
    character: bool,
    scoreboard: bool,
) -> String {
    let board = Prompt::bound(PadGlyph::R3, shared.keys(Control::Scoreboard), "scoreboard");
    let racer_menu = Prompt::bound(PadGlyph::Select, controls.keys(Control::RacerMenu), "character");
    let menu = Prompt::new(PadGlyph::Start, KeyCode::Escape, "menu");
    (scoreboard.then_some(board).into_iter())
        .chain(character.then_some(racer_menu))
        .chain([menu])
        .map(|prompt| prompt.text(pad))
        .collect::<Vec<_>>()
        .join(ENTRY_GAP)
}

fn show(
    drive: Res<Drive>,
    config: Res<crate::config::Config>,
    last: Res<crate::last_input::LastInput>,
    race_on: Res<crate::race_on::RaceOn>,
    lobby: Option<Res<crate::lobby::Lobby>>,
    panels: Query<&InheritedVisibility, With<crate::pause::Panel>>,
    mut blocks: ViewTexts<KeyHints>,
) {
    #[cfg(target_arch = "wasm32")]
    let touch = crate::web::has_touch();
    #[cfg(not(target_arch = "wasm32"))]
    let touch = false;
    // (A box up, the menu's, the help's, a racer menu, has the keys.)
    let boxed = panels.iter().any(|v| v.get());
    let shown = !touch && !boxed && !race_on.is_on();
    let character = !lobby.as_ref().is_some_and(|l| l.characters_locked());
    let scoreboard = lobby.is_some_and(|l| l.is_open()) && crate::scoreboard::bound(&drive);
    let gradient = crate::toast::gradient(crate::portrait_row::DIM);
    blocks.show(
        |_| {
            (
                CtrText::new("", Font::Middle, gradient).fixed(hud::PIXEL),
                Node {
                    position_type: PositionType::Absolute,
                    right: hud::x(RIGHT),
                    bottom: hud::y(BOTTOM),
                    ..default()
                },
                Pickable::IGNORE,
            )
        },
        |kart| {
            let device = &drive.views().get(kart.view).filter(|_| shown)?.device;
            // (The join prompt is up.)
            if *device == Device::Unclaimed {
                return None;
            }
            let controls = match device {
                Device::Keys(controls) => controls,
                _ => &config.controls,
            };
            let pad = last.pad_of(device);
            Some((legend(controls, &config.controls, pad, character, scoreboard), gradient))
        },
    );
}
