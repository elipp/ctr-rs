//! The bodies of the karts, posed by the GPU, so that no mesh is written as they move: an upload
//! costs the render world by the mesh, which was the most of a frame with 128 karts. All the
//! karts of a character share its meshes, its materials and a buffer of every frame of its
//! model; what is a kart's own is a row of one more buffer ([`BodyState`]), whose index is the
//! `MeshTag` of its parts. `bodies.wesl` does the blending.
//!
//! It takes storage buffers, which WebGL2 has not got: [`Bodies::spawn`] makes nothing there, and
//! `kart.rs` gives the kart meshes of its own, which `kart::animate` poses on the CPU. A kart has
//! a [`PosedRig`] or a [`KartRig`](crate::kart::KartRig), never both.
//!
//! The cut at the water line is what `submerge.rs` does to the others, by `discard`: see [`Side`].

use std::sync::{Arc, Weak};

use bevy::asset::{AssetEventSystems, RenderAssetUsages, embedded_asset};
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{NoAutoAabb, RenderLayers};
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::system::SystemParam;
use bevy::ecs::world::DeferredWorld;
use bevy::mesh::{
    Indices, MeshTag, MeshVertexAttribute, MeshVertexBufferLayoutRef, PrimitiveTopology,
};
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError, VertexFormat,
};
use bevy::render::renderer::RenderDevice;
use bevy::render::storage::ShaderBuffer;
use bevy::shader::ShaderRef;
use loader::model::ModelHeader;
use loader::vram::Vram;
use render::mesh::{self, PARTS, Part};

use crate::assets::Kit;
use crate::drive::animation_pose;
use crate::ghost::Fade;
use crate::kart::{Blend, KartMotion, KartSlot};

/// Which of the model's vertices a vertex is (`render::mesh::corner_vertices`).
const ATTRIBUTE_MODEL_VERTEX: MeshVertexAttribute = MeshVertexAttribute::new(
    "ModelVertex",
    u32::from_be_bytes(*b"mdvx") as u64,
    VertexFormat::Uint32,
);

/// The sides of the water line in a part's `MeshTag`, over its row (`bodies.wesl`): none is whole.
const OVER: u32 = 1 << 30;
const UNDER: u32 = 1 << 31;

const _: () = assert!(vehicle::force::WATERLINE_Y == 0, "bodies.wesl has it as 0");

/// How the faces of a [`BodyMaterial`] reach the picture. One material type for all, so that a
/// depth-only twin is posed by the very shader of the part it is the twin of: their depths have to
/// be the same.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Reflect)]
pub enum Output {
    /// As the base's alpha mode says.
    #[default]
    Blended,
    /// As `subtract.rs` does.
    Subtract,
    /// As `ghost::DepthOnly` does.
    DepthOnly,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(Output)]
pub struct PosedBody {
    #[storage(100, read_only, visibility(vertex))]
    frames: Handle<ShaderBuffer>,
    #[storage(101, read_only, visibility(vertex))]
    states: Handle<ShaderBuffer>,
    output: Output,
}

impl From<&PosedBody> for Output {
    fn from(body: &PosedBody) -> Output {
        body.output
    }
}

impl MaterialExtension for PosedBody {
    fn vertex_shader() -> ShaderRef {
        concat!("embedded://", env!("CARGO_PKG_NAME"), "/bodies.wesl").into()
    }

    fn fragment_shader() -> ShaderRef {
        Self::vertex_shader()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        match key.bind_group_data {
            Output::Blended => {}
            Output::Subtract => crate::subtract::set_blend(descriptor),
            Output::DepthOnly => crate::ghost::set_depth_only(descriptor),
        }
        // Not the depth-only ones, which are never cut: a shader that may discard costs the
        // occluders their early depth test. All the others have it, cut or not: a pipeline of
        // the halves' own would be built as a kart first gets wet, which would be gone until then.
        if key.bind_group_data != Output::DepthOnly
            && let Some(fragment) = &mut descriptor.fragment
        {
            fragment.shader_defs.push("BODY_CUT".into());
        }
        descriptor.vertex.buffers = vec![layout.0.get_layout(&[
            Mesh::ATTRIBUTE_UV_0.at_shader_location(2),
            Mesh::ATTRIBUTE_COLOR.at_shader_location(5),
            ATTRIBUTE_MODEL_VERTEX.at_shader_location(8),
        ])?];
        Ok(())
    }
}

