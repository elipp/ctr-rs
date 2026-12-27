//! The kart's exhaust smoke as Bevy entities. Whether and where it puffs is
//! `vehicle::exhaust`, how a particle moves and looks is `render::particles`.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::image::ImageSampler;
use bevy::mesh::{MeshVertexAttribute, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use loader::icons::Icon;
use loader::vram::Vram;
use render::mesh::SCALE;
use render::particles::{DrawMode, Particle, Rng, Sprite, quarter_units_to_world};

use crate::drive::Kart;
use crate::kart::{Attached, Body, KartMotion, KartSlot, takes_parts_along};
use crate::mesh_write::{quad_indices, set_attributes, set_quads};
use crate::billboard::{
    self, ATTRIBUTE_ALONG, ATTRIBUTE_CORNER, ATTRIBUTE_STREAK, BillboardMaterial,
    BillboardSubtractMaterial, StreakMaterial,
};

/// The live particles; they tick with the game.
/// (They are only drawn, so unlike the karts they are not part of the rollback: a puff from a
/// predicted pad that turns out wrong is just a puff that was not quite right.)
#[derive(Resource)]
pub struct Particles {
    /// By the slot of the kart they belong to: every kart's meshes look for their own each frame,
    /// which in one list for all would be quadratic in the karts.
    by_slot: Vec<Vec<Particle>>,
    pub rng: Rng,
}

impl Particles {
    pub fn new() -> Particles {
        Particles {
            by_slot: Vec::new(),
            rng: Rng::new(0x2545_f491),
        }
    }

    pub fn clear(&mut self) {
        self.by_slot.clear();
    }

    fn of(&self, slot: usize) -> &[Particle] {
        self.by_slot.get(slot).map_or(&[], Vec::as_slice)
    }

    fn push(&mut self, slot: usize, particle: Particle) {
        if self.by_slot.len() <= slot {
            self.by_slot.resize_with(slot + 1, Vec::new);
        }
        self.by_slot[slot].push(particle);
    }

    /// The sparks of this game tick (before [`Particles::tick`]) of kart `slot`: the landing and
    /// the scrape of a wall that the sim saw.
    pub fn sparks(
        &mut self,
        slot: usize,
        landing: Option<vehicle::sparks::Landing>,
        wall: Option<vehicle::sparks::Wall>,
    ) {
        if let Some(l) = landing {
            for _ in 0..LANDING_SPARKS {
                let spark = Particle::landing_spark(l.back, l.side, l.push, &mut self.rng);
                self.push(slot, spark);
            }
        }
        if let Some(w) = wall {
            let m = w.matrix;
            let spark =
                Particle::wall_spark(w.tire, |v| vehicle::exhaust::rotate(&m, v), &mut self.rng);
            self.push(slot, spark);
        }
    }

    /// The dirt, grass or snow that the kart's tires threw this game tick (before
    /// [`Particles::tick`]). `timer` is the game's frame counter.
    pub fn spray(&mut self, slot: usize, spray: &Option<vehicle::sparks::Spray>, timer: u32) {
        use render::particles::{
            TERRAIN_DIRT, TERRAIN_GRASS_DARK, TERRAIN_GRASS_LIGHT, TERRAIN_SNOW,
        };
        use vehicle::sparks::Kick;
        let Some(spray) = spray else {
            return;
        };
        let set: &[_] = match spray.kick {
            Kick::Dirt => &TERRAIN_DIRT,
            Kick::LightGrass => &TERRAIN_GRASS_LIGHT,
            Kick::DarkGrass => &TERRAIN_GRASS_DARK,
            Kick::Snow => &TERRAIN_SNOW,
        };
        for &tire in &spray.tires {
            let streak = Particle::terrain_spray(
                set,
                tire,
                |v| vehicle::exhaust::rotate(&spray.matrix, v),
                timer,
                &mut self.rng,
            );
            self.push(slot, streak);
        }
    }

    /// The puffs of this game tick of kart `slot` (before [`Particles::tick`]): smoke, or bubbles
    /// where the pipe is under water.
    pub fn puffs(&mut self, slot: usize, puffs: &[vehicle::exhaust::Puff]) {
        for puff in puffs {
            let make = if puff.underwater {
                Particle::bubble
            } else {
                Particle::exhaust
            };
            let smoke = make(puff.position, puff.velocity, puff.dark, &mut self.rng);
            self.push(slot, smoke);
        }
    }

    /// The drops that the wake of kart `slot` threw up this game tick (`wake_particles`).
    pub fn splashes(&mut self, slot: usize, count: u8) {
        for _ in 0..count {
            let drop = Particle::splash(&mut self.rng);
            self.push(slot, drop);
        }
    }

    /// The clods that kart `slot` threw up in mud this game tick (`mud_particles`).
    pub fn clods(&mut self, slot: usize, count: u8) {
        for _ in 0..count {
            let clod = Particle::mud_splash(&mut self.rng);
            self.push(slot, clod);
        }
    }

    /// One game tick: every particle moves, after the karts have puffed (retail updates the
    /// particles after the threads, so a new puff starts at its pipe). `heights` is each kart's
    /// height (`instSelf->matrix.t[1]`), which the bubbles pop at the surface by.
    pub fn tick(&mut self, heights: &[i32]) {
        let rng = &mut self.rng;
        for (slot, particles) in self.by_slot.iter_mut().enumerate() {
            let height = heights.get(slot);
            particles.retain_mut(|p| {
                let alive = p.update();
                if let Some(&y) = height {
                    p.surface(y, rng);
                }
                alive
            });
        }
    }
}

/// The first pictures of the level's icon groups 7, 8, 9 and 13 (`bubble`, `bubblepop`, `drop`,
/// `mud`): the exhaust's bubble, its pop, the splash's drop and the clod of mud. The level keeps
/// them, not the racers.
pub fn water_icons(dram: &loader::dram::DramFile) -> [Option<Icon>; 4] {
    let groups = loader::icons::parse_level_groups(dram).unwrap_or_default();
    [7, 8, 9, 13].map(|id| {
        groups
            .iter()
            .find(|g| g.group_id == id)
            .and_then(|g| g.icons.first().cloned())
    })
}

/// `VEH_EMITTER_GROUND_SPARK_COUNT`
const LANDING_SPARKS: usize = 10;

/// Width of a spark's streak, in game units.
const SPARK_WIDTH: f32 = 1.2;

/// The particles of one blend mode, of all the sprites (the smoke, a bubble, a pop, a drop, a clod):
/// one mesh and one texture with all their pictures, as a draw is the cost.
///
/// A local player's kart has its own ([`Attached`] to it), to be sorted with its wheels, flames and
/// the water. Those of the karts in the world's layer share one without an [`Attached`], since a
/// changed mesh costs the render world far more than the quads in it do; that one has a single place
/// in the transparent sort, so it may be ordered wrong with what is near any one of them.
#[derive(Component)]
pub struct Smoke {
    mode: DrawMode,
    sprites: Vec<Place>,
}

/// Where a sprite's picture is in its [`Smoke`]'s texture, and its size in texels.
#[derive(Clone, Copy)]
struct Place {
    sprite: Sprite,
    uv_min: Vec2,
    uv_size: Vec2,
    width: i32,
    height: i32,
}

/// The pictures side by side in one texture, a texel of nothing between them so that the nearest
/// sampling at a quad's edge can't take the neighbour's.
fn atlas(pictures: &[(Sprite, Vec<u8>, i32, i32)]) -> (Image, Vec<Place>) {
    let width: i32 = pictures.iter().map(|(_, _, w, _)| w + 1).sum::<i32>() - 1;
    let height = pictures.iter().map(|(_, _, _, h)| *h).max().unwrap_or(1);
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    let mut places = Vec::with_capacity(pictures.len());
    let mut x0 = 0;
    for (sprite, picture, w, h) in pictures {
        for y in 0..*h {
            let from = (y * w * 4) as usize;
            let to = ((y * width + x0) * 4) as usize;
            rgba[to..to + (w * 4) as usize].copy_from_slice(&picture[from..from + (w * 4) as usize]);
        }
        places.push(Place {
            sprite: *sprite,
            uv_min: Vec2::new(x0 as f32 / width as f32, 0.0),
            uv_size: Vec2::new(*w as f32 / width as f32, *h as f32 / height as f32),
            width: *w,
            height: *h,
        });
        x0 += w + 1;
    }
    (texture(rgba, width, height), places)
}

/// The picture of an icon as a texture, and its size in texels.
pub fn icon_image(icon: &Icon, vram: &Vram) -> (Image, i32, i32) {
    icon_image_blended(icon, vram, 255)
}

/// The picture of an icon for a sprite that is blended with the picture behind it: only the
/// texels with the semi-transparency bit are (the GPU's blend is per texel), at `alpha`, and the
/// others are drawn solid.
pub fn icon_image_blended(icon: &Icon, vram: &Vram, alpha: u8) -> (Image, i32, i32) {
    let (rgba, width, height) = icon_rgba(icon, vram, alpha);
    (texture(rgba, width, height), width, height)
}

/// [`icon_image_blended`]'s texels, row by row.
fn icon_rgba(icon: &Icon, vram: &Vram, alpha: u8) -> (Vec<u8>, i32, i32) {
    let (u0, v0) = icon.layout.uv[0];
    let width = icon.layout.uv[1].0 as i32 - u0 as i32 + 1;
    let height = icon.layout.uv[2].1 as i32 - v0 as i32 + 1;
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    for y in 0..height as usize {
        for x in 0..width as usize {
            if let Ok(Some((mut c, stp))) = vram.texel_stp(
                &icon.layout,
                u0.wrapping_add(x as u8),
                v0.wrapping_add(y as u8),
            ) {
                if stp {
                    c[3] = (c[3] as u32 * alpha as u32 / 255) as u8;
                }
                rgba[(y * width as usize + x) * 4..][..4].copy_from_slice(&c);
            }
        }
    }
    (rgba, width, height)
}

fn texture(rgba: Vec<u8>, width: i32, height: i32) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: width as u32,
            height: height as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::nearest();
    image
}

