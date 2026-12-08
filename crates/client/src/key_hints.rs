//! The legend of the keys worth knowing while no race is on (a free drive, or a lobby between
//! races), at the bottom right under the speedometer and the minimap: the scoreboard in a lobby,
//! the racer menu and the menu.
//! Only for our first player, whose keys those are. (Not retail.)

use bevy::prelude::*;
use render::font::Font;

use crate::controls::{Control, Controls};
use crate::drive::{Device, Drive};
use crate::font::CtrText;
use crate::hud;
use crate::hud_view::{HudView, HudViews, Scope};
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

#[derive(Component)]
struct KeyHints;

pub struct KeyHintsPlugin;

impl Plugin for KeyHintsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, show.run_if(crate::drive::driving));
    }
}

/// What to press, and what it does.
/// `character`: the racer menu opens (not while a lobby's cup locks the characters).
/// `lobby`: the scoreboard is there.
fn legend(controls: &Controls, pad: bool, character: bool, lobby: bool) -> String {
    let scoreboard = Prompt::bound(PadGlyph::R3, controls.keys(Control::Scoreboard), "scoreboard");
    let racer_menu = Prompt::bound(PadGlyph::Select, controls.keys(Control::RacerMenu), "character");
    let menu = Prompt::new(PadGlyph::Start, KeyCode::Escape, "menu");
    (lobby.then_some(scoreboard).into_iter())
        .chain(character.then_some(racer_menu))
        .chain([menu])
        .map(|prompt| prompt.text(pad))
        .collect::<Vec<_>>()
        .join(ENTRY_GAP)
}

#[allow(clippy::too_many_arguments)]
fn show(
    mut commands: Commands,
    hud: HudViews,
    drive: Option<Res<Drive>>,
    config: Res<crate::config::Config>,
    last: Res<crate::last_input::LastInput>,
    race_on: Res<crate::race_on::RaceOn>,
    lobby: Option<Res<crate::lobby::Lobby>>,
    panels: Query<&InheritedVisibility, With<crate::pause::Panel>>,
    mut blocks: Query<(&HudView, &mut Visibility), With<KeyHints>>,
    mut texts: Query<&mut CtrText, With<KeyHints>>,
) {
    if let Some(&view) = hud.missing_in(Scope::First, blocks.iter().map(|(v, _)| *v)).first() {
        // The first frame, or of a new level (which took the nodes away).
        commands.spawn((
            KeyHints,
            HudView(view),
            Scope::First,
            Visibility::Hidden,
            CtrText::new("", Font::Middle, crate::toast::gradient(crate::portrait_row::DIM))
                .fixed(hud::PIXEL),
            Node {
                position_type: PositionType::Absolute,
                right: hud::x(RIGHT),
                bottom: hud::y(BOTTOM),
                ..default()
            },
            Pickable::IGNORE,
        ));
        return;
    }
    let view = drive.as_ref().and_then(|d| d.views().first());
    #[cfg(target_arch = "wasm32")]
    let touch = crate::web::has_touch();
    #[cfg(not(target_arch = "wasm32"))]
    let touch = false;
    // (A box up, the menu's, the help's, a racer menu, has the keys.)
    let boxed = panels.iter().any(|v| v.get());
    let shown = view.filter(|_| !touch && !boxed && !race_on.is_on());
    for (_, mut visibility) in &mut blocks {
        visibility.set_if_neq(if shown.is_some() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
    let Some(view) = shown else {
        return;
    };
    let controls = match &view.device {
        Device::Keys(controls) => controls,
        _ => &config.controls,
    };
    let character = !lobby.as_ref().is_some_and(|l| l.characters_locked());
    let in_lobby = lobby.is_some_and(|l| l.is_open());
    let wanted = legend(controls, last.pad_of(&view.device), character, in_lobby);
    for mut text in &mut texts {
        if text.text != wanted {
            text.text = wanted.clone();
        }
    }
}
