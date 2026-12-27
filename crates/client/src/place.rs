//! Our place in an online race, at the bottom left: its big digits (`render::place`) and its
//! suffix ("ST", "ND" ...) in the large font after its top. The sizes and places are measured
//! from retail screenshots.

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use render::font::{Font, Gradient};
use render::place::{Digit, suffix};

use crate::font::CtrText;
use crate::hud;
use crate::hud_view::{HudView, HudViews, Top};

/// How big a unit of the digits' models is drawn, in pixels of retail's screen across and lines
/// down: in a retail screenshot the "1", 42 units wide and 55 tall, is about 52 pixels wide and
/// 54 lines tall.
const UNIT: Vec2 = Vec2::new(1.25, 1.0);

/// Where the digit is, from the left of the screen and from its bottom, in pixels of retail's
/// screen.
const LEFT: f32 = 8.0;
const BOTTOM: f32 = 4.0;

/// Where the suffix is: how far right of the digit, and how far down from its top.
const SUFFIX_GAP: f32 = 2.0;
const SUFFIX_DOWN: f32 = 9.0;

/// The most digits a place is shown with.
const DIGITS: usize = 3;

/// The digits 0 to 9 as images, with their sizes on screen in logical pixels.
#[derive(Resource)]
pub struct BigDigits([(Handle<Image>, Vec2); 10]);

impl BigDigits {
    pub fn new(digits: [Digit; 10], images: &mut Assets<Image>) -> BigDigits {
        BigDigits(digits.map(|digit| {
            let size = Vec2::from(digit.size()) * UNIT * hud::PIXEL;
            (smooth_image(digit, images), size)
        }))
    }
}

/// A digit's picture, filtered: it is drawn smaller than it is, and its edges are not pixels.
fn smooth_image(digit: Digit, images: &mut Assets<Image>) -> Handle<Image> {
    let atlas = digit.atlas;
    let mut image = Image::new(
        Extent3d {
            width: atlas.width as u32,
            height: atlas.height as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        atlas.rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::linear();
    images.add(image)
}

/// The digits of `place` from the left, None past its last. None if it has more than [`DIGITS`].
fn split(place: usize) -> Option<[Option<usize>; DIGITS]> {
    let len = place.checked_ilog10().map_or(1, |n| n as usize + 1);
    (len <= DIGITS).then(|| {
        std::array::from_fn(|i| (i < len).then(|| place / 10usize.pow((len - 1 - i) as u32) % 10))
    })
}

/// The digits and the suffix.
#[derive(Component)]
struct PlaceHud;

/// A digit of the place, by where it is from the left.
#[derive(Component)]
struct BigDigit(usize);

#[derive(Component)]
struct Suffix;

pub struct PlacePlugin;

impl Plugin for PlacePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, show.run_if(crate::drive::driving));
    }
}

fn show(
    mut commands: Commands,
    hud: HudViews,
    race_on: Res<crate::race_on::RaceOn>,
    digits: Res<BigDigits>,
    mut huds: Query<(&HudView, &mut Visibility, &Children), With<PlaceHud>>,
    mut digit: Query<(&BigDigit, &mut ImageNode, &mut Node)>,
    mut suffixes: Query<&mut CtrText, With<Suffix>>,
) {
    for top in hud.missing(huds.iter().map(|(v, ..)| *v)) {
        // The first frame, or of a new level (which took the nodes away).
        spawn(&mut commands, top);
    }
    for (&HudView(view), mut visibility, children) in &mut huds {
        let Some(kart) = hud.get(view) else {
            continue;
        };
        // After our finish R1/L1 move the camera (`race.watching`) but not `sim.own`, which a
        // spectator's already follows; only view 0 can watch.
        let watched = race_on
            .get()
            .filter(|_| view == 0)
            .and_then(|race| hud.driver(race.watching))
            .unwrap_or(kart.driver);
        // `driverRank` is -1 until the kart has a place.
        let rank = watched.driver_rank;
        let place = usize::try_from(rank).ok().map(|rank| rank + 1);
        // A solo run has no place (`UI_INSTANCE_InitAll` makes no `big1` for it). Before
        // `OnGrid` the karts' ranks are the last race's, on the scene the cup flag is still
        // coming in over.
        let on_grid = race_on
            .get()
            .is_some_and(|race| race.phase >= crate::race_on::Phase::OnGrid && race.solo.is_none());
        let shown = place.filter(|_| on_grid).and_then(|p| Some((p, split(p)?)));
        visibility.set_if_neq(if shown.is_some() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        let Some((place, values)) = shown else {
            continue;
        };
        for &child in children {
            if let Ok((&BigDigit(at), mut digit, mut node)) = digit.get_mut(child) {
                match values[at].map(|value| &digits.0[value]) {
                    Some((image, size)) if digit.image != *image || node.display == Display::None => {
                        digit.image = image.clone();
                        node.display = Display::Flex;
                        node.width = Val::Px(size.x);
                        node.height = Val::Px(size.y);
                    }
                    None if node.display != Display::None => node.display = Display::None,
                    _ => {}
                }
            }
            if let Ok(mut text) = suffixes.get_mut(child)
                && text.text != suffix(place)
            {
                text.text = suffix(place).to_string();
            }
        }
    }
}

fn spawn(commands: &mut Commands, top: Top) {
    let digit = |at| {
        (
            BigDigit(at),
            ImageNode::default().with_mode(NodeImageMode::Stretch),
            Node {
                display: Display::None,
                ..default()
            },
            Pickable::IGNORE,
        )
    };
    commands.spawn((
        PlaceHud,
        top.node(),
        Node {
            position_type: PositionType::Absolute,
            left: hud::x(LEFT),
            bottom: hud::y(BOTTOM),
            align_items: AlignItems::FlexStart,
            column_gap: hud::x(SUFFIX_GAP),
            ..default()
        },
        Visibility::Hidden,
        Pickable::IGNORE,
        children![
            digit(0),
            digit(1),
            digit(2),
            (
                Suffix,
                CtrText::new("", Font::Large, Gradient::RED).fixed(hud::PIXEL),
                Node {
                    margin: UiRect::top(hud::y(SUFFIX_DOWN)),
                    ..default()
                },
                Pickable::IGNORE,
            ),
        ],
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_splits_into_its_digits() {
        assert_eq!(split(8), Some([Some(8), None, None]));
        assert_eq!(split(10), Some([Some(1), Some(0), None]));
        assert_eq!(split(128), Some([Some(1), Some(2), Some(8)]));
        assert_eq!(split(1000), None);
    }
}