/// How much taller than wide a retail screen pixel is: the picture is 512 by 216 pixels (`MainMain`'s
/// draw environments) shown at 4:3. The sprites are twice as wide in the camera's space to make up
/// for it, while the viewer's picture has square pixels, so their height needs the same stretch.
pub(crate) const SCREEN_PIXEL_ASPECT: f32 = (512.0 * 3.0 / 4.0) / 216.0;

/// Most quads drawn of one kart in one mesh.
const MAX_QUADS: usize = 64;

/// A sprite's corners' places in its picture, in [`Particle::corners`]' order.
const QUAD_UVS: [Vec2; 4] = [
    Vec2::new(0.0, 0.0),
    Vec2::new(1.0, 0.0),
    Vec2::new(0.0, 1.0),
    Vec2::new(1.0, 1.0),
];

/// The streaks of the sparks of all the karts that [`spark_layer`] puts in `layer`, in one mesh: a
/// changed mesh costs the render world far more than the quads in it do. They need no sorting among
/// themselves.
#[derive(Component)]
pub struct SparkLines {
    layer: usize,
    /// The streaks that are drawn over the picture (the grass's), not added to it.
    solid: bool,
}

/// The render layer of the sparks of a kart in `layer`. Sparks start at the ground and the wall and
/// fly into them; retail has no depth buffer to hide them there, so theirs are over the track: in
/// the layer of the camera that draws over it. That is the kart's own layer for a local player (the
/// others' views draw it in the world, depth tested, like the kart); the karts of an online game
/// are in the world's, and their sparks in ours.
fn spark_layer(layer: usize) -> usize {
    if layer == 0 { crate::KART_LAYER } else { layer }
}

