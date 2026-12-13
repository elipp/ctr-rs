//! The sky: the dome (`DrawSky_Full`) and what is behind it, the clear colors (`CAM_ClearScreen`)
//! and the glow bands (`CAM_SkyboxGlow`).
//!
//! Retail links all three into the farthest slot of the ordering table, which draws them before
//! everything else and in the reverse of their linking: the clear colors, the glow over them, the
//! dome over the glow. Here they are drawn in each view's own pass, by one entity each for all the
//! views: the dome (`sky.wesl`) around the eye of the view that draws it, with the view's rotation
//! only, just in front of the far plane; the backdrop (`backdrop.wesl`), the clear colors and the
//! glow, over the whole view on the far plane itself, so it shows only where nothing else drew,
//! the dome included. Retail only draws the 4 of 8 dome segments nearest the heading; all 8 are
//! drawn here.
//!
//! Retail's split screen draws the glow in place of the dome (where the level has one); we draw
//! every view as the 1P one, with the dome, and the glow only where the level enables it.

use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::ecs::system::SystemParam;
use bevy::mesh::{Indices, MeshVertexAttribute, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
    MaterialPipeline, MaterialPipelineKey,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError, VertexFormat,
};
use bevy::shader::ShaderRef;
use loader::lev::{Level, Skybox};
use render::mesh::to_world;

/// Where a dome face is in retail's order of drawing them, from 0 (first) to under 1 (last).
/// One depth for all of them would leave overlapping faces to the rounding of their depths.
const ATTRIBUTE_SKY_LAYER: MeshVertexAttribute =
    MeshVertexAttribute::new("SkyLayer", u32::from_be_bytes(*b"skyl") as u64, VertexFormat::Float32);

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct Sky {}

impl MaterialExtension for Sky {
    fn vertex_shader() -> ShaderRef {
        concat!("embedded://", env!("CARGO_PKG_NAME"), "/sky.wesl").into()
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
        mesh_layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let buffer = mesh_layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_COLOR.at_shader_location(5),
            ATTRIBUTE_SKY_LAYER.at_shader_location(8),
        ])?;
        descriptor.vertex.buffers = vec![buffer];
        Ok(())
    }
}

pub type SkyMaterial = ExtendedMaterial<StandardMaterial, Sky>;

/// `Backdrop` of `backdrop.wesl`. Colors are the framebuffer's bytes over 255: the glow is mixed
/// in those, as the GPU's gouraud did, and the shader makes them linear after.
#[derive(ShaderType, Debug, Clone, Default)]
struct BackdropUniform {
    top: Vec4,
    bottom: Vec4,
    rows: [Vec4; 3],
    color_from: [Vec4; 3],
    color_to: [Vec4; 3],
}

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone, Default)]
pub struct BackdropMaterial {
    #[uniform(0)]
    backdrop: BackdropUniform,
}

impl Material for BackdropMaterial {
    fn vertex_shader() -> ShaderRef {
        concat!("embedded://", env!("CARGO_PKG_NAME"), "/backdrop.wesl").into()
    }

    fn fragment_shader() -> ShaderRef {
        concat!("embedded://", env!("CARGO_PKG_NAME"), "/backdrop.wesl").into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        mesh_layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // At depth 0 it passes the `GreaterEqual` test only where nothing drew, in any order.
        if let Some(depth) = &mut descriptor.depth_stencil {
            depth.depth_write_enabled = Some(false);
        }
        descriptor.primitive.cull_mode = None;
        let buffer = mesh_layout
            .0
            .get_layout(&[Mesh::ATTRIBUTE_POSITION.at_shader_location(0)])?;
        descriptor.vertex.buffers = vec![buffer];
        Ok(())
    }
}

pub struct SkyPlugin;

impl Plugin for SkyPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "sky.wesl");
        embedded_asset!(app, "backdrop.wesl");
        app.add_plugins(MaterialPlugin::<SkyMaterial>::default())
            .add_plugins(MaterialPlugin::<BackdropMaterial>::default());
    }
}

