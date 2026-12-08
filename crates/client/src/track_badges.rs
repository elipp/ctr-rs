//! What a track select row shows of our bests there: the relic our relic best earned, and a star
//! for each of retail's time-trial ghosts our time-trial best beats (`race::trial`).
//!
//! The relics are 3D models, drawn once into [`TrackBadges::relic_picture`] by a camera of their own and
//! shown as a picture: the menu rebuilds its rows on every change, and a picture needs nothing
//! kept in step with them.
//!
//! A badge not yet earned shows as an empty socket in its shape (`badge.wgsl`), where retail has
//! one to earn.

use bevy::camera::{RenderTarget, ScalingMode};
use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use bevy::asset::embedded_asset;
use bevy::render::render_resource::{AsBindGroup, ShaderType, TextureFormat};
use bevy::render::render_resource::PipelineCache;
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::shader::ShaderRef;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use race::relic::Tier;
use race::solo::Kind;
use race::trial::Ghost;

use crate::font::TexelSize;
use crate::subtract::SubtractMaterial;

/// Only the relics' camera draws it.
const LAYER: usize = 7;

/// Each relic's square in the picture, in pixels.
const RELIC_PIXELS: u32 = 64;

/// How tall a relic is in a row, and the stars' gap, in texels of the menu.
const RELIC_TEXELS: usize = 16;
const STAR_GAP: usize = 1;

/// Frames the relics' camera draws at least: their meshes and textures have to be up first, and
/// their pipelines queued.
const SETTLE_FRAMES: u32 = 4;

/// Set by the render world: no pipeline is compiling. Native compiles them in the background, and a
/// mesh without its pipeline is skipped, so the camera draws until then (a phone takes many
/// frames: the picture was the gem alone).
#[derive(Resource, Clone, Default)]
struct PipelinesReady(Arc<AtomicBool>);

fn note_pipelines(cache: Res<PipelineCache>, ready: Res<PipelinesReady>) {
    let none = cache.waiting_pipelines().next().is_none();
    ready.0.store(none, Ordering::Relaxed);
}

const TIERS: [Tier; 3] = [Tier::Sapphire, Tier::Gold, Tier::Platinum];

/// A colour at each corner of a badge, as retail's POLY_GT4 has: top left, top right, bottom
/// left, bottom right.
type Corners = [Color; 4];

const fn flat(c: Color) -> Corners {
    [c; 4]
}

/// Retail's star colours (`D230.timeTrialStarCol`): `PAPU_YELLOW` for N. Tropy, `SILVER` for
/// N. Oxide (`data.colors`), dark at two opposite corners and white at the others.
const N_TROPY_STAR: Corners = flat(Color::srgb_u8(0xE6, 0xD3, 0x00));
const N_OXIDE_STAR: Corners = {
    let dark = Color::srgb_u8(0x40, 0x40, 0x40);
    [dark, Color::WHITE, Color::WHITE, dark]
};

/// What `badge.wgsl`'s `Badge` is given.
#[derive(ShaderType, Debug, Clone)]
struct BadgeUniform {
    /// The badge in the picture: uv min, max.
    rect: Vec4,
    /// The socket's rim width in uv, and 1 for a socket.
    rim: Vec4,
    /// sRGB, by [`Corners`].
    corners: [Vec4; 4],
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
struct BadgeMaterial {
    #[uniform(0)]
    badge: BadgeUniform,
    #[texture(1)]
    #[sampler(2)]
    picture: Handle<Image>,
}

impl UiMaterial for BadgeMaterial {
    fn fragment_shader() -> ShaderRef {
        concat!("embedded://", env!("CARGO_PKG_NAME"), "/badge.wgsl").into()
    }
}

impl BadgeMaterial {
    /// `rect` of `picture`, in uv. Tinted by `earned`; a socket, its rim `rim` uv wide, if none.
    fn new(picture: &Handle<Image>, rect: Rect, rim: Vec2, earned: Option<Corners>) -> Self {
        let corners = earned
            .unwrap_or(flat(Color::WHITE))
            .map(|c| c.to_srgba().to_vec4());
        let socket = if earned.is_some() { 0.0 } else { 1.0 };
        Self {
            badge: BadgeUniform {
                rect: Vec4::new(rect.min.x, rect.min.y, rect.max.x, rect.max.y),
                rim: Vec4::new(rim.x, rim.y, socket, 0.0),
                corners,
            },
            picture: picture.clone(),
        }
    }
}

#[derive(Resource)]
pub(crate) struct TrackBadges {
    star_size: UVec2,
    /// Each ghost's star, by [`Ghost`].
    stars: [Handle<BadgeMaterial>; 2],
    star_socket: Handle<BadgeMaterial>,
    /// The relics side by side, in [`TIERS`]' order, [`RELIC_PIXELS`] square each.
    relic_picture: Handle<Image>,
    /// By [`TIERS`].
    relics: [Handle<BadgeMaterial>; 3],
    relic_socket: Handle<BadgeMaterial>,
}

/// The relics' camera and models while they are drawn. A level change takes them away with the
/// scene (`scene::world_scene`), and they are set up again.
#[derive(Resource)]
struct RelicCapture {
    stage: Entity,
    frames: u32,
}

pub struct TrackBadgesPlugin;

impl Plugin for TrackBadgesPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "badge.wgsl");
        let ready = PipelinesReady::default();
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                .insert_resource(ready.clone())
                .add_systems(Render, note_pipelines.in_set(RenderSystems::Cleanup));
        }
        app.insert_resource(ready)
            .add_plugins(UiMaterialPlugin::<BadgeMaterial>::default())
            .add_systems(Update, (build, capture).chain());
    }
}