/// Spawns the race scene's [`SparkLines`], which `update_sparks` fills: untextured streaks that fade
/// out towards their tails. Those of the grass are drawn over the picture, the others added to it.
pub fn spawn_sparks(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StreakMaterial>>,
) {
    for (solid, alpha_mode) in [(false, AlphaMode::Add), (true, AlphaMode::Opaque)] {
        let material = materials.add(StreakMaterial {
            base: StandardMaterial {
                base_color: Color::WHITE,
                unlit: true,
                cull_mode: None,
                double_sided: true,
                alpha_mode,
                ..default()
            },
            extension: billboard::Streak {},
        });
        for layer in (0..crate::drive::MAX_PLAYERS).map(crate::player_layer) {
            // (Room for one: a mesh is never empty.)
            let mut mesh = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::default(),
            );
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 4]);
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.0f32; 4]; 4]);
            mesh.insert_attribute(ATTRIBUTE_STREAK, vec![[0.0f32; 2]; 4]);
            mesh.insert_attribute(ATTRIBUTE_ALONG, vec![[0.0f32; 3]; 4]);
            mesh.insert_indices(quad_indices(1));
            commands.spawn((
                SparkLines { layer, solid },
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(material.clone()),
                Transform::default(),
                Visibility::Hidden,
                RenderLayers::layer(layer),
                NoFrustumCulling,
            ));
        }
    }
}

