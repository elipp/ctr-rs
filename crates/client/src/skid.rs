//! The tire marks on the ground as Bevy meshes, of every kart of the race. Where the tires left
//! them is `vehicle::skid`; this lays the segments out and fades them as
//! `VehGroundSkids_Main` does.

use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::camera::visibility::NoFrustumCulling;
use bevy::mesh::{MeshVertexAttribute, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{ShaderType, VertexFormat};
use render::mesh::SCALE;
use vehicle::skid::{FULL_INTENSITY_DEPTH, fade_anchor, intensity, segments};

use crate::billboard::view_extension;
use crate::drive::Kart;
use crate::exhaust::icon_image;
use crate::kart::{KartMotion, KartSlot, takes_parts_along};
use crate::mesh_write::{quad_indices, set_quads};

/// `VEH_GROUND_SKIDS_ICON_TIREMARK`: the icon's global index.
pub const TIREMARK_ICON: i32 = 0x2f;

/// Most segments of one kind one kart draws: four tires, a segment per tick of the history.
const MAX_QUADS: usize = 32;

/// Marks farther than this from the camera on any axis are not drawn
/// (`VEH_GROUND_SKIDS_CULL_ABS_MAX`, in the GTE's quarter units).
const CULL_DISTANCE: f32 = 0x1771 as f32 / 4.0;

/// By-eye tuning of how strongly the marks blend, on top of retail's colour
/// (1.0 is the raw PS1 math; Bevy blends in linear light, so it reads lighter
/// than the original). Raise the dark gain to make the marks blacker; the light
/// marks are retail's quarter of the texel at 0.25.
const DARK_GAIN: f32 = 1.0;
const LIGHT_GAIN: f32 = 0.25;

/// Lifts the marks off the ground, in game units. The kart bounces by up to 3 units
/// (`screen_offset_y`) and the marks bounce with it, so they would dip under the ground.
const LIFT: f32 = 4.0;

/// The kart's fade anchor, which each vertex of its marks carries (in world units): the view's
/// distance to it sets how bright the marks are (`skid.wesl`).
const ATTRIBUTE_ANCHOR: MeshVertexAttribute = MeshVertexAttribute::new(
    "SkidAnchor",
    u32::from_be_bytes(*b"skid") as u64,
    VertexFormat::Float32x3,
);

/// What `skid.wesl` needs of retail's fade: the distances, and `vehicle::skid::intensity` as a
/// table, the brightness at the full-intensity depth first and then past it for each count of
/// bits of the depth.
#[derive(ShaderType, Clone, Debug)]
pub struct SkidFade {
    scale: f32,
    cull: f32,
    near: i32,
    table: [UVec4; 9],
}

impl Default for SkidFade {
    fn default() -> Self {
        let mut flat = [0u32; 36];
        flat[0] = intensity(FULL_INTENSITY_DEPTH - 1).unwrap_or(0) as u32;
        for bits in 0..=31u32 {
            let past = if bits == 0 { 0 } else { 1i32 << (bits - 1) };
            flat[bits as usize + 1] = intensity(FULL_INTENSITY_DEPTH + past).unwrap_or(0) as u32;
        }
        SkidFade {
            scale: SCALE,
            cull: CULL_DISTANCE,
            near: FULL_INTENSITY_DEPTH,
            table: std::array::from_fn(|i| UVec4::from_slice(&flat[i * 4..i * 4 + 4])),
        }
    }
}

view_extension!(
    /// The skid marks, faded by the view that draws them: the vertex buffer is position, uv, color
    /// (how many times its brightness is halved, and the gain) and the anchor.
    Skid => SkidMaterial,
    shader: "skid.wesl",
    subtract: false,
    attributes: [
        Mesh::ATTRIBUTE_POSITION => 0,
        Mesh::ATTRIBUTE_UV_0 => 2,
        Mesh::ATTRIBUTE_COLOR => 5,
        ATTRIBUTE_ANCHOR => 8,
    ],
    uniform: fade: SkidFade,
);

view_extension!(
    /// [`Skid`], blended as `subtract.rs` does.
    SkidSubtract => SkidSubtractMaterial,
    shader: "skid.wesl",
    subtract: true,
    attributes: [
        Mesh::ATTRIBUTE_POSITION => 0,
        Mesh::ATTRIBUTE_UV_0 => 2,
        Mesh::ATTRIBUTE_COLOR => 5,
        ATTRIBUTE_ANCHOR => 8,
    ],
    uniform: fade: SkidFade,
);

pub struct SkidPlugin;

impl Plugin for SkidPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "skid.wesl");
        app.add_plugins(MaterialPlugin::<SkidMaterial>::default())
            .add_plugins(MaterialPlugin::<SkidSubtractMaterial>::default());
    }
}

/// A mesh of the marks of all the karts, of one kind. (One per kind, so two draws however many
/// karts there are: the marks lie on the ground, and need no sorting among themselves.)
#[derive(Component)]
pub struct Marks {
    /// Terrain that forces marks makes light ones (the tpage's quarter-add blend), others dark.
    light: bool,
}

