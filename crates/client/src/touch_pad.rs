//! On-screen pad buttons on Android, drawn with the button glyphs (`pad_glyph.rs`). They are a pad
//! of their own (Bevy's `Gamepad`), so the kart and the menus read them as any other pad, and hide
//! while a real pad is connected, one by one so that the chat button keeps its place between
//! Select and Start. It stays: a pad has no Return to open the line.
//! Tapping the console does nothing, unlike in a browser (`web/play.html`): with the buttons over
//! it, every steer would bring up the keyboard.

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
use crate::pad_glyph::{self, PadGlyph};

pub struct TouchPadPlugin;

impl Plugin for TouchPadPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn)
            .add_systems(PreUpdate, (press, chat).before(InputSystems))
            .add_systems(Update, hide_for_pads);
    }
}

#[derive(Resource)]
struct TouchPad(Entity);

#[derive(Component)]
struct ChatButton {
    held: bool,
}

#[derive(Component)]
struct TouchButton {
    button: GamepadButton,
    held: bool,
}

/// Sizes in `vh`, so that a landscape phone of any size has room: a cluster is
/// `(2 * SPREAD + 1) * SIZE` square, and the top row and the shoulders clear it.
const SIZE: f32 = 26.0;
const SMALL: f32 = 18.0;
/// The glyph's share of a button's diameter.
const GLYPH: f32 = 0.5;
const MARGIN: f32 = 4.0;
const GAP: f32 = 3.0;
/// From a cluster's middle to a button's, in diameters: at 0.75 neighbours are 1.06 apart,
/// just not touching.
const SPREAD: f32 = 0.75;
const IDLE: Color = Color::srgba(1.0, 1.0, 1.0, 0.10);
const HELD: Color = Color::srgba(1.0, 1.0, 1.0, 0.35);
const GLYPH_IDLE: Color = Color::srgba(1.0, 1.0, 1.0, 0.55);
const GLYPH_HELD: Color = Color::srgba(1.0, 1.0, 1.0, 0.95);
const RING: Color = Color::srgba(1.0, 1.0, 1.0, 0.3);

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

    // Under the menus and the console (`GlobalZIndex(i32::MAX - 4)` and up), over the HUD. Not
    // pickable: the touches are hit-tested in `press`, and the menus' own must reach them.
    let overlay = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            GlobalZIndex(i32::MAX - 5),
            Pickable::IGNORE,
        ))
        .id();
    let cluster = (2.0 * SPREAD + 1.0) * SIZE;
    let corner = |left: bool, top: bool, side: f32| Node {
        position_type: PositionType::Absolute,
        left: if left { Val::Vh(MARGIN) } else { Val::Auto },
        right: if left { Val::Auto } else { Val::Vh(MARGIN) },
        top: if top { Val::Vh(MARGIN) } else { Val::Auto },
        bottom: if top { Val::Auto } else { Val::Vh(MARGIN) },
        width: Val::Vh(side),
        height: Val::Vh(side),
        ..default()
    };

    let dpad = commands.spawn((corner(true, false, cluster), Pickable::IGNORE, ChildOf(overlay)));
    let dpad = dpad.id();
    diamond(
        &mut commands,
        dpad,
        [
            (PadGlyph::DpadUp, GamepadButton::DPadUp),
            (PadGlyph::DpadLeft, GamepadButton::DPadLeft),
            (PadGlyph::DpadRight, GamepadButton::DPadRight),
            (PadGlyph::DpadDown, GamepadButton::DPadDown),
        ],
    );
    let face = commands.spawn((corner(false, false, cluster), Pickable::IGNORE, ChildOf(overlay)));
    let face = face.id();
    diamond(
        &mut commands,
        face,
        [
            (PadGlyph::Triangle, GamepadButton::North),
            (PadGlyph::Square, GamepadButton::West),
            (PadGlyph::Circle, GamepadButton::East),
            (PadGlyph::Cross, GamepadButton::South),
        ],
    );
    for (left, glyph, button) in [
        (true, PadGlyph::L1, GamepadButton::LeftTrigger),
        (false, PadGlyph::R1, GamepadButton::RightTrigger),
    ] {
        let at = corner(left, true, SMALL);
        commands.spawn((touch_button(glyph, button, SMALL, at), ChildOf(overlay)));
    }
    let top = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                top: Val::Vh(MARGIN),
                justify_content: JustifyContent::Center,
                column_gap: Val::Vh(GAP),
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(overlay),
        ))
        .id();
    commands.spawn((
        touch_button(PadGlyph::Select, GamepadButton::Select, SMALL, Node::default()),
        ChildOf(top),
    ));
    commands.spawn((
        ChatButton { held: false },
        round(SMALL, Node::default()),
        BackgroundColor(IDLE),
        BorderColor::all(RING),
        Pickable::IGNORE,
        ChildOf(top),
        children![(
            Text::new(crate::icons::CHAT),
            TextFont {
                font: crate::icons::Weight::Fill.font().into(),
                font_size: bevy::text::FontSize::Vh(SMALL * GLYPH * 0.8),
                ..default()
            },
            TextColor(GLYPH_IDLE),
            Pickable::IGNORE,
        )],
    ));
    commands.spawn((
        touch_button(PadGlyph::Start, GamepadButton::Start, SMALL, Node::default()),
        ChildOf(top),
    ));
}