fn build(
    mut commands: Commands,
    badges: Option<Res<TrackBadges>>,
    textures: Res<crate::Textures>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<BadgeMaterial>>,
) {
    if badges.is_some() {
        return;
    }
    let groups = crate::hud::pack_groups();
    let star = render::time_trial_stars::star_image(&groups, &textures.vram)
        .expect("the racer pack has the star");
    let star_size = UVec2::new(star.width as u32, star.height as u32);
    let star = crate::hud::atlas_image(star, &mut images);
    let relic_picture = images.add(Image::new_target_texture(
        RELIC_PIXELS * TIERS.len() as u32,
        RELIC_PIXELS,
        TextureFormat::Rgba8UnormSrgb,
        None,
    ));
    // A star's texel is the menu's; a relic's is a fraction of one.
    let whole = Rect::new(0.0, 0.0, 1.0, 1.0);
    let star_rim = star_size.as_vec2().recip();
    let mut star = |earned| materials.add(BadgeMaterial::new(&star, whole, star_rim, earned));
    let ps1 = |corners: Corners| Some(corners.map(crate::hud::ps1_tint));
    let stars = [star(ps1(N_TROPY_STAR)), star(ps1(N_OXIDE_STAR))];
    let star_socket = star(None);
    let tiers = TIERS.len() as f32;
    let relic_rim = Vec2::new(1.0 / tiers, 1.0) / RELIC_TEXELS as f32;
    let mut relic = |i: usize, earned| {
        let rect = Rect::new(i as f32 / tiers, 0.0, (i + 1) as f32 / tiers, 1.0);
        materials.add(BadgeMaterial::new(&relic_picture, rect, relic_rim, earned))
    };
    let relics = std::array::from_fn(|i| relic(i, Some(flat(Color::WHITE))));
    // Any tier's shape serves: they differ only in colour.
    let relic_socket = relic(0, None);
    commands.insert_resource(TrackBadges {
        star_size,
        stars,
        star_socket,
        relic_picture,
        relics,
        relic_socket,
    });
}

#[allow(clippy::too_many_arguments)]
fn capture(
    mut commands: Commands,
    badges: Option<Res<TrackBadges>>,
    taking: Option<ResMut<RelicCapture>>,
    model: Res<crate::solo_end::RelicModel>,
    textures: Res<crate::Textures>,
    stages: Query<()>,
    ready: Res<PipelinesReady>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut subtract_materials: ResMut<Assets<SubtractMaterial>>,
    mut done: Local<bool>,
) {
    let Some(badges) = badges else {
        return;
    };
    if *done {
        return;
    }
    if let Some(mut taking) = taking
        && stages.contains(taking.stage)
    {
        taking.frames += 1;
        if taking.frames >= SETTLE_FRAMES && ready.0.load(Ordering::Relaxed) {
            commands.entity(taking.stage).despawn();
            commands.remove_resource::<RelicCapture>();
            *done = true;
        }
        return;
    }
    let stage = commands
        .spawn((Transform::default(), Visibility::default()))
        .id();
    // One unit of the camera's view per relic, side by side.
    commands.spawn((
        ChildOf(stage),
        crate::scene::OverlayCamera,
        crate::pixel::OwnTarget,
        Camera3d::default(),
        Camera {
            order: -1,
            clear_color: ClearColorConfig::Custom(Color::NONE),
            ..default()
        },
        RenderTarget::Image(badges.relic_picture.clone().into()),
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::Fixed {
                width: TIERS.len() as f32,
                height: 1.0,
            },
            ..OrthographicProjection::default_3d()
        }),
        Transform::from_xyz(0.0, 0.0, 10.0),
        RenderLayers::layer(LAYER),
    ));
    for (i, &tier) in TIERS.iter().enumerate() {
        let Some(built) = crate::solo_end::build(&model.0, tier, &textures, &mut images) else {
            continue;
        };
        let extent = (built.high - built.low).max_element();
        let pivot = commands
            .spawn((
                ChildOf(stage),
                Transform::from_xyz(i as f32 - (TIERS.len() - 1) as f32 / 2.0, 0.0, 0.0)
                    .with_scale(Vec3::splat(0.9 / extent)),
                Visibility::default(),
            ))
            .id();
        built.spawn_on(
            LAYER,
            Transform::from_translation(-(built.low + built.high) / 2.0),
            pivot,
            &mut commands,
            &mut meshes,
            &mut materials,
            &mut subtract_materials,
        );
    }
    commands.insert_resource(RelicCapture { stage, frames: 0 });
}