pub type BodyMaterial = ExtendedMaterial<StandardMaterial, PosedBody>;

/// How one body is posed: `BodyState` of `bodies.wesl`. Zeros are the model at rest.
#[derive(Clone, Copy, Default, PartialEq)]
struct BodyState {
    /// The first vertices of the two frames to blend, and how far from the earlier to the later.
    earlier: u32,
    later: u32,
    t: f32,
    /// The frame that goes over those (`KartMotion`'s held one), and its weight.
    held: u32,
    held_weight: f32,
    burnt: bool,
}

impl BodyState {
    fn words(&self) -> [u32; 8] {
        [
            self.earlier,
            self.later,
            self.t.to_bits(),
            self.held,
            self.held_weight.to_bits(),
            self.burnt as u32,
            0,
            0,
        ]
    }
}

static CPU_BODIES: std::sync::LazyLock<Option<String>> =
    std::sync::LazyLock::new(|| std::env::var("CTR_CPU_BODIES").ok());

/// `CTR_CPU_BODIES=1`: the bodies as WebGL2 has them, to compare the two on a desktop.
fn cpu_asked() -> bool {
    CPU_BODIES.as_deref() == Some("1")
}

/// `CTR_CPU_BODIES=beside`: each kart has both bodies, the CPU's to the side of the GPU's.
pub(crate) fn cpu_beside() -> bool {
    CPU_BODIES.as_deref() == Some("beside")
}

/// How many rows the buffer of states grows by. The karts of a new race get theirs before the ones
/// they replace give theirs back (the despawns are queued), so twice a full grid fits.
const ROWS: usize = 2 * race::CAPACITY + 16;

/// The rows of the bodies there are, and what the bodies of each character share.
#[derive(Resource, Default)]
pub struct PosedBodies {
    states: Vec<BodyState>,
    free: Vec<u32>,
    changed: bool,
    /// Made with the first body: WebGL2 can't have such a buffer at all.
    buffer: Option<Handle<ShaderBuffer>>,
    /// Dropped with the last kart that uses it: its atlas is megabytes.
    shared: Vec<(usize, Option<Fade>, Weak<SharedBody>)>,
}

fn states_buffer(states: &[BodyState]) -> ShaderBuffer {
    let words: Vec<[u32; 8]> = states.iter().map(BodyState::words).collect();
    ShaderBuffer::new(words, RenderAssetUsages::RENDER_WORLD)
}

impl PosedBodies {
    /// A row at rest. [`PosedRig`] gives it back.
    fn take_row(&mut self) -> u32 {
        if self.free.is_empty() {
            let first = self.states.len();
            self.states.resize(first + ROWS, BodyState::default());
            self.free.extend((first as u32..(first + ROWS) as u32).rev());
        }
        let row = self.free.pop().expect("rows were just added");
        self.states[row as usize] = BodyState::default();
        self.changed = true;
        row
    }
}

/// Where the frames of a model's animations are in its buffer.
struct Frames {
    /// Of each animation, the first vertex of its first frame and the count of its frames as
    /// played (the in-between ones of an interpolated animation too).
    animations: Vec<(u32, u32)>,
    /// How many vertices a frame has.
    stride: u32,
}

impl Frames {
    /// The first vertex of the frame `animation_pose` gives.
    fn at(&self, (animation, frame): (u8, i16)) -> Option<u32> {
        let &(first, count) = self.animations.get(animation as usize)?;
        let last = count.checked_sub(1)?;
        Some(first + (frame.max(0) as u32).min(last) * self.stride)
    }
}

struct SharedPart {
    mesh: Handle<Mesh>,
    material: Handle<BodyMaterial>,
}

/// What all the bodies of a character have in common (the ghosts' of a [`Fade`] apart).
pub struct SharedBody {
    parts: [Option<SharedPart>; PARTS],
    /// The material of the parts' depth-only twins.
    depth: Handle<BodyMaterial>,
    frames: Frames,
    /// Around every frame: the meshes only know the one at rest.
    bounds: Aabb,
}

