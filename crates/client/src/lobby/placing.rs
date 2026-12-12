//! The place each view's kart finished in, "You came in 2nd", which stays on screen until the
//! race is over.

use super::progress::ordinal;
use crate::font::CtrText;
use crate::hud_view::ViewTexts;
use bevy::prelude::*;
use render::font::Font;

/// The row across the view that the text is centered in.
#[derive(Component, Default)]
pub(super) struct Placing;

/// How often the place changes colour, a second: slower than the countdown's, as it stays up
/// (10 hurt the eyes).
const FLASH_HZ: f32 = 5.0;

/// Shows each view's place from the moment its kart crosses the line, and hides it with the race.
pub(super) fn placing(
    race_on: Res<crate::race_on::RaceOn>,
    time: Res<Time<Real>>,
    mut rows: ViewTexts<Placing>,
) {
    // Alone against the clock, a place says nothing.
    let racing = (race_on.get())
        .is_some_and(|race| race.racing() && !race.spectating() && race.solo.is_none());
    let gradient = crate::blink::flash(crate::blink::on(time.elapsed_secs(), 1.0 / FLASH_HZ));
    rows.show(
        |_| {
            (
                GlobalZIndex(1),
                crate::bands::line(
                    crate::bands::Band::Placing,
                    CtrText::new("", Font::Large, gradient).fixed(crate::hud::PIXEL),
                ),
            )
        },
        // (It follows the sim, which a rollback can put right.)
        |kart| {
            let d = kart.driver;
            (racing && d.actions_flag_set & vehicle::actions::RACE_FINISHED != 0).then(|| {
                let place = d.driver_rank.max(0) as usize;
                (format!("You came in {}", ordinal(place)), gradient)
            })
        },
    );
}