/// How far behind the kart the pipes are (`exhaust::POSITION_Z`, at the model's size).
const PIPE_Z: f32 = -56.0;

/// The smoke of a local player's `kart`, in its render layer.
///
/// All of it is in the kart's own layer, as in retail (`otIndexOffset` is the kart's
/// `depthBiasNormal`: it is ordered with the kart's parts and wheels, not put behind the water).
pub fn spawn(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    meshes: &mut Assets<Mesh>,
    billboard_materials: &mut Assets<BillboardMaterial>,
    billboard_subtract_materials: &mut Assets<BillboardSubtractMaterial>,
    icon: &Icon,
    water: &[Option<Icon>; 4],
    vram: &Vram,
    kart: Entity,
    layer: usize,
) {
    spawn_smoke(
        commands,
        images,
        meshes,
        billboard_materials,
        billboard_subtract_materials,
        icon,
        water,
        vram,
        MAX_QUADS,
        || (Attached(kart), RenderLayers::layer(layer)),
    );
}

/// Spawns the race scene's [`Smoke`] of the karts in the world's layer, which `update_shared` fills.
pub fn spawn_shared(
    parts: Res<crate::KartParts>,
    textures: Res<crate::Textures>,
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut billboard_materials: ResMut<Assets<BillboardMaterial>>,
    mut billboard_subtract_materials: ResMut<Assets<BillboardSubtractMaterial>>,
) {
    let Some(icon) = &parts.smoke else {
        return;
    };
    spawn_smoke(
        &mut commands,
        &mut images,
        &mut meshes,
        &mut billboard_materials,
        &mut billboard_subtract_materials,
        icon,
        &water_icons(&textures.dram),
        &textures.vram,
        // (A mesh is never empty.)
        1,
        || (Visibility::Hidden, RenderLayers::layer(0)),
    );
}

/// A [`Smoke`] for each blend mode, with room for `quads`, and `with` on each.
fn spawn_smoke<B: Bundle>(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    meshes: &mut Assets<Mesh>,
    billboard_materials: &mut Assets<BillboardMaterial>,
    billboard_subtract_materials: &mut Assets<BillboardSubtractMaterial>,
    icon: &Icon,
    water: &[Option<Icon>; 4],
    vram: &Vram,
    quads: usize,
    with: impl Fn() -> B,
) {
    let [bubble, pop, drop, mud] = water;
    let sprites = [
        (Sprite::Smoke, Some(icon)),
        (Sprite::Bubble, bubble.as_ref()),
        (Sprite::BubblePop, pop.as_ref()),
        (Sprite::Splash, drop.as_ref()),
        (Sprite::Mud, mud.as_ref()),
    ];
    let pictures = |alpha| {
        let pictures: Vec<_> = sprites
            .iter()
            .filter_map(|&(sprite, icon)| {
                let (rgba, w, h) = icon_rgba(icon?, vram, alpha);
                Some((sprite, rgba, w, h))
            })
            .collect();
        atlas(&pictures)
    };
    let (solid, places) = pictures(255);
    let image = crate::shared_image(images, solid);
    // Half the sprite and half the picture behind it (the clods of mud), on the texels that
    // are semi-transparent.
    let average = crate::shared_image(images, pictures(128).0);
    let base = |alpha_mode, texture: &Handle<Image>| StandardMaterial {
        base_color: Color::WHITE,
        base_color_texture: Some(texture.clone()),
        unlit: true,
        cull_mode: None,
        double_sided: true,
        alpha_mode,
        ..default()
    };
    let mut smoke = |mode| {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        for (attribute, values) in SmokeQuads::blank(quads).attributes() {
            mesh.insert_attribute(attribute, values);
        }
        mesh.insert_indices(quad_indices(quads));
        (
            Smoke {
                mode,
                sprites: places.clone(),
            },
            Mesh3d(meshes.add(mesh)),
            Transform::default(),
            NoFrustumCulling,
            with(),
        )
    };
    for (mode, alpha_mode, texture) in [
        (DrawMode::Add, AlphaMode::Add, &image),
        (DrawMode::Average, AlphaMode::Blend, &average),
    ] {
        let material = billboard_materials.add(BillboardMaterial {
            base: base(alpha_mode, texture),
            extension: billboard::Billboard {},
        });
        commands.spawn((smoke(mode), MeshMaterial3d(material)));
    }
    let material = billboard_subtract_materials.add(BillboardSubtractMaterial {
        base: base(AlphaMode::Blend, &image),
        extension: billboard::BillboardSubtract {},
    });
    commands.spawn((smoke(DrawMode::Subtract), MeshMaterial3d(material)));
}