/// The poser of a kart whose body the GPU poses.
#[derive(Component)]
#[component(on_discard = give_back_row)]
pub struct PosedRig {
    shared: Arc<SharedBody>,
    row: u32,
}

/// A part of a body that is cut at the water line: the half over it is drawn as the kart is (over
/// the track), the one under it in the world's layer, behind the surface. Only the bodies in a
/// layer of their own have these: in the world's layer both halves together are the whole.
#[derive(Component, Clone, Copy, PartialEq)]
pub enum Side {
    /// The part itself, whole while the kart is dry.
    Over,
    /// Hidden while the kart is dry.
    Under,
}

/// By a hook, as a kart goes in many ways (its despawn, another body, the whole scene).
fn give_back_row(mut world: DeferredWorld, context: HookContext) {
    let Some(row) = world.get::<PosedRig>(context.entity).map(|rig| rig.row) else {
        return;
    };
    world.resource_mut::<PosedBodies>().free.push(row);
}

impl PosedRig {
    pub(crate) fn has(&self, mesh: &Mesh3d) -> bool {
        self.shared.parts.iter().flatten().any(|part| part.mesh == mesh.0)
    }
}

/// What it takes to spawn a body that the GPU poses.
#[derive(SystemParam)]
pub struct Bodies<'w> {
    device: Option<Res<'w, RenderDevice>>,
    posed: ResMut<'w, PosedBodies>,
    materials: ResMut<'w, Assets<BodyMaterial>>,
    buffers: ResMut<'w, Assets<ShaderBuffer>>,
}

/// A body made by [`Bodies::spawn`], for its [`twins`](Self::spawn_twins).
pub struct Spawned {
    shared: Arc<SharedBody>,
    row: u32,
}

impl Spawned {
    fn part(
        &self,
        root: Entity,
        part: &SharedPart,
        side: u32,
        layers: RenderLayers,
    ) -> impl Bundle + use<> {
        (
            Mesh3d(part.mesh.clone()),
            MeshTag::new(self.row | side),
            self.shared.bounds,
            NoAutoAabb,
            Transform::default(),
            layers,
            ChildOf(root),
        )
    }

    /// The depth-only twins of the solid parts, in `layers` (`KartBuilder::depth_twins`).
    pub fn spawn_twins(&self, root: Entity, layers: &RenderLayers, commands: &mut Commands) {
        for part in [Part::Opaque, Part::Average] {
            if let Some(part) = &self.shared.parts[part as usize] {
                commands.spawn((
                    self.part(root, part, 0, layers.clone()),
                    MeshMaterial3d(self.shared.depth.clone()),
                ));
            }
        }
    }
}

