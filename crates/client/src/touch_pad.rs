//! On-screen pad buttons on Android, drawn with the button glyphs (`pad_glyph.rs`). They are a pad
//! of their own (Bevy's `Gamepad`), so the kart and the menus read them as any other pad, and hide
//! while a real pad is connected. The chat button stays, moved to the top-right corner: a pad has
//! no Return to open the line.
//! Tapping the console does nothing, unlike in a browser (`web/play.html`): with the buttons over
//! it, every steer would bring up the keyboard. While the line is open the buttons hide, and a
//! drag on the console scrolls it (`console::scroll`).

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
use crate::scene::OutlivesScene;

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
    /// The hit circle's radius, in the drawn one's.
    reach: f32,
}

/// Sizes in `vh`, so that a landscape phone of any size has room: the top row and the shoulders
/// clear the clusters.
const SMALL: f32 = 18.0;
const CHAT: f32 = 13.0;
/// The glyph's share of a button's diameter.
const GLYPH: f32 = 0.5;
const MARGIN: f32 = 4.0;
const GAP: f32 = 3.0;
/// The d-pad's buttons overlap, so that a thumb between two holds the diagonal.
const DPAD: Diamond = Diamond {
    size: 26.0,
    spread: 0.5,
};
/// The face buttons' just don't touch: one press is one button.
const FACE: Diamond = Diamond {
    size: 22.0,
    spread: 0.72,
};
/// The shoulders' hit circles past their drawn ones: they are pressed blind, mid-steer. Still
/// clear of the d-pad and the face buttons.
const SHOULDER_REACH: f32 = 1.6;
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
    // Spawned once, so every node of it outlives a level change (`scene::world_scene`).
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
            OutlivesScene,
        ))
        .id();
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

    let dpad = corner(true, false, DPAD.side());
    let dpad = commands.spawn((dpad, Pickable::IGNORE, OutlivesScene, ChildOf(overlay))).id();
    DPAD.spawn(
        &mut commands,
        dpad,
        [
            (PadGlyph::DpadUp, GamepadButton::DPadUp),
            (PadGlyph::DpadLeft, GamepadButton::DPadLeft),
            (PadGlyph::DpadRight, GamepadButton::DPadRight),
            (PadGlyph::DpadDown, GamepadButton::DPadDown),
        ],
    );
    let face = corner(false, false, FACE.side());
    let face = commands.spawn((face, Pickable::IGNORE, OutlivesScene, ChildOf(overlay))).id();
    FACE.spawn(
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
        let shoulder = touch_button(glyph, button, SMALL, SHOULDER_REACH, at);
        commands.spawn((shoulder, ChildOf(overlay)));
    }
    let top = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                top: Val::Vh(MARGIN),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                column_gap: Val::Vh(GAP),
                ..default()
            },
            Pickable::IGNORE,
            OutlivesScene,
            ChildOf(overlay),
        ))
        .id();
    commands.spawn((
        touch_button(PadGlyph::Select, GamepadButton::Select, SMALL, 1.0, Node::default()),
        ChildOf(top),
    ));
    commands.spawn((
        ChatButton { held: false },
        chat_node(false),
        BackgroundColor(IDLE),
        BorderColor::all(RING),
        Pickable::IGNORE,
        OutlivesScene,
        ChildOf(top),
        children![(
            Text::new(crate::icons::TERMINAL),
            TextFont {
                font: crate::icons::Weight::Fill.font().into(),
                font_size: bevy::text::FontSize::Vh(CHAT * GLYPH),
                ..default()
            },
            TextColor(GLYPH_IDLE),
            Pickable::IGNORE,
            OutlivesScene,
        )],
    ));
    commands.spawn((
        touch_button(PadGlyph::Start, GamepadButton::Start, SMALL, 1.0, Node::default()),
        ChildOf(top),
    ));
}

/// Between Select and Start, or `docked` in R1's corner while those three are hidden. Hidden
/// buttons still take their room in the row, so docking doesn't move the others.
fn chat_node(docked: bool) -> Node {
    let at = if docked {
        Node {
            position_type: PositionType::Absolute,
            top: Val::ZERO,
            right: Val::Vh(MARGIN),
            ..default()
        }
    } else {
        Node::default()
    };
    round(CHAT, at)
}

/// Four buttons around a middle.
struct Diamond {
    /// A button's diameter.
    size: f32,
    /// From the middle to a button's, in diameters: neighbours are `spread * √2` apart.
    spread: f32,
}

impl Diamond {
    fn side(&self) -> f32 {
        (2.0 * self.spread + 1.0) * self.size
    }

    /// Up, left, right, down, around the middle of `cluster`.
    fn spawn(
        &self,
        commands: &mut Commands,
        cluster: Entity,
        buttons: [(PadGlyph, GamepadButton); 4],
    ) {
        let cells = [(1.0, 0.0), (0.0, 1.0), (2.0, 1.0), (1.0, 2.0)];
        for ((glyph, button), (x, y)) in buttons.into_iter().zip(cells) {
            let at = Node {
                position_type: PositionType::Absolute,
                left: Val::Vh(x * self.spread * self.size),
                top: Val::Vh(y * self.spread * self.size),
                ..default()
            };
            let touch = touch_button(glyph, button, self.size, 1.0, at);
            commands.spawn((touch, ChildOf(cluster)));
        }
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
fn touch_button(
    glyph: PadGlyph,
    button: GamepadButton,
    size: f32,
    reach: f32,
    at: Node,
) -> impl Bundle {
    (
        TouchButton {
            button,
            held: false,
            reach,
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
        OutlivesScene,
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
        let radius = button.reach * node.size().x / 2.0;
        let inside = |touch: Vec2| {
            (transform.try_inverse()).is_some_and(|t| t.transform_point2(touch).length() < radius)
        };
        let held = visible.get() && (touches.iter()).any(|t| inside(t.position() * scale));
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

/// Also hidden while the command line is open: the keyboard is up, and a drag on the console
/// (which is over the d-pad) scrolls it rather than steers.
fn hide_for_pads(
    touch: Res<TouchPad>,
    pads: Query<Entity, With<Gamepad>>,
    line: Res<CommandLine>,
    mut buttons: Query<&mut Visibility, With<TouchButton>>,
    mut chat: Query<&mut Node, With<ChatButton>>,
) {
    let real = pads.iter().any(|pad| pad != touch.0);
    let shown = if real || line.is_open() {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    for mut visibility in &mut buttons {
        visibility.set_if_neq(shown);
    }
    for mut node in &mut chat {
        node.set_if_neq(chat_node(real));
    }
}
