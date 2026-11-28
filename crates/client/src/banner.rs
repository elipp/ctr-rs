//! The start banner: the look of retail's waving `startbanner` (`RB_Banner_*`). Every frame, not
//! every tick, each vertex is moved and lit by its place along the cloth.
//!
//! The wave is retail's in shape, but smooth in time: two cycles of a sine over the cloth's 256
//! units, one cycle every 32 ticks. Retail takes each corner's colour from the same sine, a little
//! behind the height, so the light goes with the folds. The outer quarters wave less, toward
//! nothing at the ends.

use std::f32::consts::TAU;

use bevy::mesh::VertexAttributeValues;
use bevy::prelude::*;
use loader::model::{Frame, ModelHeader};
use render::mesh::{self, MeshPart, PARTS, SCALE};

use crate::GameTick;

/// Where the cloth is flat, in model units past the frame's origin: the wave is around `0x80`.
const REST: i32 = 0x80;

/// The wave's height (in model units) and the ticks one cycle of it takes.
const AMPLITUDE: f32 = 64.0;
const CYCLE_TICKS: f32 = 32.0;

/// How far the light is ahead of the height along the cloth, in model units.
const LIGHT_LEAD: f32 = 40.0;

/// How much the light changes: 1 ± this (before the gamma of the vertex colours).
const LIGHT_SWING: f32 = 0.5;

/// A banner's meshes, and each of their vertices' place along the cloth (model units, 0 to 255).
#[derive(Component)]
pub struct Cloth {
    parts: Vec<(Handle<Mesh>, Vec<f32>)>,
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

/// `frame` with the cloth flat, where the wave goes around.
pub fn flat(frame: &Frame) -> Frame {
    let mut flat = frame.clone();
    for v in &mut flat.vertices {
        v[2] = frame.origin[2] as i32 + REST;
    }
    flat
}

impl Cloth {
    /// The cloth of `parts` (the model's, flat), spawned as `handles`.
    pub fn new(
        header: &ModelHeader,
        frame: &Frame,
        inst_scale: [i16; 3],
        parts: &[MeshPart; PARTS],
        handles: &[Option<Handle<Mesh>>; PARTS],
    ) -> Cloth {
        let k = units(header, inst_scale);
        let origin = frame.origin[0] as f32;
        Cloth {
            parts: parts
                .iter()
                .zip(handles)
                .filter_map(|(part, handle)| {
                    let along = part.positions.iter().map(|p| p[0] / k[0] - origin).collect();
                    Some((handle.clone()?, along))
                })
                .collect(),
            flat: (frame.origin[2] as i32 + REST) as f32 * k[2],
            unit: k[2],
        }
    }
}

/// Waves the banners every frame, between the ticks as well.
pub fn wave_cloths(
    tick: Option<Res<GameTick>>,
    fixed: Res<Time<Fixed>>,
    cloths: Query<&Cloth>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Some(tick) = tick else { return };
    let ticks = tick.0 as f32 + fixed.overstep_fraction();
    for cloth in &cloths {
        for (handle, along) in &cloth.parts {
            let Some(mut m) = meshes.get_mut(handle) else {
                continue;
            };
            let mut colors = Vec::with_capacity(along.len());
            if let Some(VertexAttributeValues::Float32x3(positions)) =
                m.attribute_mut(Mesh::ATTRIBUTE_POSITION)
            {
                for (p, &along) in positions.iter_mut().zip(along) {
                    let (height, light) = wave(along, ticks);
                    p[2] = cloth.flat + height * cloth.unit;
                    colors.push([light, light, light, 1.0]);
                }
            }
            m.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
        }
    }
}