/// Track `id`'s badges in `parent`, a relic and two stars side by side, the same size whatever
/// is earned.
pub(crate) fn spawn(
    commands: &mut Commands,
    parent: Entity,
    id: u32,
    size: &TexelSize,
    badges: Option<&TrackBadges>,
) {
    let holder = commands
        .spawn((
            ChildOf(parent),
            Node {
                align_items: AlignItems::Center,
                column_gap: size.x(STAR_GAP),
                ..default()
            },
            Pickable::IGNORE,
        ))
        .id();
    let relic_slot = commands
        .spawn((
            ChildOf(holder),
            // Square on screen, as the picture is: the menu's texels are not.
            Node {
                width: Val::Px(RELIC_TEXELS as f32 * size.0.y),
                height: size.y(RELIC_TEXELS),
                ..default()
            },
            Pickable::IGNORE,
        ))
        .id();
    let Some(badges) = badges else {
        // (The stars' column too, so the rows' badges line up once they are drawn.)
        spawn_stars(commands, holder, id, None, size, None);
        return;
    };
    let laps = race::DEFAULT_LAPS;
    let best = |kind| crate::pb::best_on(id, kind, laps).map(|o| o.final_ms);
    let relic = match best(Kind::Relic).and_then(|ms| race::relic::earned(id, laps, ms)) {
        Some(tier) => Some(&badges.relics[TIERS.iter().position(|t| *t == tier).unwrap()]),
        None => race::relic::target(id, laps, None).map(|_| &badges.relic_socket),
    };
    if let Some(relic) = relic {
        commands.spawn((
            ChildOf(relic_slot),
            MaterialNode(relic.clone()),
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            Pickable::IGNORE,
        ));
    }
    spawn_stars(commands, holder, id, best(Kind::TimeTrial), size, Some(badges));
}

/// Track `id`'s time-trial stars in `parent`, one over the other: retail's ghosts' that our
/// time-trial best `trial` beats, and a socket for each it doesn't. Empty but as wide without
/// `badges`.
pub(crate) fn spawn_stars(
    commands: &mut Commands,
    parent: Entity,
    id: u32,
    trial: Option<i32>,
    size: &TexelSize,
    badges: Option<&TrackBadges>,
) {
    let star_size = badges.map_or(UVec2::ZERO, |b| b.star_size);
    let stars = commands
        .spawn((
            ChildOf(parent),
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: size.y(STAR_GAP),
                width: size.x(star_size.x as usize),
                ..default()
            },
            Pickable::IGNORE,
        ))
        .id();
    let Some(badges) = badges else {
        return;
    };
    let laps = race::DEFAULT_LAPS;
    for ghost in [Ghost::NTropy, Ghost::NOxide] {
        if race::trial::time(id, laps, ghost).is_none() {
            continue;
        }
        let beaten = trial.is_some_and(|ms| race::trial::beaten(id, laps, ghost, ms));
        let star = if beaten {
            &badges.stars[ghost as usize]
        } else {
            &badges.star_socket
        };
        commands.spawn((
            ChildOf(stars),
            MaterialNode(star.clone()),
            Node {
                width: size.x(star_size.x as usize),
                height: size.y(star_size.y as usize),
                ..default()
            },
            Pickable::IGNORE,
        ));
    }
}
