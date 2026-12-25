//! The minimap at the bottom right, as retail draws it with one player (`UI_Map_DrawMap`,
//! `UI_Map_DrawDrivers`): the level's picture of the track (`render::minimap`), and a dot on it
//! for each kart. Ours (the one the camera follows) is a player's dot, which flashes between its
//! character's colour and white, on top of the others; every other kart, a player's or a bot's,
//! has the smaller dot that retail gives its bots, in its character's colour. The speedometer can take its place (`speedometer.rs`).
//!
//! The picture blends as the PS1 draws it: its texels with the STP bit (the grey edge of the
//! track) add to the scene behind, the others cover it. The UI's images are alpha blended, so the
//! picture is a node of its own material, premultiplied.

use bevy::asset::embedded_asset;
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, BlendState, RenderPipelineDescriptor};
use bevy::shader::ShaderRef;
use loader::icons::parse_level_icons;
use loader::lev::Minimap;
use render::minimap::{BOT_DOT, BOTTOM, PLAYER_DOT, RIGHT, dot_image, dot_position, map_image};

use crate::hud;
use crate::hud::{atlas_image, pack_groups};
use crate::hud_view::{HudView, HudViews, Scope};
use crate::{Textures, Track};

/// The picture's material: its texels as they are, blended premultiplied.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
struct MapMaterial {
    #[texture(0)]
    #[sampler(1)]
    picture: Handle<Image>,
}

impl UiMaterial for MapMaterial {
    fn fragment_shader() -> ShaderRef {
        concat!("embedded://", env!("CARGO_PKG_NAME"), "/minimap.wgsl").into()
    }

    fn specialize(descriptor: &mut RenderPipelineDescriptor, _key: UiMaterialKey<Self>) {
        for target in descriptor
            .fragment
            .iter_mut()
            .flat_map(|f| f.targets.iter_mut())
            .flatten()
        {
            target.blend = Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        }
    }
}

/// The picture, with the level's layout and the picture's size in texels.
#[derive(Component)]
struct Map {
    layout: Minimap,
    size: (usize, usize),
}

/// The dot of a kart: the one in a slot of the race, or a solo run's ghost (`ghost.rs`).
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Dot {
    Kart(usize),
    Ghost(crate::ghost::Source),
}

/// The dots, untinted, and their size in texels.
#[derive(Resource)]
struct DotImages {
    bot: Handle<Image>,
    player: Handle<Image>,
    size: (usize, usize),
}

/// Each character's dot colour (retail's `data.colors` from `CRASH_BLUE` on), by character.
const DOT_COLORS: [Color; 16] = [
    Color::srgb_u8(0x00, 0x66, 0xF5), // Crash
    Color::srgb_u8(0xF6, 0x00, 0x00), // Cortex
    Color::srgb_u8(0x5B, 0xDC, 0x00), // Tiny
    Color::srgb_u8(0xF5, 0x00, 0xF5), // Coco
    Color::srgb_u8(0xA9, 0x00, 0xFF), // N. Gin
    Color::srgb_u8(0xAA, 0xCC, 0x00), // Dingo
    Color::srgb_u8(0x00, 0xE6, 0xE6), // Polar
    Color::srgb_u8(0x55, 0x00, 0xFF), // Pura
    Color::srgb_u8(0x40, 0x60, 0x80), // Pinstripe
    Color::srgb_u8(0xE6, 0xD3, 0x00), // Papu
    Color::srgb_u8(0xFF, 0x7F, 0x00), // Roo
    Color::srgb_u8(0xCC, 0x97, 0x47), // Joe
    Color::srgb_u8(0x40, 0xBF, 0xFF), // N. Tropy
    Color::srgb_u8(0xFF, 0xFF, 0xFF), // Penta
    Color::srgb_u8(0x80, 0x80, 0x80), // Fake Crash
    Color::srgb_u8(0x80, 0xE6, 0x50), // Oxide
];

pub struct MinimapPlugin;

impl Plugin for MinimapPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "minimap.wgsl");
        app.add_plugins(UiMaterialPlugin::<MapMaterial>::default())
            .add_systems(
                Update,
                (build, show, hide_for_speedometer)
                    .chain()
                    .run_if(crate::drive::driving),
            );
    }
}

/// Puts the picture up for the level, when there is none or the level changed; the dots' images
/// are made once.
fn build(
    mut commands: Commands,
    track: Res<Track>,
    textures: Res<Textures>,
    dots: Option<Res<DotImages>>,
    hud: HudViews,
    maps: Query<(Entity, &HudView), With<Map>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<MapMaterial>>,
    mut none: Local<bool>,
) {
    if dots.is_none() {
        let groups = pack_groups();
        let dot = |id| dot_image(&groups, &textures.vram, id);
        let (Some(bot), Some(player)) = (dot(BOT_DOT), dot(PLAYER_DOT)) else {
            panic!("the racer pack has the minimap's dots");
        };
        let size = (player.width, player.height);
        commands.insert_resource(DotImages {
            bot: atlas_image(bot, &mut images),
            player: atlas_image(player, &mut images),
            size,
        });
    }
    let missing = if track.is_changed() {
        *none = false;
        for (map, _) in &maps {
            commands.entity(map).despawn();
        }
        hud.missing_in(Scope::Unsplit, [])
    } else if *none {
        return;
    } else {
        hud.missing_in(Scope::Unsplit, maps.iter().map(|(_, v)| *v))
    };
    if missing.is_empty() {
        return;
    }
    let layout = Minimap::parse(&textures.dram).ok().flatten();
    let icons = parse_level_icons(&textures.dram).unwrap_or_default();
    let Some((layout, picture)) = layout.and_then(|layout| {
        Some((
            layout,
            map_image(&icons, &textures.vram, layout.top_half_mode == 0)?,
        ))
    }) else {
        *none = true;
        return;
    };
    let size = (picture.width, picture.height);
    let material = materials.add(MapMaterial {
        picture: atlas_image(picture, &mut images),
    });
    for top in missing {
        commands.spawn((
            Map { layout, size },
            top.node(),
            // Retail has none in a split screen (it has a progress bar there, which is not made
            // yet).
            Scope::Unsplit,
            MaterialNode(material.clone()),
            Node {
                position_type: PositionType::Absolute,
                right: hud::x((hud::WIDTH - RIGHT) as f32),
                bottom: hud::y((hud::HEIGHT - BOTTOM) as f32),
                width: hud::x(size.0 as f32),
                height: hud::y(size.1 as f32),
                ..default()
            },
            Pickable::IGNORE,
        ));
    }
}

