//! Phosphor's icons (MIT): an icon is a `Text` of its code point in one of its weights'
//! fonts ([`Weight`]). The code points are Phosphor's own, in its private use area, and the same
//! icon has the same one in every weight.

use bevy::prelude::*;

/// A Phosphor weight, cut down to the icons drawn in it (`just icons`, which a new one has to be
/// added to), which [`register`] puts in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    Fill,
    Regular,
    Bold,
}

impl Weight {
    pub fn font(self) -> Handle<Font> {
        match self {
            Weight::Fill => bevy::asset::uuid_handle!("1aaf8033-bdaa-4c68-8850-e66a1ba7af3f"),
            Weight::Regular => bevy::asset::uuid_handle!("5f0c2c6e-3a8b-4d61-9b7e-2e4f7a1c9d30"),
            Weight::Bold => bevy::asset::uuid_handle!("b3d9e1a4-6c2f-4e8a-a5d7-8f1b0c3e6a92"),
        }
    }
}

/// What of its em an icon leaves around it, every side: Phosphor draws in the middle 640 of
/// 1024 units, and its ascent and descent are the em (960 and 64).
pub const PADDING: f32 = 192.0 / 1024.0;

// Fill.
pub const VIDEO_CAMERA: char = '\u{E4DA}';
pub const CROWN_SIMPLE: char = '\u{E616}';
#[expect(dead_code)]
pub const CHECK_CIRCLE: char = '\u{E184}';
pub const CHECK_FAT: char = '\u{EBA6}';
#[expect(dead_code)]
pub const CHECK: char = '\u{E182}';
#[expect(dead_code)]
pub const CHECK_SQUARE: char = '\u{E186}';
pub const ARROW_FAT_LEFT: char = '\u{E51A}';
pub const ARROW_FAT_RIGHT: char = '\u{E52C}';
#[cfg_attr(not(target_os = "android"), expect(dead_code))]
pub const CHAT: char = '\u{E168}';
pub const X: char = '\u{E4F6}';

/// Puts the weights' fonts in the font assets.
pub fn register(fonts: &mut Assets<Font>) {
    let weights: [(Weight, &[u8]); 3] = [
        (Weight::Fill, include_bytes!("../fonts/Phosphor-Fill-subset.ttf")),
        (Weight::Regular, include_bytes!("../fonts/Phosphor-Regular-subset.ttf")),
        (Weight::Bold, include_bytes!("../fonts/Phosphor-Bold-subset.ttf")),
    ];
    for (weight, bytes) in weights {
        fonts
            .insert(weight.font().id(), Font::from_bytes(bytes.to_vec()))
            .expect("the icon fonts' handles are free");
    }
}

/// An [`outlined`] icon's outline, in pixels: thicker than the nameplates' (`names.rs`), which
/// is thin on an icon's solid shape.
const OUTLINE_WIDTH: f32 = 3.0;

/// The icon of an [`outlined`] one, over its outline.
#[derive(Component)]
pub struct Face;

/// `icon` in `color` with the nameplates' outline (`names.rs`), only thicker: copies of it in the outline's
/// colour under it, each moved the outline's width one way. Only the node itself is picked, not
/// the copies, so that the pointer goes over and out of it once; [`Face`] is the icon to recolour.
/// `node` is the outlined icon's own (its margins, say). It must have no padding: the copies are
/// placed from the padding's outer edge, the icon inside it.
pub fn outlined(icon: char, size: f32, color: Color, node: Node) -> impl Bundle {
    use crate::names::{OUTLINE_COLOR, OUTLINE_DIRECTIONS};
    let outline = OUTLINE_DIRECTIONS.map(move |direction| {
        (
            self::icon(Weight::Fill, icon, size, OUTLINE_COLOR),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(direction.x * OUTLINE_WIDTH),
                top: Val::Px(direction.y * OUTLINE_WIDTH),
                ..default()
            },
            Pickable::IGNORE,
        )
    });
    (
        node,
        Children::spawn((
            SpawnIter(outline.into_iter()),
            Spawn((Face, self::icon(Weight::Fill, icon, size, color), Pickable::IGNORE)),
        )),
    )
}

/// An [`outlined`] icon that is a button: [`BUTTON_COLOR`], and [`BUTTON_HOVER`] under the
/// pointer ([`hover`], [`unhover`]).
#[derive(Component)]
pub struct Hover;

pub const BUTTON_COLOR: Color = Color::srgb_u8(0xff, 0xb0, 0x48);
pub const BUTTON_HOVER: Color = Color::srgb_u8(0xff, 0xec, 0x90);

type Faces<'w, 's> = Query<'w, 's, &'static mut TextColor, With<Face>>;

pub fn hover(over: On<bevy::picking::events::PointerOver>, buttons: Query<&Children, With<Hover>>, faces: Faces) {
    recolor(over.event_target(), BUTTON_HOVER, buttons, faces);
}

pub fn unhover(out: On<bevy::picking::events::PointerOut>, buttons: Query<&Children, With<Hover>>, faces: Faces) {
    recolor(out.event_target(), BUTTON_COLOR, buttons, faces);
}

fn recolor(button: Entity, color: Color, buttons: Query<&Children, With<Hover>>, mut faces: Faces) {
    let Ok(children) = buttons.get(button) else {
        return;
    };
    for &child in children {
        if let Ok(mut face) = faces.get_mut(child) {
            face.0 = color;
        }
    }
}

/// `icon` in `weight`, `size` pixels tall, in `color`.
pub fn icon(weight: Weight, icon: char, size: f32, color: Color) -> (Text, TextFont, TextColor) {
    (
        Text::new(icon),
        TextFont {
            font: weight.font().into(),
            ..TextFont::from_font_size(size)
        },
        TextColor(color),
    )
}
