//! Drive mode (the default; `/debug viewer` leaves it): the kart on the keyboard, simulated by the
//! `vehicle` crate once per game tick (30 Hz), drawn between the last two
//! ticks, with a chase camera.
//!
//! * W / Up: gas (Cross), S / Down: brake and reverse (Square, stick back)
//! * A / D, Left / Right: steer
//! * Space / Shift: hop (R1), Q / Ctrl: hop (L1). Land while steering hard
//!   with one still held to drift; tap the other when the meter is nearly
//!   empty for the boost
//! * M: use the item in hand (Circle): the mask is longer with 10 wumpa fruit. A bomb or a
//!   potion is thrown backward with S held; a potion forward with E held (dropped with neither)
//! * `/debug wumpa <N>`: (debug) set the wumpa count (0 to 10, clamped)
//! * `/debug weapon <N>`: (debug) drop what is in hand and roll item N (0 to 4, 6 to 8, 10 or 11), as the
//!   roulette would (the item ids; 10 and 11 are the triple bomb and missile). Not online
//! * Left mouse button held and mouse moves: turn the camera around the kart; scroll wheel:
//!   closer or farther; double click or Home: back to the default view
//! * R: back to the starting grid
//! * H or Triangle: swap the minimap and the speedometer (`speedometer.rs`)
//! * Escape, P or Start: the pause menu (`pause.rs`)
//! * Select or C (B for the second keyboard player): that player's racer menu (`chooser.rs`)
//! * `/players <1 to 8>`: share the screen (offline). The second player takes a free pad, or the
//!   keyboard's I J K L (U, O hop, `;` item, Y aim); the others take pads (`split.rs`)
//!
//! Not in the sim yet: turbo pads (they are applied in kart-against-kart), items, the
//! start-of-race countdown, other karts. Falling off the track is a mask grab: Aku Aku
//! or Uka Uka (`mask.rs`) carries the kart back to the track.

mod chooser;
mod follow;
mod input;
mod join;
mod local;
mod overlay;
mod pose;
mod practice;
mod split;
mod tick;

use bevy::prelude::*;
use race::KartSpec;
use vehicle::Driver;

use crate::Track;
use follow::{chase, chase_extra};
use overlay::{hud, lobby_hud, reserves_hud, reward_hud, split_toast, wumpa_hud};
use tick::{debug_actions, drive_tick};

pub use follow::{ChaseCamera, MainView, ViewOf};
pub(crate) use follow::push_buffer_view;
pub use chooser::Chosen;
pub use practice::PracticeAsk;
pub(crate) use practice::{Practice, RunUpKart};
pub(crate) use input::{Consume, Controller, Device, MENU_STICK, Pads, Seats};
pub(crate) use local::LocalView;
pub(crate) use split::{Grid, HudCamera, SplitLayout, UnderCamera, window_rect};
pub(crate) use overlay::spawn_hud;
pub(crate) use pose::{Pose, animation_pose, pose_of, rotation_of};

/// The kart model's entity: its pose is the interpolated pose of the sim.
#[derive(Component)]
pub struct Kart;

/// A kart of another local player (`/players`), as opposed to one of a lobby (`remote.rs`).
#[derive(Component)]
pub struct Extra;

/// The most players that can share the screen.
pub const MAX_PLAYERS: usize = 8;

/// How many players share the screen (`/players`): the first is ours.
#[derive(Resource)]
pub struct LocalPlayers(pub usize);

/// What the viewer keeps of driving: a view for each local player, the first of them ours. The
/// race itself, our kart in it included, is [`crate::props::Sim`].
#[derive(Resource)]
pub struct Drive {
    pub(crate) character: usize,
    anim_num_frames: [u16; 8],
    /// The local players' views (never none): the camera, the weather and the poses to draw
    /// between ticks, of each.
    views: Vec<LocalView>,
}

impl Drive {
    /// Driving for `driver`, the kart of `character` on the grid.
    pub fn new(
        track: &Track,
        driver: &Driver,
        character: usize,
        anim_num_frames: [u16; 8],
    ) -> Drive {
        Drive {
            views: vec![LocalView::new(track, driver, 0, input::Device::Primary)],
            character,
            anim_num_frames,
        }
    }

    /// Our view, the first one: it is what the HUD and the sounds go by.
    pub(crate) fn own(&mut self) -> &mut LocalView {
        &mut self.views[0]
    }

    /// The local players' views, ours first.
    pub(crate) fn views(&self) -> &[LocalView] {
        &self.views
    }

    pub(crate) fn weather(&self) -> &crate::weather::WeatherView {
        &self.views[0].weather
    }

    pub(crate) fn confetti(&self) -> &crate::confetti::ConfettiView {
        &self.views[0].confetti
    }