impl Bodies<'_> {
    /// The body of a kart of `kit` on `root`, in `layer`, with its [`PosedRig`]. `None` where the
    /// device has no storage buffers.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        &mut self,
        root: Entity,
        kit: &Kit,
        fade: Option<Fade>,
        vram: &Vram,
        layer: usize,
        commands: &mut Commands,
        images: &mut Assets<Image>,
        meshes: &mut Assets<Mesh>,
    ) -> Option<Spawned> {
        let limits = self.device.as_ref()?.limits();
        if bevy::render::storage_buffers_are_unsupported(&limits) || cpu_asked() {
            return None;
        }
        // (Before the buffer of the rows is made, which can't be empty.)
        let row = self.posed.take_row();
        let shared = self.shared(kit, fade, vram, images, meshes);
        let spawned = Spawned { shared, row };
        for part in spawned.shared.parts.iter().flatten() {
            let mut whole = commands.spawn((
                spawned.part(root, part, 0, RenderLayers::layer(layer)),
                MeshMaterial3d(part.material.clone()),
            ));
            if layer != 0 {
                whole.insert(Side::Over);
                commands.spawn((
                    spawned.part(root, part, UNDER, RenderLayers::layer(0)),
                    MeshMaterial3d(part.material.clone()),
                    Side::Under,
                    Visibility::Hidden,
                ));
            }
        }
        commands.entity(root).insert(PosedRig {
            shared: spawned.shared.clone(),
            row,
        });
        Some(spawned)
    }

    fn shared(
        &mut self,
        kit: &Kit,
        fade: Option<Fade>,
        vram: &Vram,
        images: &mut Assets<Image>,
        meshes: &mut Assets<Mesh>,
    ) -> Arc<SharedBody> {
        let there = (self.posed.shared.iter())
            .find(|(character, faded, _)| *character == kit.character && *faded == fade)
            .and_then(|(_, _, shared)| shared.upgrade());
        if let Some(shared) = there {
            return shared;
        }
        let shared = Arc::new(self.make(kit, fade, vram, images, meshes));
        let all = &mut self.posed.shared;
        all.retain(|(_, _, shared)| shared.strong_count() > 0);
        all.push((kit.character, fade, Arc::downgrade(&shared)));
        shared
    }

    fn make(
        &mut self,
        kit: &Kit,
        fade: Option<Fade>,
        vram: &Vram,
        images: &mut Assets<Image>,
        meshes: &mut Assets<Mesh>,
    ) -> SharedBody {
        let header = &kit.model.headers[0];
        let data = crate::kart::body_mesh(header, vram, fade);
        let base = crate::kart_material(data.atlas, images);
        let (frames, positions, vertices) = all_frames(header);
        let bounds = Aabb::enclosing(positions.iter().map(|&p| Vec3::from(p)))
            .expect("racer model has a pose");
        let frames_buffer = self
            .buffers
            .add(ShaderBuffer::new(positions, RenderAssetUsages::RENDER_WORLD));
        let posed = &mut *self.posed;
        let states = &posed.states;
        let states_buffer = posed
            .buffer
            .get_or_insert_with(|| self.buffers.add(states_buffer(states)))
            .clone();
        let mut material = |base: StandardMaterial, output| {
            self.materials.add(BodyMaterial {
                base,
                extension: PosedBody {
                    frames: frames_buffer.clone(),
                    states: states_buffer.clone(),
                    output,
                },
            })
        };
        let depth = material(
            StandardMaterial {
                alpha_mode: match fade {
                    Some(_) => crate::kart::GHOST_TWIN,
                    None => crate::kart::OCCLUDER,
                },
                ..base.clone()
            },
            Output::DepthOnly,
        );
        let mut corners = mesh::corner_vertices(header, vertices).into_iter();
        let parts = [Part::Opaque, Part::Average, Part::Add, Part::Subtract].map(|kind| {
            let corners = corners.next()?;
            let part = &data.parts[kind as usize];
            if part.indices.is_empty() {
                return None;
            }
            // (The positions are what Bevy sorts the blended parts by.)
            let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
                .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, part.positions.clone())
                .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, part.colors.clone())
                .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, part.uvs.clone())
                .with_inserted_attribute(ATTRIBUTE_MODEL_VERTEX, corners)
                .with_inserted_indices(Indices::U32(part.indices.clone()));
            // (As `spawn_layers` has them.)
            let (alpha_mode, output) = match kind {
                Part::Opaque if fade.is_none() => (AlphaMode::Mask(0.5), Output::Blended),
                Part::Opaque | Part::Average => (AlphaMode::Blend, Output::Blended),
                Part::Add => (AlphaMode::Add, Output::Blended),
                Part::Subtract => (AlphaMode::Blend, Output::Subtract),
            };
            let alpha = fade.map_or(1.0, |fade| fade.alpha);
            Some(SharedPart {
                mesh: meshes.add(mesh),
                material: material(
                    StandardMaterial {
                        alpha_mode,
                        base_color: base.base_color.with_alpha(alpha),
                        ..base.clone()
                    },
                    output,
                ),
            })
        });
        SharedBody {
            parts,
            depth,
            frames,
            bounds,
        }
    }
}