/// Spawns the race scene's pair of [`Marks`] meshes, with the tire mark's picture. The marks are
/// laid out by `update`.
pub fn spawn(
    parts: Res<crate::KartParts>,
    textures: Res<crate::Textures>,
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SkidMaterial>>,
    mut subtract_materials: ResMut<Assets<SkidSubtractMaterial>>,
) {
    let Some(icon) = &parts.tiremark else {
        return;
    };
    let (image, _, _) = icon_image(icon, &textures.vram);
    let image = crate::shared_image(&mut images, image);
    let base = |alpha_mode| StandardMaterial {
        base_color: Color::WHITE,
        base_color_texture: Some(image.clone()),
        unlit: true,
        cull_mode: None,
        double_sided: true,
        alpha_mode,
        // Retail sorts the marks among the track's polygons by an ordering table bias.
        depth_bias: 400.0,
        ..default()
    };
    let dark = subtract_materials.add(SkidSubtractMaterial {
        base: base(AlphaMode::Blend),
        extension: SkidSubtract::default(),
    });
    let light = materials.add(SkidMaterial {
        base: base(AlphaMode::Add),
        extension: Skid::default(),
    });
    commands.spawn((
        Marks { light: false },
        Mesh3d(new_mesh(&mut meshes)),
        MeshMaterial3d(dark),
        Transform::default(),
        NoFrustumCulling,
    ));
    commands.spawn((
        Marks { light: true },
        Mesh3d(new_mesh(&mut meshes)),
        MeshMaterial3d(light),
        Transform::default(),
        NoFrustumCulling,
    ));
}

/// An empty mesh with room for one kart's [`MAX_QUADS`] segments; `update` makes room for the
/// rest.
fn new_mesh(meshes: &mut Assets<Mesh>) -> Handle<Mesh> {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    let (positions, uvs, colors, anchors) = empty(MAX_QUADS);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_attribute(ATTRIBUTE_ANCHOR, anchors);
    mesh.insert_indices(quad_indices(MAX_QUADS));
    meshes.add(mesh)
}

/// The vertices of `quads` segments that draw nothing: positions, uvs, colours and anchors. The
/// uvs go across the mark first, then along it, as the layout's corners go.
fn empty(quads: usize) -> (Vec<[f32; 3]>, Vec<[f32; 2]>, Vec<[f32; 4]>, Vec<[f32; 3]>) {
    (
        vec![[0.0; 3]; 4 * quads],
        (0..quads)
            .flat_map(|_| [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]])
            .collect(),
        vec![[0.0; 4]; 4 * quads],
        vec![[0.0; 3]; 4 * quads],
    )
}

/// Lays the karts' mark segments out on the ground, each shown kart in its own [`MAX_QUADS`] of
/// the meshes. How bright they are is for the vertex shader: each vertex gets its age's share and
/// its kart's fade anchor, and each view fades by its own camera.
pub fn update(
    marks: Query<(&Marks, &Mesh3d)>,
    karts: Query<(&KartSlot, &KartMotion, &Visibility, Has<Kart>)>,
    practice: Res<crate::drive::Practice>,
    sim: Res<crate::props::Sim>,
    between: crate::between::Between,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    // The kart is drawn between its last two ticks; the marks' heads go with it.
    let behind = 1.0 - between.fraction();
    let point = |p: [i16; 3]| Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32);

    let running_up = practice.running_up();
    let shown: Vec<_> = karts
        .iter()
        .filter(|(_, motion, shown, ours)| {
            !takes_parts_along(motion, shown, *ours, running_up, false)
        })
        .filter_map(|(slot, ..)| sim.race.karts.get(slot.0))
        .map(|kart| {
            let d = &kart.driver;
            (point(fade_anchor(d)) * SCALE, segments(d))
        })
        .collect();

    for (kind, mesh) in &marks {
        // (Room for one kart at least: a mesh is never empty.)
        let (mut positions, uvs, mut colors, mut anchors) = empty(shown.len().max(1) * MAX_QUADS);
        let gain = if kind.light { LIGHT_GAIN } else { DARK_GAIN };
        for (k, (anchor, segments)) in shown.iter().enumerate() {
            let wanted = segments
                .iter()
                .filter(|s| s.light == kind.light)
                .take(MAX_QUADS);
            for (n, s) in wanted.enumerate() {
                let n = k * MAX_QUADS + n;
                // A segment is as bright as its newer end, fading to its older one: the brightness
                // is halved `age` times at the newer end and one less at the older (the first
                // segments of a run have the same at both). Where that is gone, so is the segment.
                // Drawn `behind` of a tick in the past, the ages are that much younger, for the
                // fade to slide between ticks instead of halving all at once on each.
                let (near, far) = (
                    (s.age as f32 - behind).max(0.0),
                    (s.age.saturating_sub(1) as f32 - behind).max(0.0),
                );
                // A strip's corners are the newer end's two, then the older end's.
                let shifts = [near, near, far, far];
                let mut corners = s.corners.map(point);
                // The kart is drawn `behind` of a tick short of the newest tick, which is where the
                // newest strip and the head ahead of it are. They slide back with it, and the
                // segment before them, which ends at that strip, stretches to follow. Retail does
                // not interpolate.
                if s.age <= 1 {
                    let tick = |age| segments.iter().find(|o| o.tire == s.tire && o.age == age);
                    if let (Some(newest), Some(older)) = (tick(0), tick(1)) {
                        let middle = |c: [[i16; 3]; 4]| (point(c[0]) + point(c[1])) / 2.0;
                        let slide = (middle(older.corners) - middle(newest.corners)) * behind;
                        for corner in &mut corners[if s.age == 0 { 0 } else { 2 }..] {
                            *corner += slide;
                        }
                    }
                }
                for (c, corner) in corners.into_iter().enumerate() {
                    positions[n * 4 + c] = ((corner + Vec3::Y * LIFT) * SCALE).to_array();
                    colors[n * 4 + c] = [shifts[c], gain, 0.0, 1.0];
                    anchors[n * 4 + c] = anchor.to_array();
                }
            }
        }
        set_quads(
            &mut meshes,
            &mesh.0,
            [
                (Mesh::ATTRIBUTE_POSITION, positions.into()),
                (Mesh::ATTRIBUTE_UV_0, uvs.into()),
                (Mesh::ATTRIBUTE_COLOR, colors.into()),
                (ATTRIBUTE_ANCHOR, anchors.into()),
            ],
        );
    }
}
