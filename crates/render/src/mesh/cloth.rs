//! A flat model (the start banner) as one picture over its faces, so that the picture can be
//! swapped for another. The model's own faces are tiled out of small textures, which no other
//! picture can stand in for.
//!
//! The picture has two halves: the top is the cloth as seen from the front (+z), the bottom as
//! seen from behind. Every face is there twice, once each way, with back faces culled: the
//! model's own picture is mirrored in the bottom half, which looks as retail's double-sided cloth
//! does, while a picture with text in it can read the right way round from both sides.

use loader::model::{Frame, ModelHeader};
use loader::texture::Blend;
use loader::vram::Vram;

use super::atlas::{Atlas, INSIDE_TEXEL};
use super::{MeshPart, SCALE};

/// The most picture texels per model unit: the cloth's texels are a few per unit at most.
const MAX_DENSITY: f32 = 8.0;

/// A flat model's faces, mapped across its picture.
pub struct ClothMesh {
    pub part: MeshPart,
    /// Front over back, each half its height.
    pub picture: Atlas,
    /// Semi-transparent texels of blended faces, which are baked opaque.
    pub semi_transparent: usize,
}

/// `header`'s faces in `frame`, which lie in a plane of constant z, as one picture of them
/// from `vram` at about their own texel density. Positions are in the mesh's space, as
/// `model_mesh` makes them.
pub fn cloth_mesh(header: &ModelHeader, frame: &Frame, vram: &Vram, inst_scale: [i16; 3]) -> ClothMesh {
    let k: [f32; 3] = std::array::from_fn(|a| {
        header.scale[a] as f32 / 4096.0 * inst_scale[a] as f32 / 4096.0 * SCALE
    });
    let triangles = header.triangles(frame);
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in triangles.iter().flat_map(|t| t.positions) {
        for a in 0..2 {
            lo[a] = lo[a].min(p[a] as f32);
            hi[a] = hi[a].max(p[a] as f32);
        }
    }
    let size = [(hi[0] - lo[0]).max(1.0), (hi[1] - lo[1]).max(1.0)];

    let cross = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let xy = |p: [i32; 3]| [p[0] as f32, p[1] as f32];
    let texture = |t: &loader::model::Triangle| {
        t.texture.checked_sub(1).and_then(|i| header.textures.get(i))
    };

    // As many picture texels per unit as the densest face has of its texture.
    let density = triangles
        .iter()
        .filter_map(|t| {
            let tex = texture(t)?;
            let uv = |i: usize| [tex.uv[i].0 as f32, tex.uv[i].1 as f32];
            let area = cross(xy(t.positions[0]), xy(t.positions[1]), xy(t.positions[2])).abs();
            let texels = cross(uv(0), uv(1), uv(2)).abs();
            (area > 0.0).then(|| (texels / area).sqrt())
        })
        .fold(1.0f32, f32::max)
        .ceil()
        .min(MAX_DENSITY);
    let (w, h) = (
        (size[0] * density).round() as usize,
        (size[1] * density).round() as usize,
    );

    let mut rgba = vec![0u8; w * h * 2 * 4];
    let mut semi_transparent = 0;
    for t in &triangles {
        let p = t.positions.map(xy);
        let area = cross(p[0], p[1], p[2]);
        if area == 0.0 {
            continue;
        }
        let tex = texture(t);
        let blended = tex.is_some_and(|t| t.blend() != Blend::Opaque);
        let (ymin, ymax) = p.iter().fold((f32::MAX, f32::MIN), |(a, b), q| (a.min(q[1]), b.max(q[1])));
        let (xmin, xmax) = p.iter().fold((f32::MAX, f32::MIN), |(a, b), q| (a.min(q[0]), b.max(q[0])));
        let rows = ((hi[1] - ymax) * density).floor().max(0.0) as usize
            ..(((hi[1] - ymin) * density).ceil() as usize).min(h);
        let columns = ((xmin - lo[0]) * density).floor().max(0.0) as usize
            ..(((xmax - lo[0]) * density).ceil() as usize).min(w);
        for row in rows {
            for column in columns.clone() {
                // Row 0 is the top (+y).
                let c = [
                    lo[0] + (column as f32 + 0.5) / density,
                    hi[1] - (row as f32 + 0.5) / density,
                ];
                let b = [cross(p[1], p[2], c) / area, cross(p[2], p[0], c) / area, cross(p[0], p[1], c) / area];
                if b.iter().any(|&b| b < 0.0) {
                    continue;
                }
                let texel = match tex {
                    Some(tex) => {
                        let at = |a: usize| {
                            (0..3)
                                .map(|i| b[i] * [tex.uv[i].0, tex.uv[i].1][a] as f32)
                                .sum::<f32>()
                                + INSIDE_TEXEL
                        };
                        let (u, v) = (at(0).floor(), at(1).floor());
                        if !(0.0..256.0).contains(&u) || !(0.0..256.0).contains(&v) {
                            continue;
                        }
                        let Ok(Some((c, stp))) = vram.texel_stp(tex, u as u8, v as u8) else {
                            continue;
                        };
                        semi_transparent += (blended && stp) as usize;
                        c
                    }
                    None => {
                        let c = t.colors[0];
                        [c as u8, (c >> 8) as u8, (c >> 16) as u8, 0xff]
                    }
                };
                rgba[(row * w + column) * 4..][..4].copy_from_slice(&texel);
                // Seen from behind, the same texel is mirrored.
                rgba[((h + row) * w + (w - 1 - column)) * 4..][..4].copy_from_slice(&texel);
            }
        }
    }

    let mut part = MeshPart::default();
    for t in &triangles {
        let p = t.positions.map(xy);
        let area = cross(p[0], p[1], p[2]);
        if area == 0.0 {
            continue;
        }
        // Counter-clockwise from +z is the front.
        let front = if area > 0.0 { [0, 1, 2] } else { [0, 2, 1] };
        let back = [front[0], front[2], front[1]];
        for (order, behind) in [(front, false), (back, true)] {
            let base = part.positions.len() as u32;
            for i in order {
                let q = t.positions[i];
                part.positions.push([q[0] as f32 * k[0], q[1] as f32 * k[1], q[2] as f32 * k[2]]);
                part.colors.push([1.0; 4]);
                let across = (q[0] as f32 - lo[0]) / size[0];
                let down = (hi[1] - q[1] as f32) / size[1] / 2.0;
                part.uvs.push(if behind {
                    [1.0 - across, 0.5 + down]
                } else {
                    [across, down]
                });
            }
            part.indices.extend([base, base + 1, base + 2]);
        }
    }

    ClothMesh {
        part,
        picture: Atlas {
            width: w,
            height: h * 2,
            rgba,
        },
        semi_transparent,
    }
}
