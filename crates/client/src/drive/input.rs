//! The player's controls: keyboard and pads, read into the sim's input. The keyboard's keys are
//! the config's (`controls.rs`).

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use race::Pad;
use vehicle::{Input, buttons};

use crate::config::Config;
use crate::controls::{Control, Controls};

/// The pads, as long as the window has focus: a pad pushed while another window is in front is not
/// ours to read.
#[derive(SystemParam)]
pub(crate) struct Pads<'w, 's> {
    pads: Query<'w, 's, (Entity, &'static mut Gamepad)>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
}

impl Pads<'_, '_> {
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Gamepad> {
        self.entities().map(|(_, pad)| pad)
    }

    /// The pads with their entities, which tell them apart.
    pub(crate) fn entities(&self) -> impl Iterator<Item = (Entity, &Gamepad)> {
        let focused = self.windows.iter().any(|w| w.focused);
        self.pads.iter().filter(move |_| focused)
    }

    /// Whether the pad is plugged in, whatever window has focus. (Bevy keeps the entity of one that
    /// is not, for when it comes back, without its `Gamepad`.)
    pub(crate) fn connected(&self, pad: Entity) -> bool {
        self.pads.contains(pad)
    }

    /// The buttons pushed or let go of this frame are not for anything that reads them later in
    /// it. Held ones stay held.
    pub(crate) fn consume(&mut self) {
        for (_, mut pad) in &mut self.pads {
            pad.digital_mut().clear();
        }
    }

    /// The first pad a button went down on this frame of those `wanted`, which forgets its
    /// buttons as if they were never pressed: the press was for whoever takes the pad, and held
    /// it would drive them.
    pub(crate) fn take_press(&mut self, wanted: impl Fn(Entity) -> bool) -> Option<Entity> {
        if !self.windows.iter().any(|w| w.focused) {
            return None;
        }
        for (entity, mut pad) in &mut self.pads {
            if wanted(entity) && pad.digital().get_just_pressed().next().is_some() {
                pad.digital_mut().reset_all();
                return Some(entity);
            }
        }
        None
    }
}

/// Clears taps a menu has taken, so that what reads them later in the frame (the speedometer's
/// Triangle) doesn't take them too: one owner per tap. The taker must run before those readers.
#[derive(SystemParam)]
pub(crate) struct Consume<'w, 's> {
    keys: ResMut<'w, ButtonInput<KeyCode>>,
    pads: Query<'w, 's, (Entity, &'static mut Gamepad)>,
    config: Res<'w, Config>,
}

impl Consume<'_, '_> {
    /// `control`'s keys and `button` of the sources `device` reads (as [`Controller::menu`]).
    pub(crate) fn tap(
        &mut self,
        device: &Device,
        control: Control,
        button: GamepadButton,
    ) {
        let keys = match device {
            Device::Primary | Device::Bound => self.config.controls.keys(control),
            Device::Keys(controls) => controls.keys(control),
            Device::Pad(_) | Device::Unclaimed => &[],
        };
        for &key in keys {
            self.keys.clear_just_pressed(key);
        }
        for (entity, mut pad) in &mut self.pads {
            let ours = match device {
                Device::Primary => true,
                Device::Bound | Device::Keys(_) | Device::Unclaimed => false,
                Device::Pad(wanted) => entity == *wanted,
            };
            if ours {
                pad.digital_mut().clear_just_pressed(button);
            }
        }
    }

    pub(crate) fn key(&mut self, key: KeyCode) {
        self.keys.clear_just_pressed(key);
    }
}

/// What a local player drives with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Device {
    /// Ours while we play alone: the keys the config binds (the pause menu changes them), and
    /// every pad.
    Primary,
    /// The keys the config binds, and no pad: a split screen's player who joined with them.
    Bound,
    /// A set of keys of its own, and no pad.
    Keys(Box<Controls>),
    /// One pad, and no keys.
    Pad(Entity),
    /// Nothing yet: the player joins with the first press of a pad or of a set of keys nobody
    /// has (`join.rs`). Their kart coasts until then.
    Unclaimed,
}

impl Device {
    /// Whether it reads the keys the config binds, whose Enter takes a menu's pick.
    pub(crate) fn bound_keys(&self) -> bool {
        matches!(self, Device::Primary | Device::Bound)
    }

    /// Whether it is a pad that is gone. Its player keeps it until they join with something else:
    /// it may come back as the same entity, though not on every platform (never on macOS).
    pub(super) fn lost(&self, pads: &Pads) -> bool {
        matches!(self, Device::Pad(pad) if !pads.connected(*pad))
    }
}

/// What each local player drives with, by view, while the screen is split; none while we play
/// alone (we are [`Device::Primary`]). Kept over levels, as `Chosen` is; a change of the count
/// has everyone join anew (`split::sync`), so that the first player can pick up a pad too.
#[derive(Resource, Default)]
pub(crate) struct Seats(Vec<Device>);

impl Seats {
    /// What local player `view` drives with.
    pub(crate) fn device(&self, view: usize) -> Device {
        match self.0.get(view) {
            Some(device) => device.clone(),
            None if self.0.is_empty() && view == 0 => Device::Primary,
            None => Device::Unclaimed,
        }
    }

