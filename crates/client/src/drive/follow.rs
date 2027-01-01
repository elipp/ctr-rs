//! The chase camera: the sim's camera between the last two ticks, orbited by the mouse.

use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit};
use bevy::prelude::*;
use render::mesh::SCALE;

use super::{Drive, Kart};
use crate::command::CommandLine;
use crate::kart::{KartMotion, KartSlot};
use crate::pause::PauseMenu;

/// Marks the camera that shows the sim's `camera::CameraDc`.
#[derive(Component)]
pub struct ChaseCamera;

/// A camera that draws a part of the picture of local player `.0` (0 is ours): its sky, its main
/// camera, or the one over them for the kart. They are put in the player's part of the screen
/// (`split::layout`).
#[derive(Component, Clone, Copy)]
pub struct ViewOf(pub usize);

/// The main camera of local player `.0`, which the sky's camera and the layout of the screen go
/// by. Ours has [`ChaseCamera`] too (the systems that follow "the camera" follow that one); the
/// others' have `OverlayCamera`, which keeps those systems off them.
#[derive(Component, Clone, Copy)]
pub struct MainView(pub usize);

impl ChaseCamera {
    pub fn new() -> ChaseCamera {
        ChaseCamera
    }
}

/// Where the camera is, what it looks at, and how it rolls.
#[derive(Clone, Copy)]
pub(crate) struct View {
    eye: Vec3,
    target: Vec3,
    /// Turns, around the view direction.
    roll: f32,
}

impl View {
    /// The camera at this view, as `chase` places it (without the orbit of the debug keys).
    pub(crate) fn transform(&self) -> Transform {
        let mut transform = Transform::from_translation(self.eye).looking_at(self.target, Vec3::Y);
        transform.rotate_local_z(self.roll * std::f32::consts::TAU);
        transform
    }

    pub(super) fn moved(self, by: Vec3) -> View {
        View {
            eye: self.eye + by,
            target: self.target + by,
            ..self
        }
    }

    /// The roll between `a` and `b`, in radians: the short way round, since the sim's angles
    /// wrap (a roll of -1 next to one of 0xfff is no turn at all).
    fn roll_between(a: &View, b: &View, t: f32) -> f32 {
        let delta = (b.roll - a.roll + 0.5).rem_euclid(1.0) - 0.5;
        (a.roll + delta * t) * std::f32::consts::TAU
    }
}

pub(super) fn view_of(camera: &camera::CameraDc) -> View {
    let (p, r) = (camera.pb_pos, camera.pb_rot);
    push_buffer_view(
        Vec3::new(p.x as f32, p.y as f32, p.z as f32),
        Vec3::new(r.x as f32, r.y as f32, r.z as f32),
    )
}

/// The view of a push buffer at `pos` (level units) turned by `rot` (0x1000 a turn): fractions of
/// either are for a camera between two ticks.
pub(crate) fn push_buffer_view(pos: Vec3, rot: Vec3) -> View {
    // The push buffer looks along its rotation, away from where the camera
    // would sit behind the look-at point (it stays put while the mask holds the kart).
    let turns = |angle: f32| angle.rem_euclid(4096.0) / 4096.0 * std::f32::consts::TAU;
    let (yaw, pitch) = (turns(rot.y), turns(0x800 as f32 - rot.x));
    let back = Vec3::new(
        yaw.sin() * pitch.cos(),
        pitch.sin(),
        yaw.cos() * pitch.cos(),
    );
    let eye = pos * SCALE;
    View {
        eye,
        target: eye - back * 256.0 * SCALE,
        roll: rot.z / 4096.0,
    }
}

/// How far the camera turns per pixel the mouse moves, in radians.
const ORBIT_SPEED: f32 = 0.004;

/// How far up or down the camera may be orbited from where the sim puts it, in radians.
const ORBIT_PITCH_MAX: f32 = 1.2;

/// The longest time between the two clicks of a double click, in seconds.
const DOUBLE_CLICK_SECS: f32 = 0.35;

/// How much the camera's distance from the kart changes per scroll line, as a factor, and the
/// nearest and farthest it can be, as factors of the distance the sim gives it.
const ZOOM_PER_LINE: f32 = 0.9;
const ZOOM_RANGE: (f32, f32) = (0.3, 5.0);

/// How long the wheel rests after scrolling the UI before it zooms: a trackpad's flick coasts on.
const SCROLL_PAUSE_SECS: f32 = 0.25;

/// How the player has turned and pulled the camera away from the sim's.
pub(super) struct Orbit {
    /// Yaw and pitch, in radians.
    angles: Vec2,
    /// The distance from the kart, as a factor.
    zoom: f32,
    /// When the left button last went down, in seconds of the app's time.
    last_click: f32,
}

impl Default for Orbit {
    fn default() -> Orbit {
        Orbit {
            angles: Vec2::ZERO,
            zoom: 1.0,
            last_click: f32::NEG_INFINITY,
        }
    }
}