/// The vertices of a [`Smoke`] mesh, four to a quad.
#[derive(Default)]
struct SmokeQuads {
    positions: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    corners: Vec<[f32; 2]>,
    uvs: Vec<[f32; 2]>,
}

impl SmokeQuads {
    /// `quads` quads that draw nothing.
    fn blank(quads: usize) -> SmokeQuads {
        let mut blank = SmokeQuads::default();
        blank.pad(quads);
        blank
    }

    fn pad(&mut self, quads: usize) {
        self.positions.resize(4 * quads, [0.0; 3]);
        self.colors.resize(4 * quads, [0.0; 4]);
        self.corners.resize(4 * quads, [0.0; 2]);
        self.uvs.resize(4 * quads, [0.0; 2]);
    }

    /// The particles of the kart at `kart` that `smoke` draws, `t` of the way to where their next
    /// update puts them. `origin` is where the mesh is.
    fn push(&mut self, smoke: &Smoke, particles: &[Particle], kart: Vec3, origin: Vec3, t: f32) {
        let wanted = particles
            .iter()
            .filter(|p| !p.is_line() && p.draw_mode() == smoke.mode)
            .filter_map(|p| {
                let place = smoke.sprites.iter().find(|s| s.sprite == p.sprite)?;
                Some((p, place, p.corners(place.width, place.height)?))
            })
            .take(MAX_QUADS);
        for (p, place, corners) in wanted {
            // (From the kart, in 1/256 game units.)
            let (position, velocity) = (p.position(), p.velocity());
            let at = Vec3::from_array(std::array::from_fn(|a| {
                position[a] as f32 + velocity[a] as f32 * t
            }));
            let mut center = kart + at / 256.0 * SCALE;
            // (The mud's and the wake's height is the world's, not the kart's.)
            if p.ignores_kart_height() {
                center.y = at.y / 256.0 * SCALE;
            }
            // (A particle with its own green and blue, like the mud's, is tinted in them.)
            let gain = p.rgb().map(|c| c as f32 / 128.0);
            for ([x, y], uv) in corners.into_iter().zip(QUAD_UVS) {
                // The shader puts the offset on each view's own right and up.
                self.corners.push([
                    quarter_units_to_world(x as f32),
                    -(quarter_units_to_world(y as f32) * SCREEN_PIXEL_ASPECT),
                ]);
                self.positions.push((center - origin).to_array());
                self.colors.push([gain[0], gain[1], gain[2], 1.0]);
                self.uvs.push((place.uv_min + uv * place.uv_size).to_array());
            }
        }
    }

    fn attributes(self) -> [(MeshVertexAttribute, VertexAttributeValues); 4] {
        [
            (Mesh::ATTRIBUTE_POSITION, self.positions.into()),
            (Mesh::ATTRIBUTE_COLOR, self.colors.into()),
            (ATTRIBUTE_CORNER, self.corners.into()),
            (Mesh::ATTRIBUTE_UV_0, self.uvs.into()),
        ]
    }
}

/// Lays out the local players' own [`Smoke`].
pub fn update(
    mut smoke: Query<(&Smoke, &Attached, &Mesh3d, &mut Transform)>,
    karts: Query<(&Transform, &KartSlot), Without<Smoke>>,
    particles: Res<Particles>,
    between: crate::between::Between,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let t = between.fraction();
    for (smoke, attached, mesh, mut transform) in &mut smoke {
        let Ok((pose, slot)) = karts.get(attached.0) else {
            continue;
        };
        let kart = pose.translation;
        // The smoke sorts as one mesh, by its centre: the pipes', so that it is ordered with the
        // wheels as that spot is (the particles are relative to it).
        let origin = kart + pose.rotation * Vec3::new(0.0, 0.0, PIPE_Z * SCALE);
        transform.translation = origin;
        let mut quads = SmokeQuads::default();
        quads.push(smoke, particles.of(slot.0), kart, origin, t);
        // (Not only the live ones, as in the shared mesh: whether this one shows is up to
        // `kart::hide_parts`, so it can't be hidden for being empty.)
        quads.pad(MAX_QUADS);
        set_attributes(&mut meshes, &mesh.0, quads.attributes());
    }
}

