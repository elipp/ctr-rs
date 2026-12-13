//! "WRONG WAY!" over the middle of the screen, in the large font, orange, while our kart (or the
//! one we watch) drives against the track and has for long enough (`UI_RenderFrame_Racing`,
//! `vehicle::lap::wrong_way`). It flashes with the race's clock: on while its bit 0x80 is, a
//! little under four times a second. Not while the race is paused, nor in a free drive. What the masks say of it is
//! `howl`'s.

use bevy::prelude::*;
use render::font::{Font, Gradient};

use crate::font::CtrText;
use crate::hud;
use crate::hud_view::ViewTexts;

/// The bit of the race's clock (`elapsedEventTime`, in milliseconds) that the text is on with.
const FLASH_BIT: i32 = 0x80;

/// The line across the view that holds the text.
#[derive(Component, Default)]
struct WrongWay;

pub struct WrongWayPlugin;

impl Plugin for WrongWayPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, show.run_if(crate::drive::driving));
    }
}

const TEXT: &str = "WRONG WAY!";

fn show(
    sim: Res<crate::props::Sim>,
    menu: Res<crate::pause::PauseMenu>,
    mut lines: ViewTexts<WrongWay>,
) {
    let race = &*sim.race;
    let flash = race.mode.is_race() && race.event_ms & FLASH_BIT != 0 && !menu.open;
    lines.show(
        |_| {
            crate::bands::line(
                crate::bands::Band::WrongWay,
                CtrText::new(TEXT, Font::Large, Gradient::ORANGE).fixed(hud::PIXEL),
            )
        },
        |kart| {
            (flash && vehicle::lap::wrong_way(kart.driver))
                .then(|| (TEXT.to_string(), Gradient::ORANGE))
        },
    );
}
