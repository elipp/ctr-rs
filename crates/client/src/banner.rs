//! The start banner: the look of retail's waving `startbanner` (`RB_Banner_*`), drawn our own
//! way. The model's faces, laid flat, are baked into one picture once, and a strip of columns
//! across the cloth carries it, waved and lit per frame from a table of the columns, and drawn
//! from both sides.
//!
//! The wave is retail's in shape, but smooth in time and along the cloth: two cycles of a sine
//! over the cloth's 256 units, one cycle every 32 ticks. Retail takes each corner's colour from
//! the same sine, a little behind the height, so the light goes with the folds; the texels are
//! drawn as they are, and the light alone shades them. The outer quarters wave less, toward
//! nothing at the ends.

use std::f32::consts::TAU;

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use loader::model::{Frame, ModelHeader};
use loader::vram::Vram;
use render::mesh::{self, Part, SCALE};

use crate::GameTick;

/// Where the cloth is flat, in model units past the frame's origin (`0x80` is no wave).
const REST: i32 = 0x80;

/// The wave's height (in model units) and the ticks one cycle of it takes.
const AMPLITUDE: f32 = 64.0;
const CYCLE_TICKS: f32 = 32.0;

/// How far the light is ahead of the height along the cloth, in model units.
const LIGHT_LEAD: f32 = 40.0;

/// How much the light changes: 1 ± this (before the gamma of the vertex colours).
const LIGHT_SWING: f32 = 0.5;

/// The largest side of the baked picture.
const MAX_BAKE: f32 = 2048.0;

/// Picture pixels to a texel of the model's texture, so that no texel loses a row or a column.
const OVERSAMPLE: f32 = 2.0;

/// A banner's strip: its columns, left to right, two corners each (top, bottom).
#[derive(Component)]
pub struct Cloth {
    /// Each column's place along the cloth, in model units (0 to 255).
    along: Vec<f32>,
    /// Where the flat cloth is across, and the size of a model unit there (both in the mesh's
    /// space).
    flat: f32,
    unit: f32,
}

/// The size of a model unit in the mesh's space, per axis (as `render::mesh` scales it).
fn units(header: &ModelHeader, inst_scale: [i16; 3]) -> [f32; 3] {
    std::array::from_fn(|a| header.scale[a] as f32 / 4096.0 * inst_scale[a] as f32 / 4096.0 * SCALE)
}

/// How far the cloth sticks out at `along` (model units) after `ticks`, and its light there.
fn wave(along: f32, ticks: f32) -> (f32, f32) {
    let angle = |at: f32| TAU * (at / 4.0 + ticks) / CYCLE_TICKS;
    let taper = (along / 64.0).min((256.0 - along) / 64.0).clamp(0.0, 1.0);
    let height = AMPLITUDE * angle(along + LIGHT_LEAD).sin() * taper;
    let light = mesh::vertex_channel(1.0 + LIGHT_SWING * angle(along).sin());
    (height, light)
}