/// Lays out the [`Smoke`] that the karts in the world's layer share.
pub fn update_shared(
    mut smoke: Query<(&Smoke, &Mesh3d, &mut Visibility), Without<Attached>>,
    karts: Query<
        (&Transform, &KartSlot, &Body, &KartMotion, &Visibility, Has<Kart>),
        Without<Smoke>,
    >,
    practice: Res<crate::drive::Practice>,
    particles: Res<Particles>,
    between: crate::between::Between,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let t = between.fraction();
    let running_up = practice.running_up();
    for (smoke, mesh, mut visibility) in &mut smoke {
        let mut quads = SmokeQuads::default();
        for (kart, slot, body, motion, shown, ours) in &karts {
            if body.layer == 0 && !takes_parts_along(motion, shown, ours, running_up, false) {
                quads.push(smoke, particles.of(slot.0), kart.translation, Vec3::ZERO, t);
            }
        }
        if quads.positions.is_empty() {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        }
        visibility.set_if_neq(Visibility::Inherited);
        set_quads(&mut meshes, &mesh.0, quads.attributes());
    }
}

/// Lays the sparks out as streaks facing the camera, from a coloured head to a dark tail, and hides
/// the meshes that have none.
pub fn update_sparks(
    mut lines: Query<(&SparkLines, &Mesh3d, &mut Visibility)>,
    karts: Query<
        (&Transform, &KartSlot, &Body, &KartMotion, &Visibility, Has<Kart>),
        Without<SparkLines>,
    >,
    practice: Res<crate::drive::Practice>,
    particles: Res<Particles>,
    between: crate::between::Between,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let t = between.fraction();
    let running_up = practice.running_up();
    let world = |v: Vec3| v / 256.0 * SCALE;
    let half = SPARK_WIDTH * SCALE / 2.0;
    for (lines, mesh, mut visibility) in &mut lines {
        let mut positions = Vec::new();
        let mut colors = Vec::new();
        let mut streaks = Vec::new();
        let mut alongs = Vec::new();
        for (kart, slot, body, motion, shown, ours) in &karts {
            if spark_layer(body.layer) != lines.layer
                || takes_parts_along(motion, shown, ours, running_up, false)
            {
                continue;
            }
            let wanted = particles
                .of(slot.0)
                .iter()
                .filter(|p| p.is_line() && p.semi_transparent() != lines.solid)
                .take(MAX_QUADS);
            for p in wanted {
                let (position, velocity) = (p.position(), p.velocity());
                let head = kart.translation
                    + world(Vec3::from_array(std::array::from_fn(|a| {
                        position[a] as f32 + velocity[a] as f32 * t
                    })));
                let along = world(Vec3::from_array(p.line_tail().map(|v| v as f32)));
                let color = p.rgb().map(|c| c as f32 / 255.0);
                // A line that does not fade keeps its colour to the tail.
                let tail_shade = if p.line_fades() { 0.0 } else { 1.0 };
                // Head and tail, each to either side.
                for (end, sign, shade) in [
                    (0.0, 1.0, 1.0),
                    (0.0, -1.0, 1.0),
                    (1.0, 1.0, tail_shade),
                    (1.0, -1.0, tail_shade),
                ] {
                    // The shader finds the side for each view.
                    positions.push(head.to_array());
                    streaks.push([sign * half, end]);
                    alongs.push(along.to_array());
                    colors.push([color[0] * shade, color[1] * shade, color[2] * shade, 1.0]);
                }
            }
        }
        if positions.is_empty() {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        }
        visibility.set_if_neq(Visibility::Inherited);
        set_quads(
            &mut meshes,
            &mesh.0,
            [
                (Mesh::ATTRIBUTE_POSITION, positions.into()),
                (Mesh::ATTRIBUTE_COLOR, colors.into()),
                (ATTRIBUTE_STREAK, streaks.into()),
                (ATTRIBUTE_ALONG, alongs.into()),
            ],
        );
    }
}
