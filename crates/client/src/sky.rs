//! The sky dome (`DrawSky_Full`): gouraud triangles around the camera.
//!
//! Retail projects it with the view's rotation only and links it into the farthest slot of the
//! ordering table, so it is always behind everything and never gets closer. Here `sky.wesl` does
//! the same in each view's own pass: the vertices are put around the eye of the view that draws
//! them, and on the far plane. So one entity serves every view and camera, with no camera of its
//! own. Retail only draws the 4 of 8 segments nearest the heading; all 8 are drawn here.
//!
//! The hole at the top of the dome shows the level's top clear color (`CAM_ClearScreen` draws it
//! behind everything), which the cameras clear with ([`clear_color`]); a level without one shows
//! black, as the game's plain screen clear does.
//!
//! Not done: the glow gradients (`CAM_SkyboxGlow`, `Level::glowGradient`), and the clear colors'
//! split between top and bottom that follows the camera pitch; the top color fills it all.

use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;
use loader::lev::Skybox;
use render::mesh::to_world;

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
        // At depth 0 it passes the `GreaterEqual` test only where nothing was drawn, in any order.
        if let Some(depth) = &mut descriptor.depth_stencil {
            depth.depth_write_enabled = Some(false);
        }
        let buffer = mesh_layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_COLOR.at_shader_location(5),
        ])?;
        descriptor.vertex.buffers = vec![buffer];
        Ok(())
    }
}

pub type SkyMaterial = ExtendedMaterial<StandardMaterial, Sky>;

pub struct SkyPlugin;

impl Plugin for SkyPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "sky.wesl");
        app.add_plugins(MaterialPlugin::<SkyMaterial>::default());
    }
}

/// What a camera that sees the dome clears with: what shows through its hole.
pub fn clear_color(clear: Option<[u8; 3]>) -> ClearColorConfig {
    let [r, g, b] = clear.unwrap_or_default();
    ClearColorConfig::Custom(Color::srgb_u8(r, g, b))
}

/// Spawns the sky mesh, in `layers`. False if it has nothing to draw.
pub fn spawn_dome(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<SkyMaterial>,
    sky: &Skybox,
    layers: RenderLayers,
    parent: Option<Entity>,
) -> bool {
    let mut positions = Vec::new();
    let mut colors = Vec::new();
    for tri in sky.segments.iter().flatten() {
        for &i in tri {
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
        return false;
    }
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    let indices = (0..positions.len() as u32).collect();
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32(indices));
    let mut dome = commands.spawn((
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(materials.add(SkyMaterial {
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
    if let Some(parent) = parent {
        dome.insert(ChildOf(parent));
    }
    true
}