    /// Our kart is of `character` now, with a model whose animations have `anim_num_frames`.
    pub(crate) fn set_character(&mut self, character: usize, anim_num_frames: [u16; 8]) {
        self.character = character;
        self.anim_num_frames = anim_num_frames;
    }

    /// The karts of the local players, in the order of their slots.
    pub fn specs(&self) -> Vec<KartSpec> {
        let extras = self.views.iter().skip(1).filter_map(|view| view.spec);
        std::iter::once(self.spec()).chain(extras).collect()
    }

    /// Our kart, as a race takes it.
    pub fn spec(&self) -> KartSpec {
        KartSpec {
            character: self.character,
            anim_num_frames: self.anim_num_frames,
            bot: false,
            line: None,
        }
    }
}

/// Whether the race is on, and not the viewer or the podium: the systems of the race run only
/// then, and `Drive` exists only then.
pub(crate) fn driving(mode: Option<Res<State<crate::Mode>>>) -> bool {
    mode.is_some_and(|mode| *mode.get() == crate::Mode::Drive)
}

pub struct DrivePlugin;

impl Plugin for DrivePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(LocalPlayers(1))
            .init_resource::<Chosen>()
            .init_resource::<Seats>()
            .add_systems(
                PreUpdate,
                // (After the pause menu, which takes the presses while it or the console is open.)
                join::claim.after(crate::pause::input).run_if(driving),
            )
            .init_resource::<practice::Practice>()
            .init_resource::<crate::pb::BestSplits>()
            .add_systems(Update, (practice::input, practice::build).run_if(driving))
            .init_resource::<chooser::ChooserPointer>()
            .init_resource::<chooser::RacerMenuAsked>()
            .add_systems(
                Update,
                (chooser::ask, chooser::input, chooser::sync, chooser::show)
                    .chain()
                    .before(crate::command::open)
                    .before(crate::speedometer::toggle)
                    .run_if(driving),
            )
            .insert_resource(crate::exhaust::Particles::new())
            .init_gizmo_group::<crate::weather::WeatherGizmos>()
            .init_resource::<crate::flash::Flashes>()
            .add_systems(Update, overlay::debug_text_command)
            .add_systems(
                FixedUpdate,
                (
                    drive_tick,
                    practice::step,
                    crate::ghost::step,
                    crate::flash::step,
                    crate::projectile::tick,
                )
                    .chain()
                    .run_if(driving),
            )
            .add_systems(
                Update,
                // (Before whatever despawns karts: it queues commands on them, which panic if the
                // despawn is applied first. Not after: it would put a new race's karts in the
                // racers of the sim before it.)
                crate::kart::follow_racer
                    .before(crate::kart::reap)
                    .before(crate::remote::build)
                    .before(split::sync)
                    .run_if(driving),
            )
            .add_systems(
                Update,
                (
                    crate::kart::reap,
                    crate::kart::animate,
                    crate::bodies::pose,
                    crate::bodies::cut,
                    crate::kart::show,
                    // (Before whatever despawns karts, as `follow_racer` above.)
                    crate::submerge::cut
                        .before(crate::remote::build)
                        .before(split::sync),
                    chase,
                    chase_extra,
                    debug_actions,
                    crate::projectile::place,
                    crate::rain::draw.run_if(crate::fx::beaker_rain),
                    crate::weather::set_width.before(crate::weather::draw),
                    crate::weather::draw.run_if(crate::fx::weather),
                    crate::confetti::draw,
                    crate::spider::draw_webs,
                    crate::spider::shadows,
                    crate::flash::show,
                    (hud, lobby_hud, wumpa_hud, split_toast, reserves_hud, reward_hud).chain(),
                )
                    .chain()
                    .distributive_run_if(driving),
            )
            .add_systems(
                Update,
                (
                    split::sync,
                    // (After the views and the gaps that `sync` makes are in.)
                    split::layout.after(split::sync),
                    join::prompt.after(split::sync),
                    crate::shadow::update.after(crate::kart::show),
                    crate::flame::update,
                    crate::skid::update.after(crate::kart::show),
                    crate::exhaust::update_sparks.after(crate::kart::show),
                    crate::exhaust::update_shared.after(crate::kart::show),
                    crate::mask::update.after(crate::kart::show),
                    crate::shield::update.after(crate::kart::show).after(chase),
                    // (After whatever despawns the canvases its plates go in.)
                    crate::names::overhead
                        .after(crate::kart::show)
                        .after(chase_extra)
                        .after(split::sync)
                        .after(crate::hud_view::target),
                )
                    .run_if(driving),
            )
            .add_systems(
                PostUpdate,
                crate::exhaust::update
                    .before(TransformSystems::Propagate)
                    .run_if(driving),
            );
    }
}