/// Up, left, right, down, around the middle of `cluster`.
fn diamond(commands: &mut Commands, cluster: Entity, buttons: [(PadGlyph, GamepadButton); 4]) {
    let cells = [(1.0, 0.0), (0.0, 1.0), (2.0, 1.0), (1.0, 2.0)];
    for ((glyph, button), (x, y)) in buttons.into_iter().zip(cells) {
        let at = Node {
            position_type: PositionType::Absolute,
            left: Val::Vh(x * SPREAD * SIZE),
            top: Val::Vh(y * SPREAD * SIZE),
            ..default()
        };
        commands.spawn((touch_button(glyph, button, SIZE, at), ChildOf(cluster)));
    }
}

fn round(size: f32, at: Node) -> Node {
    Node {
        width: Val::Vh(size),
        height: Val::Vh(size),
        padding: UiRect::all(Val::Vh(size * (1.0 - GLYPH) / 2.0)),
        border: UiRect::all(Val::Px(2.0)),
        border_radius: BorderRadius::MAX,
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..at
    }
}

/// The glyph is the button's own image, drawn inside its padding, so `press` tints one entity.
fn touch_button(glyph: PadGlyph, button: GamepadButton, size: f32, at: Node) -> impl Bundle {
    (
        TouchButton {
            button,
            held: false,
        },
        round(size, at),
        BackgroundColor(IDLE),
        BorderColor::all(RING),
        ImageNode {
            rect: Some(glyph.rect()),
            color: GLYPH_IDLE,
            ..ImageNode::new(pad_glyph::ATLAS)
        },
        Pickable::IGNORE,
    )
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
        &mut ImageNode,
    )>,
    mut raw: MessageWriter<RawGamepadEvent>,
) {
    // Touches are in logical pixels, the layout in physical ones.
    let scale = windows.single().map_or(1.0, |w| w.scale_factor());
    for (mut button, node, transform, visible, mut background, mut image) in &mut buttons {
        // (A hidden one is let go of: hidden under a finger, or as it was pressed.)
        let held = visible.get()
            && (touches.iter()).any(|t| node.contains_point(*transform, t.position() * scale));
        if held == button.held {
            continue;
        }
        button.held = held;
        background.0 = if held { HELD } else { IDLE };
        image.color = if held { GLYPH_HELD } else { GLYPH_IDLE };
        let value = if held { 1.0 } else { 0.0 };
        raw.write(RawGamepadButtonChangedEvent::new(pad.0, button.button, value).into());
    }
}

/// Return opens the line and Escape closes it, as the keys do; `command::tell_page` shows and
/// hides the keyboard with it.
fn chat(
    touches: Res<Touches>,
    windows: Query<(Entity, &Window), With<PrimaryWindow>>,
    mut buttons: Query<(
        &mut ChatButton,
        &ComputedNode,
        &UiGlobalTransform,
        &mut BackgroundColor,
    )>,
    line: Res<CommandLine>,
    menu: Res<crate::pause::PauseMenu>,
    mut keys: MessageWriter<KeyboardInput>,
) {
    let Ok((window, primary)) = windows.single() else { return };
    let scale = primary.scale_factor();
    let Ok((mut button, node, transform, mut background)) = buttons.single_mut() else {
        return;
    };
    let on = |at: Vec2| node.contains_point(*transform, at * scale);
    let held = touches.iter().any(|t| on(t.position()));
    let pressed = touches.iter_just_pressed().any(|t| on(t.position()));
    if held != button.held {
        button.held = held;
        background.0 = if held { HELD } else { IDLE };
    }
    if !pressed || menu.open {
        return;
    }
    let (key_code, logical_key) = if line.is_open() {
        (KeyCode::Escape, Key::Escape)
    } else {
        (KeyCode::Enter, Key::Enter)
    };
    for state in [ButtonState::Pressed, ButtonState::Released] {
        keys.write(KeyboardInput {
            key_code,
            logical_key: logical_key.clone(),
            state,
            text: None,
            repeat: false,
            window,
        });
    }
}

fn hide_for_pads(
    touch: Res<TouchPad>,
    pads: Query<Entity, With<Gamepad>>,
    mut buttons: Query<&mut Visibility, With<TouchButton>>,
) {
    let shown = if pads.iter().any(|pad| pad != touch.0) {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    for mut visibility in &mut buttons {
        visibility.set_if_neq(shown);
    }
}