/// The camera of the sim, between the last two ticks, turned around the kart as the mouse drags
/// it (left button held and move) and pulled away or closer by the scroll wheel. A double click
/// or Home puts it back. This is the view only, the sim's camera (and the rollback) do not know
/// of it.
///
/// The sim's camera follows the kart as the sim has it, but another player's kart is drawn eased
/// from where a rollback put it right (`KartMotion::absorb`): the camera is moved along by the
/// same offset, or the world would jump at each rollback while the kart drifts in the frame.
/// (Only the place: turning the view with the kart's offset would swing all of it.)
pub(super) fn chase(
    drive: Res<Drive>,
    race_on: Res<crate::race_on::RaceOn>,
    between: crate::between::Between,
    time: Res<Time<Real>>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    line: Res<CommandLine>,
    menu: Res<PauseMenu>,
    mut orbit: Local<Orbit>,
    mut ui_scrolled_at: Local<Option<f32>>,
    karts: Query<&Transform, (With<Kart>, Without<ChaseCamera>)>,
    others: Query<(&KartSlot, &KartMotion), Without<Kart>>,
    mut cameras: Query<&mut Transform, With<ChaseCamera>>,
) {
    let now = time.elapsed_secs();
    if buttons.just_pressed(MouseButton::Left) {
        if now - orbit.last_click <= DOUBLE_CLICK_SECS {
            *orbit = Orbit::default();
        } else {
            orbit.last_click = now;
        }
    }
    if buttons.pressed(MouseButton::Left) {
        orbit.angles.x -= motion.delta.x * ORBIT_SPEED;
        orbit.angles.y = (orbit.angles.y - motion.delta.y * ORBIT_SPEED)
            .clamp(-ORBIT_PITCH_MAX, ORBIT_PITCH_MAX);
    }
    if keys.just_pressed(KeyCode::Home) {
        *orbit = Orbit::default();
    }
    let lines = match scroll.unit {
        MouseScrollUnit::Line => -scroll.delta.y,
        MouseScrollUnit::Pixel => -scroll.delta.y / 40.0,
    };
    let for_ui = line.is_open()
        || menu.open
        || ui_scrolled_at.is_some_and(|at| now - at < SCROLL_PAUSE_SECS);
    if lines != 0.0 && for_ui {
        *ui_scrolled_at = Some(now);
    } else if lines != 0.0 {
        orbit.zoom = (orbit.zoom * ZOOM_PER_LINE.powf(lines)).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
    }
    let t = between.fraction();
    let (a, b) = (drive.views[0].previous_view, drive.views[0].current_view);
    let mut eye = a.eye.lerp(b.eye, t);
    let mut target = a.target.lerp(b.target, t);
    // The kart the camera follows, if it is another player's (a spectator's, or once we have
    // finished): it is drawn where its motion says.
    let watched = race_on.get().and_then(|race| {
        others
            .iter()
            .find(|(slot, _)| slot.0 == race.watching)
            .map(|(_, motion)| motion)
    });
    if let Some(motion) = watched {
        let shift = motion.eased_offset(t);
        eye += shift;
        target += shift;
    }
    let pivot = match watched {
        Some(motion) => Some(motion.pose(t).translation),
        None => karts.single().ok().map(|kart| kart.translation),
    };
    if (orbit.angles != Vec2::ZERO || orbit.zoom != 1.0)
        && let Some(pivot) = pivot
    {
        let right = (target - eye).cross(Vec3::Y).normalize_or_zero();
        let turn = Quat::from_axis_angle(Vec3::Y, orbit.angles.x)
            * Quat::from_axis_angle(right, orbit.angles.y);
        eye = pivot + turn * (eye - pivot) * orbit.zoom;
        target = pivot + turn * (target - pivot);
    }
    // The roll's sign (which way the horizon tilts) is a guess.
    let roll = View::roll_between(&a, &b, t);
    for mut transform in &mut cameras {
        transform.translation = eye;
        transform.look_at(target, Vec3::Y);
        transform.rotate_local_z(roll);
    }
}

/// The cameras of the other local players, between the last two ticks of their views. (No orbit
/// by the mouse: that is ours.)
pub(super) fn chase_extra(
    drive: Res<Drive>,
    between: crate::between::Between,
    mut cameras: Query<(&MainView, &mut Transform), Without<ChaseCamera>>,
) {
    let t = between.fraction();
    for (main, mut transform) in &mut cameras {
        let Some(view) = drive.views.get(main.0) else {
            continue;
        };
        let (a, b) = (view.previous_view, view.current_view);
        let eye = a.eye.lerp(b.eye, t);
        let target = a.target.lerp(b.target, t);
        let roll = View::roll_between(&a, &b, t);
        transform.translation = eye;
        transform.look_at(target, Vec3::Y);
        transform.rotate_local_z(roll);
    }
}