    /// Everyone of `n` players joins anew.
    pub(super) fn reset(&mut self, n: usize) {
        self.0 = if n > 1 { vec![Device::Unclaimed; n] } else { Vec::new() };
    }

    /// Everyone joins anew, as many as they are; false if we play alone. Local only, so any time
    /// will do, a race or a cup too.
    pub(crate) fn reassign(&mut self) -> bool {
        self.0.fill(Device::Unclaimed);
        !self.0.is_empty()
    }

    pub(super) fn all(&self) -> &[Device] {
        &self.0
    }

    pub(super) fn all_mut(&mut self) -> &mut [Device] {
        &mut self.0
    }
}

/// The keyboard, the pads, and the keys the config binds.
#[derive(SystemParam)]
pub(crate) struct Controller<'w, 's> {
    pub keys: Res<'w, ButtonInput<KeyCode>>,
    pads: Pads<'w, 's>,
    config: Res<'w, Config>,
}

impl Controller<'_, '_> {
    /// The keys and the pads `device` reads.
    fn sources<'a>(&'a self, device: &'a Device) -> (Option<&'a Controls>, Vec<&'a Gamepad>) {
        match device {
            Device::Primary => (Some(&self.config.controls), self.pads.iter().collect()),
            Device::Bound => (Some(&self.config.controls), Vec::new()),
            Device::Keys(controls) => (Some(controls), Vec::new()),
            Device::Unclaimed => (None, Vec::new()),
            Device::Pad(wanted) => (
                None,
                (self.pads.entities())
                    .filter(|(entity, _)| entity == wanted)
                    .map(|(_, pad)| pad)
                    .collect(),
            ),
        }
    }

    /// What `device` is giving now.
    pub fn read(&self, device: &Device, previous_held: u32) -> Input {
        let (controls, pads) = self.sources(device);
        read_input(&self.keys, controls, &pads, previous_held)
    }

    /// Whether `device` tapped `control` this frame, by its keys or a pad's `button`
    /// ([`Consume::tap`] takes the same tap).
    pub fn tapped(&self, device: &Device, control: Control, button: GamepadButton) -> bool {
        let (controls, pads) = self.sources(device);
        controls.is_some_and(|c| c.just_pressed(control, &self.keys))
            || pads.iter().any(|p| p.just_pressed(button))
    }

    /// The camera's buttons `device` holds now. They are not in the pad: the camera is the
    /// player's own, never the sim's nor the others'.
    pub(super) fn camera(&self, device: &Device) -> CameraButtons {
        let (controls, pads) = self.sources(device);
        let key = |control| controls.is_some_and(|c| c.held(control, &self.keys));
        let pad = |button| pads.iter().any(|p| p.pressed(button));
        CameraButtons {
            look_back: key(Control::LookBack) || pad(GamepadButton::RightTrigger2),
            distance: key(Control::CameraDistance) || pad(GamepadButton::LeftTrigger2),
        }
    }

    /// What `device` tapped this frame, to work a menu with: the driving keys and buttons, as
    /// the pause menu's are not for one player. `stick` is which way the left stick was
    /// pushed last frame (-1, 0 or 1 up), which the caller keeps to tap with it.
    pub fn menu(&self, device: &Device, stick: &mut IVec2) -> MenuTaps {
        let (controls, pads) = self.sources(device);
        let key = |control| controls.is_some_and(|c| c.just_pressed(control, &self.keys));
        let pad = |button| pads.iter().any(|p| p.just_pressed(button));
        let at = pads
            .iter()
            .map(|p| p.left_stick())
            .find(|s| *s != Vec2::ZERO)
            .unwrap_or(Vec2::ZERO);
        let axis = |v: f32| (v > MENU_STICK) as i32 - (v < -MENU_STICK) as i32;
        let pushed = IVec2::new(axis(at.x), axis(at.y));
        let was = *stick;
        *stick = pushed;
        let tapped_x = |way: i32| pushed.x == way && was.x != way;
        let tapped_y = |way: i32| pushed.y == way && was.y != way;
        MenuTaps {
            up: key(Control::Gas) || pad(GamepadButton::DPadUp) || tapped_y(1),
            down: key(Control::Brake) || pad(GamepadButton::DPadDown) || tapped_y(-1),
            left: key(Control::Left) || pad(GamepadButton::DPadLeft) || tapped_x(-1),
            right: key(Control::Right) || pad(GamepadButton::DPadRight) || tapped_x(1),
            take: if device.bound_keys() {
                (self.keys).any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter])
            } else {
                key(Control::Hop)
            } || pad(GamepadButton::South),
            back: key(Control::Item) || pad(GamepadButton::East),
            toggle: key(Control::RacerMenu) || pad(GamepadButton::Select),
            triangle: key(Control::Speedometer) || pad(GamepadButton::North),
        }
    }
}