/// Builds the banner of `header` (its pose `frame`) and spawns it at `transform`. None if the
/// model has no faces to bake.
#[allow(clippy::too_many_arguments)]
pub fn spawn(
    header: &ModelHeader,
    frame: &Frame,
    vram: &Vram,
    inst_scale: [i16; 3],
    transform: Transform,
    commands: &mut Commands,
    images: &mut Assets<Image>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) -> Option<Entity> {
    let mut flat = frame.clone();
    for v in &mut flat.vertices {
        v[2] = frame.origin[2] as i32 + REST;
    }
    let along: Vec<i32> = flat
        .vertices
        .iter()
        .map(|v| v[0] - frame.origin[0] as i32)
        .collect();
    let (first, last) = (*along.iter().min()?, *along.iter().max()?);

    let made = mesh::model_mesh(header, &flat, vram, inst_scale);
    let bake = Bake::new(&made, &flat_corners(&made))?;
    let k = units(header, inst_scale);

    let x_of = |a: i32| (frame.origin[0] as i32 + a) as f32 * k[0];
    let along: Vec<f32> = (first..=last).map(|a| a as f32).collect();
    let mut positions = Vec::with_capacity(along.len() * 2);
    let mut uvs = Vec::with_capacity(along.len() * 2);
    for &a in &along {
        let x = x_of(a as i32);
        for y in [bake.high[1], bake.low[1]] {
            positions.push([x, y, 0.0]);
            uvs.push(bake.uv([x, y]));
        }
    }
    let mut indices = Vec::with_capacity((along.len() - 1) * 6);
    for c in 0..along.len() as u32 - 1 {
        let [t0, b0, t1, b1] = [c * 2, c * 2 + 1, c * 2 + 2, c * 2 + 3];
        indices.extend([t0, b0, t1, t1, b0, b1]);
    }
    let cloth = Cloth {
        along,
        flat: (frame.origin[2] as i32 + REST) as f32 * k[2],
        unit: k[2],
    };
    let mut colors = Vec::with_capacity(positions.len());
    for (pair, (z, light)) in positions.chunks_mut(2).zip(cloth.pose(0.0)) {
        pair.iter_mut().for_each(|p| p[2] = z);
        colors.extend([[light, light, light, 1.0]; 2]);
    }
    let mut m = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    m.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    m.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    m.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    m.insert_indices(Indices::U32(indices));

    let material = StandardMaterial {
        base_color_texture: Some(images.add(bake.image)),
        unlit: true,
        double_sided: true,
        cull_mode: None,
        alpha_mode: AlphaMode::Mask(0.5),
        ..default()
    };
    Some(
        commands
            .spawn((
                cloth,
                Mesh3d(meshes.add(m)),
                MeshMaterial3d(materials.add(material)),
                transform,
            ))
            .id(),
    )
}

impl Cloth {
    /// Each column's place across (z, in the mesh's space) and its light after `ticks`.
    fn pose(&self, ticks: f32) -> impl Iterator<Item = (f32, f32)> {
        self.along.iter().map(move |&along| {
            let (height, light) = wave(along, ticks);
            (self.flat + height * self.unit, light)
        })
    }
}

/// Waves the banners every frame, between the ticks as well.
pub fn wave_cloths(
    tick: Option<Res<GameTick>>,
    fixed: Res<Time<Fixed>>,
    cloths: Query<(&Cloth, &Mesh3d)>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Some(tick) = tick else { return };
    let ticks = tick.0 as f32 + fixed.overstep_fraction();
    for (cloth, handle) in &cloths {
        let Some(mut m) = meshes.get_mut(&handle.0) else {
            continue;
        };
        let mut colors = Vec::with_capacity(cloth.along.len() * 2);
        if let Some(VertexAttributeValues::Float32x3(positions)) =
            m.attribute_mut(Mesh::ATTRIBUTE_POSITION)
        {
            for (pair, (z, light)) in positions.chunks_mut(2).zip(cloth.pose(ticks)) {
                pair.iter_mut().for_each(|p| p[2] = z);
                colors.extend([[light, light, light, 1.0]; 2]);
            }
        }
        m.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    }
}

/// The corners of every part of `made` in the plane of the flat cloth.
fn flat_corners(made: &mesh::ModelMesh) -> Vec<[f32; 2]> {
    made.parts
        .iter()
        .flat_map(|p| p.positions.iter().map(|p| [p[0], p[1]]))
        .collect()
}

/// The model's faces drawn flat into one picture, over the rectangle `low`..`high` of the plane
/// of the cloth.
struct Bake {
    image: Image,
    low: [f32; 2],
    high: [f32; 2],
}