#[derive(SystemParam)]
pub struct SkyAssets<'w> {
    domes: ResMut<'w, Assets<SkyMaterial>>,
    backdrops: ResMut<'w, Assets<BackdropMaterial>>,
}

/// Spawns the level's sky, in `layers`.
pub fn spawn(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    assets: &mut SkyAssets,
    level: &Level,
    layers: RenderLayers,
    parent: Option<Entity>,
) {
    let mut entities = vec![spawn_backdrop(commands, meshes, assets, level, layers.clone())];
    if let Some(sky) = &level.skybox {
        entities.extend(spawn_dome(commands, meshes, assets, sky, layers));
    }
    if let Some(parent) = parent {
        for entity in entities {
            commands.entity(entity).insert(ChildOf(parent));
        }
    }
}

fn spawn_backdrop(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    assets: &mut SkyAssets,
    level: &Level,
    layers: RenderLayers,
) -> Entity {
    let color = |c: Option<[u8; 3]>| {
        let [r, g, b] = c.unwrap_or_default();
        Vec4::new(r as f32, g as f32, b as f32, 255.0) / 255.0
    };
    let mut backdrop = BackdropUniform {
        // Retail does not clear where a color is off; black is what a plain clear shows.
        top: color(level.clear_colors[0]),
        bottom: color(level.clear_colors[1]),
        ..default()
    };
    if level.config_flags & 1 != 0 {
        for (i, band) in level.glow.iter().enumerate() {
            backdrop.rows[i] = Vec4::new(band.from as f32, band.to as f32, 0.0, 0.0);
            backdrop.color_from[i] = color(Some(band.color_from));
            backdrop.color_to[i] = color(Some(band.color_to));
        }
    }
    // One triangle over all of clip space.
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        vec![[-1.0, -1.0, 0.0], [3.0, -1.0, 0.0], [-1.0, 3.0, 0.0]],
    );
    commands
        .spawn((
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(assets.backdrops.add(BackdropMaterial { backdrop })),
            NoFrustumCulling,
            layers,
        ))
        .id()
}

fn spawn_dome(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    assets: &mut SkyAssets,
    sky: &Skybox,
    layers: RenderLayers,
) -> Option<Entity> {
    // Retail's order of drawing them: the farthest slot of the ordering table first, and in a
    // slot the face linked last first (a link goes to the slot's head). Each face is a step
    // nearer than the one before (`ATTRIBUTE_SKY_LAYER`), so the depth test keeps that order.
    let mut faces: Vec<_> = sky.segments.iter().flatten().collect();
    faces.reverse();
    faces.sort_by_key(|face| std::cmp::Reverse(face.ot_offset));
    let count = faces.len() as f32;
    let mut positions = Vec::new();
    let mut colors = Vec::new();
    let mut layer = Vec::new();
    for (rank, face) in faces.into_iter().enumerate() {
        for &i in &face.vertices {
            layer.push(rank as f32 / count);
            let v = sky.vertices[i as usize];
            positions.push(to_world(v.pos));
            // Bytes of the framebuffer, like the clear color; the attribute is linear.
            let [r, g, b, _] = Color::srgb_u8(v.color[0], v.color[1], v.color[2])
                .to_linear()
                .to_f32_array();
            colors.push([r, g, b, 1.0]);
        }
    }
    if positions.is_empty() {
        return None;
    }
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    let indices = (0..positions.len() as u32).collect();
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_attribute(ATTRIBUTE_SKY_LAYER, layer);
    mesh.insert_indices(Indices::U32(indices));
    let dome = commands.spawn((
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(assets.domes.add(SkyMaterial {
            base: StandardMaterial {
                base_color: Color::WHITE,
                unlit: true,
                // The game does not cull it: no NCLIP in `DrawSky_Piece`.
                cull_mode: None,
                double_sided: true,
                ..default()
            },
            extension: Sky {},
        })),
        // Its bounds are around the origin, the views it is around are anywhere.
        NoFrustumCulling,
        layers,
    ));
    Some(dome.id())
}
