//! The karts' ground shadows as one Bevy entity; the geometry is `render::shadow`
//! and whether a kart has one is `vehicle::shadow`.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::image::ImageSampler;
use bevy::mesh::PrimitiveTopology;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use render::shadow::{GAIN, QUADS, shadow_atlas, shadow_quads};

use crate::drive::Kart;
use crate::kart::{KartMotion, KartSlot, takes_parts_along};
use crate::mesh_write::{quad_indices, set_quads};
use crate::subtract::{self, SubtractMaterial};

/// The mesh of the shadows of all the karts, four quads each, rewritten each frame. (One mesh,
/// so one draw however many karts there are: the shadows lie on the ground, and need no sorting
/// among themselves.)
#[derive(Component)]
pub struct Shadow {
    uvs: [[[f32; 2]; 4]; 2],
}

/// Spawns the race scene's [`Shadow`], which `update` fills.
pub fn spawn(
    parts: Res<crate::KartParts>,
    textures: Res<crate::Textures>,
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SubtractMaterial>>,
) {
    let Some(icons) = &parts.shadow else {
        return;
    };
    let (atlas, uvs) = shadow_atlas([&icons[0], &icons[1]], &textures.vram);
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
    image.sampler = ImageSampler::nearest();

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 4 * QUADS]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]; 4 * QUADS]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[GAIN, GAIN, GAIN, 1.0]; 4 * QUADS]);
    mesh.insert_indices(quad_indices(QUADS));
    commands.spawn((
        Shadow { uvs },
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(materials.add(SubtractMaterial {
            base: StandardMaterial {
                base_color: Color::WHITE,
                base_color_texture: Some(crate::shared_image(&mut images, image)),
                unlit: true,
                cull_mode: None,
                double_sided: true,
                alpha_mode: AlphaMode::Blend,
                ..default()
            },
            extension: subtract::Subtract {},
        })),
        Transform::default(),
        Visibility::Hidden,
        NoFrustumCulling,
    ));
}

/// Poses the shadows of the karts between the last two ticks, and hides the mesh when no kart
/// has one.
pub fn update(
    mut shadows: Query<(&Shadow, &Mesh3d, &mut Visibility)>,
    karts: Query<(&KartMotion, &Visibility, Has<Kart>), (With<KartSlot>, Without<Shadow>)>,
    practice: Res<crate::drive::Practice>,
    between: crate::between::Between,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Ok((shadow, mesh, mut visibility)) = shadows.single_mut() else {
        return;
    };
    let t = between.fraction();
    let running_up = practice.running_up();
    let mut positions = Vec::new();
    let mut uvs = Vec::new();
    let mut colors = Vec::new();
    for (motion, shown, ours) in &karts {
        if takes_parts_along(motion, shown, ours, running_up, false) {
            continue;
        }
        let Some((center, axes, height)) = motion.shadow(t) else {
            continue;
        };
        for quad in shadow_quads(center, axes, height) {
            positions.extend(quad.corners.map(|c| c.to_array()));
            uvs.extend(shadow.uvs[quad.icon]);
        }
    }
    if positions.is_empty() {
        *visibility = Visibility::Hidden;
        return;
    }
    *visibility = Visibility::Inherited;
    // The primitive's colour scales the texels that are subtracted.
    colors.resize(positions.len(), [GAIN, GAIN, GAIN, 1.0]);
    set_quads(
        &mut meshes,
        &mesh.0,
        [
            (Mesh::ATTRIBUTE_POSITION, positions.into()),
            (Mesh::ATTRIBUTE_UV_0, uvs.into()),
            (Mesh::ATTRIBUTE_COLOR, colors.into()),
        ],
    );
}