impl Bake {
    /// Draws the parts of `made` in their order (each part's faces in theirs: a later face covers
    /// an earlier one), blended as their parts are, over the rectangle around `corners`.
    fn new(made: &mesh::ModelMesh, corners: &[[f32; 2]]) -> Option<Bake> {
        let low = corners
            .iter()
            .copied()
            .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1])])?;
        let high = corners
            .iter()
            .copied()
            .reduce(|a, b| [a[0].max(b[0]), a[1].max(b[1])])?;
        let size = [high[0] - low[0], high[1] - low[1]];
        if size[0] <= 0.0 || size[1] <= 0.0 {
            return None;
        }

        let atlas = &made.atlas;
        let texel = |uv: [f32; 2]| {
            let x = ((uv[0] * atlas.width as f32) as usize).min(atlas.width - 1);
            let y = ((uv[1] * atlas.height as f32) as usize).min(atlas.height - 1);
            let at = (y * atlas.width + x) * 4;
            <[u8; 4]>::try_from(&atlas.rgba[at..at + 4]).unwrap()
        };

        // As fine as the finest texture on the cloth.
        let mut texels_per_unit: f32 = 0.0;
        for part in &made.parts {
            for tri in part.indices.as_chunks::<3>().0 {
                let p = tri.map(|i| part.positions[i as usize]);
                let t = tri.map(|i| {
                    let uv = part.uvs[i as usize];
                    [uv[0] * atlas.width as f32, uv[1] * atlas.height as f32]
                });
                let area = cross2([p[0][0], p[0][1]], [p[1][0], p[1][1]], [p[2][0], p[2][1]]);
                if area.abs() > f32::EPSILON {
                    let texels = cross2(t[0], t[1], t[2]).abs();
                    texels_per_unit = texels_per_unit.max((texels / area.abs()).sqrt());
                }
            }
        }
        let mut scale = (texels_per_unit * OVERSAMPLE).max(256.0 / size[0].max(size[1]));
        scale = scale.min(MAX_BAKE / size[0].max(size[1]));
        let w = (size[0] * scale).ceil().max(1.0) as usize;
        let h = (size[1] * scale).ceil().max(1.0) as usize;
        let high = [low[0] + w as f32 / scale, low[1] + h as f32 / scale];

        let mut rgba = vec![0u8; w * h * 4];
        for (i, part) in made.parts.iter().enumerate() {
            for tri in part.indices.as_chunks::<3>().0 {
                let p = tri.map(|i| {
                    let p = part.positions[i as usize];
                    [(p[0] - low[0]) * scale, (p[1] - low[1]) * scale]
                });
                let uv = tri.map(|i| part.uvs[i as usize]);
                let area = cross2(p[0], p[1], p[2]);
                if area.abs() <= f32::EPSILON {
                    continue;
                }
                let x0 = p.iter().map(|p| p[0]).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
                let y0 = p.iter().map(|p| p[1]).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
                let x1 = (p.iter().map(|p| p[0]).fold(f32::MIN, f32::max).ceil() as usize).min(w);
                let y1 = (p.iter().map(|p| p[1]).fold(f32::MIN, f32::max).ceil() as usize).min(h);
                for y in y0..y1 {
                    for x in x0..x1 {
                        let c = [x as f32 + 0.5, y as f32 + 0.5];
                        let b = [
                            cross2(p[1], p[2], c) / area,
                            cross2(p[2], p[0], c) / area,
                            cross2(p[0], p[1], c) / area,
                        ];
                        // (A little over the edges: faces that share one leave no seam.)
                        if b.iter().any(|&b| b < -1e-4) {
                            continue;
                        }
                        let at = [0, 1].map(|a| b[0] * uv[0][a] + b[1] * uv[1][a] + b[2] * uv[2][a]);
                        let src = texel(at);
                        let n = y * w + x;
                        let dst = &mut rgba[n * 4..n * 4 + 4];
                        let blend = |dst: &mut [u8], f: &dyn Fn(f32, f32) -> f32| {
                            let a = src[3] as f32 / 255.0;
                            for ch in 0..3 {
                                let v = f(dst[ch] as f32, src[ch] as f32 * a);
                                dst[ch] = v.round().clamp(0.0, 255.0) as u8;
                            }
                            dst[3] = dst[3].max(src[3]);
                        };
                        match i {
                            i if i == Part::Opaque as usize => {
                                if src[3] >= 128 {
                                    dst.copy_from_slice(&[src[0], src[1], src[2], 255]);
                                }
                            }
                            i if i == Part::Average as usize => {
                                let a = src[3] as f32 / 255.0;
                                blend(dst, &|d, s| d * (1.0 - a) + s)
                            }
                            i if i == Part::Add as usize => blend(dst, &|d, s| d + s),
                            _ => blend(dst, &|d, s| d - s),
                        }
                    }
                }
            }
        }

        debug!("start banner: baked {w}x{h} ({scale:.1} px a unit)");

        let mut image = Image::new(
            Extent3d {
                width: w as u32,
                height: h as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            rgba,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.sampler = ImageSampler::nearest();
        Some(Bake { image, low, high })
    }

    /// Where a point of the plane is in the picture.
    fn uv(&self, p: [f32; 2]) -> [f32; 2] {
        [0, 1].map(|a| (p[a] - self.low[a]) / (self.high[a] - self.low[a]))
    }
}

/// Twice the signed area of `a b c`.
fn cross2(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}