/// R2 and L2 (`CAM_FollowDriver_Normal`, `CAM_ThTick`), held.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct CameraButtons {
    /// R2: looks backwards while held.
    pub look_back: bool,
    /// L2: a tap swaps the near and the far camera.
    pub distance: bool,
}

/// How far the left stick is pushed to tap a menu: as in the pause menu.
pub(crate) const MENU_STICK: f32 = 0x60 as f32 / 127.0;

/// The taps of a device in a menu of its player's own.
#[derive(Clone, Copy, Default)]
pub(crate) struct MenuTaps {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    /// Enter (the command line's key: the taker clears it), a second keyboard's hop, or Cross.
    pub take: bool,
    /// Item, or Circle.
    pub back: bool,
    /// The racer menu's key, or Select: opens it and closes it.
    pub toggle: bool,
    /// The speedometer's key, or Triangle: quick play's ready (`quick_ready.rs`), the racer
    /// menu's back. Whoever takes it [`Consume`]s it, or the speedometer swaps too.
    pub triangle: bool,
}

fn read_input(
    keys: &ButtonInput<KeyCode>,
    controls: Option<&Controls>,
    pads: &[&Gamepad],
    previous_held: u32,
) -> Input {
    let down = |control: Control| controls.is_some_and(|c| c.held(control, keys));
    let pad_down =
        |codes: &[GamepadButton]| pads.iter().any(|p| p.any_pressed(codes.iter().copied()));
    // Analog left stick of the first pad that has it pushed, deadzone already applied.
    let stick = pads
        .iter()
        .map(|p| p.left_stick())
        .find(|s| *s != Vec2::ZERO)
        .unwrap_or(Vec2::ZERO);

    let mut held = 0;
    if down(Control::Gas) || pad_down(&[GamepadButton::South]) {
        held |= buttons::CROSS;
    }
    // Square brakes. Reversing is the stick (or D-pad) pulled down (`stickLY`, see
    // `gas_and_brake`): alone, it reverses when the gas is not held, and with Square it
    // brakes into reverse. On the D-pad it leaves Square alone, so it does not end a
    // powerslide. The keyboard's brake is both, like Square plus Down on a pad.
    let key_reverse = down(Control::Brake);
    if key_reverse || pad_down(&[GamepadButton::West]) {
        held |= buttons::SQUARE;
    }
    // Up and Down aim a thrown weapon: a bomb or a potion goes backward with Down, a potion
    // forward with Up, and a potion is dropped with neither. The keyboard's Down is the brake,
    // and its Up a key of its own, as the gas is Up already.
    if down(Control::AimUp) || pad_down(&[GamepadButton::DPadUp]) {
        held |= buttons::UP;
    }
    if key_reverse || pad_down(&[GamepadButton::DPadDown]) {
        held |= buttons::DOWN;
    }
    // (Not R2 and L2: they are the camera's, see `Controller::camera`.)
    if down(Control::Hop) || pad_down(&[GamepadButton::RightTrigger]) {
        held |= buttons::R1;
    }
    if down(Control::Hop2) || pad_down(&[GamepadButton::LeftTrigger]) {
        held |= buttons::L1;
    }
    // Circle fires the item.
    if down(Control::Item) || pad_down(&[GamepadButton::East]) {
        held |= buttons::CIRCLE;
    }
    let left = down(Control::Left) || pad_down(&[GamepadButton::DPadLeft]);
    let right = down(Control::Right) || pad_down(&[GamepadButton::DPadRight]);
    // Sticks: 0 is left, 0x80 the middle, 0xff right (and back for LY).
    let axis = |v: f32| (0x80 as f32 + v * 127.0).round().clamp(0.0, 255.0) as u8;
    let stick_lx = match (left, right) {
        (true, false) => 0,
        (false, true) => 0xff,
        _ => axis(stick.x),
    };
    // 0 is up and 0xff down. The D-pad pushes the stick all the way (retail steps it there).
    let stick_ly = if key_reverse || pad_down(&[GamepadButton::DPadDown]) {
        0xff
    } else {
        axis(-stick.y)
    };
    Input {
        buttons_held: held,
        buttons_tapped: held & !previous_held,
        stick_lx,
        stick_ly,
        stick_ry: 0x80,
    }
}

/// The pad of the race for a pad of the network.
pub(crate) fn pad_of(pad: &net::Pad) -> Pad {
    Pad {
        held: pad.held,
        lx: pad.lx,
        ly: pad.ly,
        ry: pad.ry,
    }
}