/// The dots are the picture's children, so they hide with it.
fn hide_for_speedometer(
    showing: Res<crate::speedometer::ShowSpeedometer>,
    mut maps: Query<(&HudView, &mut Visibility), With<Map>>,
) {
    for (&view, mut map) in &mut maps {
        map.set_if_neq(if showing.get(view) {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        });
    }
}

/// TODO: retail shows a progress bar in the middle of the screen in a split screen, where there
/// is no minimap (`build` leaves it out).
///
/// Moves each kart's dot to where it is, and tints it, on the map of each view (where that view's
/// own kart is the player's dot).
fn show(
    mut commands: Commands,
    sim: Res<crate::props::Sim>,
    race_on: Res<crate::race_on::RaceOn>,
    config: Res<crate::config::Config>,
    hud: HudViews,
    images: Option<Res<DotImages>>,
    maps: Query<(Entity, &HudView, &Map, Option<&Children>)>,
    mut dots: Query<(Entity, &Dot, &mut ImageNode, &mut Node, &mut ZIndex)>,
) {
    let Some(images) = images else {
        return;
    };
    let karts = &sim.race.karts;
    let flash = sim.race.objects.ticks() & 2 != 0;
    let ghosts: Vec<_> = (race_on.get().map(|race| &race.ghosts))
        .map(|ghosts| {
            let shown = ghosts.shown(config.ghosts);
            (ghosts.iter())
                .filter(|&(source, _)| shown.has(source))
                .map(|(source, ghost)| (Dot::Ghost(source), ghost.kart()))
                .collect()
        })
        .unwrap_or_default();
    for (map_entity, &HudView(view), map, children) in &maps {
        let Some(kart) = hud.get(view) else {
            continue;
        };
        let own = kart.slot;
        for &child in children.into_iter().flatten() {
            if let Ok((entity, dot, ..)) = dots.get(child)
                && match *dot {
                    Dot::Kart(slot) => slot >= karts.len(),
                    Dot::Ghost(_) => !ghosts.iter().any(|&(d, _)| d == *dot),
                }
            {
                commands.entity(entity).despawn();
            }
        }
        for (dot, kart) in karts
            .iter()
            .enumerate()
            .map(|(slot, kart)| (Dot::Kart(slot), kart))
            .chain(ghosts.iter().copied())
        {
            let d = &kart.driver;
            let character = (d.character as usize).min(DOT_COLORS.len() - 1);
            // (Retail's one player has the player's dot and the bots the others: here the others
            // are the other players too.) A player's ghost flickers between Crash's blue and
            // Cortex's red every frame (`UI_Map_DrawGhosts`); the server record's is out of step
            // with ours, so that the two read apart.
            let (image, ps1_color) = match dot {
                Dot::Ghost(source) => {
                    let phase = (source == crate::ghost::Source::World) as u32;
                    let tick = sim.race.objects.ticks().wrapping_add(phase) & 1;
                    (&images.bot, DOT_COLORS[tick as usize])
                }
                Dot::Kart(slot) if slot != own => (&images.bot, DOT_COLORS[character]),
                Dot::Kart(_) if flash => (&images.player, DOT_COLORS[character]),
                Dot::Kart(_) => (&images.player, Color::WHITE),
            };
            let color = hud::ps1_tint(ps1_color);
            let (fx, fy) = dot_position(&map.layout, map.size, d.pos_curr.x, d.pos_curr.z);
            let node = Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(fx * 100.0),
                top: Val::Percent(fy * 100.0),
                width: Val::Percent(images.size.0 as f32 / map.size.0 as f32 * 100.0),
                height: Val::Percent(images.size.1 as f32 / map.size.1 as f32 * 100.0),
                ..default()
            };
            let z = ZIndex(if dot == Dot::Kart(own) { 1 } else { 0 });
            let existing = children
                .into_iter()
                .flatten()
                .find(|&&c| dots.get(c).is_ok_and(|(_, d, ..)| *d == dot));
            match existing.and_then(|&c| dots.get_mut(c).ok()) {
                Some((_, _, mut current, mut current_node, mut current_z)) => {
                    if current.image != *image {
                        current.image = image.clone();
                    }
                    if current.color != color {
                        current.color = color;
                    }
                    current_node.set_if_neq(node);
                    current_z.set_if_neq(z);
                }
                None => {
                    commands.spawn((
                        dot,
                        ImageNode::new(image.clone())
                            .with_color(color)
                            .with_mode(NodeImageMode::Stretch),
                        node,
                        z,
                        Pickable::IGNORE,
                        ChildOf(map_entity),
                    ));
                }
            }
        }
    }
}