/// Every frame of a model as [`animation_pose`] gives it, in world units: where each is, the
/// vertices of all, and how many a frame has. The first frame is the one at rest, and the first
/// vertex of each is the origin (`corner_vertices`' 0).
fn all_frames(header: &ModelHeader) -> (Frames, Vec<[f32; 3]>, usize) {
    let rest = crate::kart::rest_frame(header);
    let stored = header.animations.iter().flat_map(|a| &a.frames);
    let vertices = stored
        .chain([rest])
        .map(|frame| frame.vertices.len())
        .max()
        .unwrap_or(0);
    let scale = mesh::vertex_scale(header, crate::kart::BODY_SCALE);
    let mut positions = Vec::new();
    let mut push = |frame: &loader::model::Frame| {
        positions.push([0.0; 3]);
        positions.extend((0..vertices).map(|i| {
            let p = frame.vertices.get(i).copied().unwrap_or_default();
            std::array::from_fn(|a| p[a] as f32 * scale[a])
        }));
    };
    push(rest);
    let stride = 1 + vertices as u32;
    let mut frame_count = 1;
    let mut animations = Vec::new();
    for (index, animation) in header.animations.iter().enumerate() {
        let played = match animation.frames.len() {
            count if animation.interpolated => (2 * count).saturating_sub(1),
            count => count,
        };
        animations.push((frame_count * stride, played as u32));
        for frame in 0..played {
            let pose = animation_pose(header, index as u8, frame as i16);
            push(&pose.expect("the animation has the frame"));
        }
        frame_count += played as u32;
    }
    (Frames { animations, stride }, positions, vertices)
}

/// `kart::animate` of the bodies the GPU poses.
pub fn pose(
    between: crate::between::Between,
    karts: Query<(&KartMotion, &PosedRig)>,
    mut bodies: ResMut<PosedBodies>,
) {
    let t = between.fraction();
    let bodies = &mut *bodies;
    for (motion, rig) in &karts {
        let frames = &rig.shared.frames;
        let state = &mut bodies.states[rig.row as usize];
        let mut next = BodyState {
            burnt: motion.burnt,
            ..*state
        };
        let Blend { from, to, t, held } = motion.blend(t);
        if let Some(later) = frames.at(to) {
            let held = held.and_then(|(frame, weight)| Some((frames.at(frame)?, weight)));
            let (held, held_weight) = held.unwrap_or((later, 0.0));
            next = BodyState {
                earlier: frames.at(from).unwrap_or(later),
                later,
                t,
                held,
                held_weight,
                ..next
            };
        }
        if *state != next {
            *state = next;
            bodies.changed = true;
        }
    }
}

/// `submerge::cut` of the bodies the GPU poses.
pub fn cut(
    sim: Res<crate::props::Sim>,
    karts: Query<(&KartSlot, &PosedRig)>,
    mut parts: Query<(&ChildOf, &Side, &mut MeshTag, &mut Visibility)>,
) {
    for (parent, side, mut tag, mut visibility) in &mut parts {
        let Ok((slot, rig)) = karts.get(parent.parent()) else {
            continue;
        };
        let in_water = (sim.race.karts.get(slot.0)).is_some_and(|kart| kart.driver.split_line);
        match side {
            Side::Over => {
                let side = if in_water { OVER } else { 0 };
                tag.set_if_neq(MeshTag::new(rig.row | side));
            }
            Side::Under => {
                visibility.set_if_neq(match in_water {
                    true => Visibility::Inherited,
                    false => Visibility::Hidden,
                });
            }
        }
    }
}

/// Apart from [`pose`]: a kart spawned after that ran has a row this frame too, which would show
/// the pose of whoever had it before.
fn upload(mut bodies: ResMut<PosedBodies>, mut buffers: ResMut<Assets<ShaderBuffer>>) {
    if !bodies.changed {
        return;
    }
    let Some(mut buffer) = bodies.buffer.as_ref().and_then(|b| buffers.get_mut(b)) else {
        return;
    };
    *buffer = states_buffer(&bodies.states);
    bodies.changed = false;
}

pub struct BodiesPlugin;

impl Plugin for BodiesPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "bodies.wesl");
        app.add_plugins(MaterialPlugin::<BodyMaterial>::default())
            .init_resource::<PosedBodies>()
            .add_systems(PostUpdate, upload.before(AssetEventSystems));
    }
}
