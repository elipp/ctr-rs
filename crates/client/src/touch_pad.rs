//! Debug touch controls on Android: steer left and right on the left, gas on the right. They are a
//! pad of their own (Bevy's `Gamepad`), so the kart and the menus read them as any other pad. Two
//! more at the top right scroll the console, for reading the log on the phone. A tap on the console
//! opens the command line, as in a browser (`web/play.html`). The steering and the gas hide while a
//! real pad is connected.

use bevy::input::ButtonState;
use bevy::input::InputSystems;
use bevy::input::gamepad::{
    GamepadButton, GamepadConnection, GamepadConnectionEvent, RawGamepadButtonChangedEvent,
    RawGamepadEvent,
};
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::touch::Touches;
use bevy::prelude::*;
use bevy::ui::UiGlobalTransform;
use bevy::window::PrimaryWindow;

use crate::command::CommandLine;
use crate::console::{Console, ConsoleWindow, PAGE};

pub struct TouchPadPlugin;

impl Plugin for TouchPadPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn)
            .add_systems(PreUpdate, (press, tap_console).before(InputSystems))
            .add_systems(Update, hide_for_pads);
    }
}

#[derive(Resource)]
struct TouchPad(Entity);

/// The steering and the gas, which a real pad makes no use of.
#[derive(Component)]
struct DriveButtons;

#[derive(Component)]
struct TouchButton {
    does: Does,
    held: bool,
}

#[derive(Clone, Copy)]
enum Does {
    Pad(GamepadButton),
    /// Scrolls the console by this many lines (positive is older) on each press.
    Scroll(i32),
}

const SIZE: f32 = 110.0;
const SCROLL_SIZE: f32 = 80.0;
const IDLE: Color = Color::srgba(1.0, 1.0, 1.0, 0.12);
const HELD: Color = Color::srgba(1.0, 1.0, 1.0, 0.35);

fn spawn(
    mut commands: Commands,
    mut raw: MessageWriter<RawGamepadEvent>,
    mut connections: MessageWriter<GamepadConnectionEvent>,
) {
    let pad = commands.spawn_empty().id();
    let connected = GamepadConnection::Connected {
        name: "Touch".into(),
        vendor_id: None,
        product_id: None,
    };
    let event = GamepadConnectionEvent::new(pad, connected);
    raw.write(event.clone().into());
    connections.write(event);
    commands.insert_resource(TouchPad(pad));

    let button = |does, size: f32, label: &str| {
        (
            TouchButton { does, held: false },
            Node {
                width: Val::Px(size),
                height: Val::Px(size),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(2.0)),
                ..default()
            },
            BackgroundColor(IDLE),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.4)),
            Pickable::IGNORE,
            children![(Text::new(label), Pickable::IGNORE)],
        )
    };
    // Under the menus and the console (`GlobalZIndex(i32::MAX - 4)` and up), over the HUD. Not
    // pickable: the touches are hit-tested in `press`, and the menus' own must reach them.
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(Val::Px(24.0)),
            ..default()
        },
        DriveButtons,
        GlobalZIndex(i32::MAX - 5),
        Pickable::IGNORE,
        children![
            (
                Node {
                    column_gap: Val::Px(16.0),
                    ..default()
                },
                Pickable::IGNORE,
                children![
                    button(Does::Pad(GamepadButton::DPadLeft), SIZE, "<"),
                    button(Does::Pad(GamepadButton::DPadRight), SIZE, ">"),
                ],
            ),
            button(Does::Pad(GamepadButton::South), SIZE, "GAS"),
        ],
    ));
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            top: Val::Px(24.0),
            right: Val::Px(24.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(16.0),
            ..default()
        },
        GlobalZIndex(i32::MAX - 5),
        Pickable::IGNORE,
        children![
            button(Does::Scroll(PAGE), SCROLL_SIZE, "^"),
            button(Does::Scroll(-PAGE), SCROLL_SIZE, "v"),
        ],
    ));
}

/// Before Bevy's gamepad systems, so with the touches and the layout of the frame before.
fn press(
    pad: Res<TouchPad>,
    touches: Res<Touches>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut buttons: Query<(
        &mut TouchButton,
        &ComputedNode,
        &UiGlobalTransform,
        &InheritedVisibility,
        &mut BackgroundColor,
    )>,
    mut raw: MessageWriter<RawGamepadEvent>,
    mut console: ResMut<Console>,
    time: Res<Time<Real>>,
) {
    // Touches are in logical pixels, the layout in physical ones.
    let scale = windows.single().map_or(1.0, |w| w.scale_factor());
    for (mut button, node, transform, visible, mut background) in &mut buttons {
        // (A hidden one is let go of: hidden under a finger, or as it was pressed.)
        let held = visible.get()
            && (touches.iter()).any(|t| node.contains_point(*transform, t.position() * scale));
        if held == button.held {
            continue;
        }
        button.held = held;
        background.0 = if held { HELD } else { IDLE };
        match button.does {
            Does::Pad(pad_button) => {
                let value = if held { 1.0 } else { 0.0 };
                raw.write(RawGamepadButtonChangedEvent::new(pad.0, pad_button, value).into());
            }
            Does::Scroll(lines) if held => console.scroll_by(lines, time.elapsed_secs()),
            Does::Scroll(_) => {}
        }
    }
}

/// How far a tap can move, in logical pixels, and still be one.
const TAP_SLOP: f32 = 10.0;

/// A tap on the console presses Return, as the browser's page does, which opens the command line;
/// on the open one it brings back the keyboard, which Back hides. Not one that began on a button.
fn tap_console(
    touches: Res<Touches>,
    windows: Query<(Entity, &Window), With<PrimaryWindow>>,
    consoles: Query<(&ComputedNode, &UiGlobalTransform), With<ConsoleWindow>>,
    buttons: Query<(&ComputedNode, &UiGlobalTransform, &InheritedVisibility), With<TouchButton>>,
    line: Res<CommandLine>,
    menu: Res<crate::pause::PauseMenu>,
    mut keys: MessageWriter<KeyboardInput>,
) {
    let Ok((window, primary)) = windows.single() else { return };
    let scale = primary.scale_factor();
    let tapped = touches.iter_just_released().any(|t| {
        let at = t.start_position() * scale;
        let shown = buttons.iter().filter(|(.., visible)| visible.get());
        t.start_position().distance(t.position()) <= TAP_SLOP
            && inside(consoles.iter(), at)
            && !inside(shown.map(|(node, transform, _)| (node, transform)), at)
    });
    if !tapped || menu.open {
        return;
    }
    if line.is_open() {
        crate::android_keyboard::show(true);
        return;
    }
    for state in [ButtonState::Pressed, ButtonState::Released] {
        keys.write(KeyboardInput {
            key_code: KeyCode::Enter,
            logical_key: Key::Enter,
            state,
            text: None,
            repeat: false,
            window,
        });
    }
}

/// `at` in physical pixels.
fn inside<'a>(
    mut nodes: impl Iterator<Item = (&'a ComputedNode, &'a UiGlobalTransform)>,
    at: Vec2,
) -> bool {
    nodes.any(|(node, transform)| node.contains_point(*transform, at))
}

fn hide_for_pads(
    touch: Res<TouchPad>,
    pads: Query<Entity, With<Gamepad>>,
    mut drive_buttons: Query<&mut Visibility, With<DriveButtons>>,
) {
    let shown = if pads.iter().any(|pad| pad != touch.0) {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    for mut visibility in &mut drive_buttons {
        visibility.set_if_neq(shown);
    }
}
