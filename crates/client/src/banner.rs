//! The start banner: the look of retail's waving `startbanner` (`RB_Banner_*`). Every frame, not
//! every tick, each vertex is moved and lit by its place along the cloth, by the GPU
//! (`banner.wesl`): the mesh stays flat, and the material has how far into its cycle the wave is.
//!
//! The wave is retail's in shape, but smooth in time: two cycles of a sine over the cloth's 256
//! units, one cycle every 32 ticks. Retail takes each corner's colour from the same sine, a little
//! behind the height, so the light goes with the folds. The outer quarters wave less, toward
//! nothing at the ends.
//!
//! It is drawn as one picture across the cloth (`render::mesh::cloth_mesh`), not the model's
//! tiles, so that free drive can hang a copy of it with an announcement on it ([`announce`]),
//! which waves slower.

use ab_glyph::{Font as _, FontRef, PxScale, ScaleFont as _, point};
use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::camera::visibility::NoFrustumCulling;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Face, ShaderType};
use loader::level::LevelId;
use loader::model::{Frame, ModelHeader};
use loader::vram::Vram;
use render::font::{Font, FontAtlas, Gradient};
use render::mesh::{self, Atlas, SCALE};

use crate::GameTick;
use crate::billboard::view_extension;
use crate::font::{BOLD_TTF, Fonts};

/// Where the cloth is flat, in model units past the frame's origin: the wave is around `0x80`.
const REST: i32 = 0x80;

/// The wave's height (in model units) and the ticks one cycle of it takes.
const AMPLITUDE: f32 = 64.0;
const CYCLE_TICKS: f32 = 32.0;

/// How far the light is ahead of the height along the cloth, in model units.
const LIGHT_LEAD: f32 = 40.0;

/// How much the light changes: 1 ± this (before the gamma of the vertex colours).
const LIGHT_SWING: f32 = 0.5;

/// Where the free-drive announcement hangs, from the banner: ahead of it (away from the grid) and
/// below, in its own widths and heights, so that the grid sees it under the banner.
const ANNOUNCEMENT_AHEAD: f32 = 0.6;
const ANNOUNCEMENT_BELOW: f32 = 0.5;

/// [`ANNOUNCEMENT_AHEAD`] and [`ANNOUNCEMENT_BELOW`] on `level`: Dragon Mines' track drops right
/// past the line.
fn announcement_place(level: LevelId) -> (f32, f32) {
    match level {
        LevelId::DRAGON_MINES => (ANNOUNCEMENT_AHEAD, 1.6),
        _ => (ANNOUNCEMENT_AHEAD, ANNOUNCEMENT_BELOW),
    }
}

/// How fast the announcement waves, of the banner's speed.
const ANNOUNCEMENT_WAVE_SPEED: f32 = 0.3;

/// [`LIGHT_SWING`] on the announcement: less, to keep its text readable in the folds.
const ANNOUNCEMENT_LIGHT_SWING: f32 = 0.25;

/// What `banner.wesl` waves a cloth by: the wave's shape, how far into its cycle it is (in ticks,
/// `0..cycle_ticks`), and how the mesh's space is in model units (`along = x * along_scale -
/// along_offset`, and `unit` across).
#[derive(ShaderType, Clone, Debug, Default)]
pub struct ClothWave {
    ticks: f32,
    amplitude: f32,
    cycle_ticks: f32,
    light_lead: f32,
    light_swing: f32,
    along_scale: f32,
    along_offset: f32,
    unit: f32,
}

view_extension!(
    /// A banner's cloth, waved by the GPU.
    Wave => ClothMaterial,
    shader: "banner.wesl",
    subtract: false,
    attributes: [
        Mesh::ATTRIBUTE_POSITION => 0,
        Mesh::ATTRIBUTE_UV_0 => 2,
        Mesh::ATTRIBUTE_COLOR => 5,
    ],
    uniform: wave: ClothWave,
);

pub struct BannerPlugin;

impl Plugin for BannerPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "banner.wesl");
        app.add_plugins(MaterialPlugin::<ClothMaterial>::default());
    }
}

/// A banner, and the free-drive announcement, which has the same mesh and waves slower.
#[derive(Component)]
pub struct Cloth {
    material: Handle<ClothMaterial>,
    /// The announcement, hidden out of free drive.
    announcement: Entity,
    announcement_material: Handle<ClothMaterial>,
    /// How much taller than wide the announcement is. It is drawn the first time it shows.
    aspect: f32,
    drawn: bool,
}

/// The size of a model unit in the mesh's space, per axis (as `render::mesh` scales it).
fn units(header: &ModelHeader, inst_scale: [i16; 3]) -> [f32; 3] {
    std::array::from_fn(|a| header.scale[a] as f32 / 4096.0 * inst_scale[a] as f32 / 4096.0 * SCALE)
}

/// `frame` with the cloth flat, where the wave goes around.
pub fn flat(frame: &Frame) -> Frame {
    let mut flat = frame.clone();
    for v in &mut flat.vertices {
        v[2] = frame.origin[2] as i32 + REST;
    }
    flat
}

/// Spawns the banner `header` in `frame` (flat) of `level`, posed by `transform`, and its
/// announcement ([`announce`]), ahead of it as seen from `grid` (world).
#[allow(clippy::too_many_arguments)]
pub fn spawn(
    header: &ModelHeader,
    frame: &Frame,
    vram: &Vram,
    inst_scale: [i16; 3],
    transform: Transform,
    grid: Vec3,
    level: LevelId,
    commands: &mut Commands,
    images: &mut Assets<Image>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ClothMaterial>,
) {
    let cloth = mesh::cloth_mesh(header, frame, vram, inst_scale);
    if cloth.semi_transparent > 0 {
        warn!(
            "start banner: {} semi-transparent texels baked opaque",
            cloth.semi_transparent
        );
    }
    let k = units(header, inst_scale);
    let part = cloth.part;
    let (lo, hi) = part
        .positions
        .iter()
        .fold((Vec3::MAX, Vec3::MIN), |(lo, hi), &p| {
            (lo.min(Vec3::from(p)), hi.max(Vec3::from(p)))
        });
    let size = hi - lo;
    let mut m = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    m.insert_attribute(Mesh::ATTRIBUTE_POSITION, part.positions);
    m.insert_attribute(Mesh::ATTRIBUTE_COLOR, part.colors);
    m.insert_attribute(Mesh::ATTRIBUTE_UV_0, part.uvs);
    m.insert_indices(Indices::U32(part.indices));
    let mesh = meshes.add(m);
    let base = StandardMaterial {
        base_color_texture: Some(crate::hud::atlas_image(cloth.picture, images)),
        unlit: true,
        alpha_mode: AlphaMode::Mask(0.5),
        cull_mode: Some(Face::Back),
        ..default()
    };
    let extension = Wave {
        wave: ClothWave {
            ticks: 0.0,
            amplitude: AMPLITUDE,
            cycle_ticks: CYCLE_TICKS,
            light_lead: LIGHT_LEAD,
            light_swing: LIGHT_SWING,
            along_scale: 1.0 / k[0],
            along_offset: frame.origin[0] as f32,
            unit: k[2],
        },
    };
    let announcement_material = materials.add(ClothMaterial {
        base: StandardMaterial {
            base_color_texture: None,
            ..base.clone()
        },
        extension: Wave {
            wave: ClothWave {
                light_swing: ANNOUNCEMENT_LIGHT_SWING,
                ..extension.wave.clone()
            },
        },
    });
    let material = materials.add(ClothMaterial { base, extension });
    let normal = transform.rotation * Vec3::Z;
    let ahead = if (transform.translation - grid).dot(normal) >= 0.0 {
        normal
    } else {
        -normal
    };
    let (announcement_ahead, announcement_below) = announcement_place(level);
    let announcement_transform = transform.with_translation(
        transform.translation + ahead * announcement_ahead * size.x - Vec3::Y * announcement_below * size.y,
    );
    let announcement = commands
        .spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(announcement_material.clone()),
            announcement_transform,
            Visibility::Hidden,
            // Its bounds are the flat cloth's.
            NoFrustumCulling,
        ))
        .id();
    commands.spawn((
        Mesh3d(mesh),
        MeshMaterial3d(material.clone()),
        transform,
        NoFrustumCulling,
        Cloth {
            material,
            announcement,
            announcement_material,
            aspect: size.y / size.x,
            drawn: false,
        },
    ));
}

/// Moves the banners' waves on every frame, between the ticks as well.
pub fn wave_cloths(
    tick: Option<Res<GameTick>>,
    fixed: Res<Time<Fixed>>,
    cloths: Query<&Cloth>,
    mut materials: ResMut<Assets<ClothMaterial>>,
) {
    let Some(tick) = tick else { return };
    let ticks = tick.0 as f64 + fixed.overstep_fraction_f64();
    for cloth in &cloths {
        for (material, speed) in [(&cloth.material, 1.0), (&cloth.announcement_material, ANNOUNCEMENT_WAVE_SPEED)] {
            if let Some(mut m) = materials.get_mut(material) {
                // Within a cycle, which an f32 keeps exact.
                m.extension.wave.ticks = (ticks * speed as f64 % CYCLE_TICKS as f64) as f32;
            }
        }
    }
}

/// A run of text on a line of the announcement: in one of the game's fonts, or in Inconsolata Bold,
/// which has lower case.
enum AnnouncementPart {
    Retail(&'static str, Font, Gradient),
    /// With its size (ascent to descent), of the large font's letters as drawn.
    Inconsolata(&'static str, Gradient, f32),
}

/// The announcement's lines, each of runs side by side on a common baseline. (An invite made to
/// never expire.)
const ANNOUNCEMENT_LINES: &[&[AnnouncementPart]] = &[
    &[
        AnnouncementPart::Retail("JOIN THE CTR-RS DISCORD AT", Font::Large, Gradient::ORANGE),
        AnnouncementPart::Inconsolata("discord.gg/2c9Nj54SrP", Gradient::ORANGE, 1.0),
        AnnouncementPart::Retail("!", Font::Large, Gradient::ORANGE),
    ],
    &[AnnouncementPart::Inconsolata(
        "To help grow the community and coordinate for online races :D",
        ANNOUNCEMENT_SUBTEXT,
        0.8,
    )],
];

/// The small print's colour: a pale blue, darker at the bottom.
const ANNOUNCEMENT_SUBTEXT: Gradient = Gradient {
    top: [0xc8, 0xcc, 0xff],
    bottom: [0x90, 0x98, 0xe0],
};

/// The space between the runs of a line, in font texels across.
const ANNOUNCEMENT_PART_GAP: usize = 10;

/// How much of the announcement the text fills at most, across and between the bands.
const ANNOUNCEMENT_TEXT_FILL: f32 = 0.72;

/// How far Inconsolata sits above the baseline, of its size: the retail letters' bottom row is
/// lower than a baseline looks.
const INCONSOLATA_LIFT: f32 = 0.08;

/// The announcement's ground, and its chequered bands (one at the top, one at the bottom): their
/// rows of squares, and how many squares the height is.
const ANNOUNCEMENT_GROUND: [u8; 4] = [0x10, 0x12, 0x30, 0xff];
const ANNOUNCEMENT_DARK_SQUARE: [u8; 4] = [0x3c, 0x3c, 0x3c, 0xff];
const ANNOUNCEMENT_BAND_ROWS: usize = 3;
const ANNOUNCEMENT_SQUARES: usize = 18;

/// The announcement's picture texels per font texel, across and down: retail's 2D art is drawn 1.6
/// times taller than wide.
const FONT_SCALE: (usize, usize) = (5, 8);

/// Whether free drive shows the announcement at all: off for now.
const SHOW_ANNOUNCEMENT: bool = false;

/// Shows the announcements in free drive only.
pub fn announce(
    fonts: Res<Fonts>,
    sim: Option<Res<crate::props::Sim>>,
    mut cloths: Query<&mut Cloth>,
    mut visibility: Query<&mut Visibility>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<ClothMaterial>>,
) {
    let free_drive =
        SHOW_ANNOUNCEMENT && sim.is_some_and(|s| matches!(s.race.mode, race::Mode::FreeDrive));
    for mut cloth in &mut cloths {
        if free_drive && !cloth.drawn {
            let picture = announcement_picture(&fonts, cloth.aspect);
            if let Some(mut material) = materials.get_mut(&cloth.announcement_material) {
                material.base.base_color_texture =
                    Some(crate::hud::atlas_image(picture, &mut images));
            }
            cloth.drawn = true;
        }
        if let Ok(mut v) = visibility.get_mut(cloth.announcement) {
            v.set_if_neq(if free_drive {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            });
        }
    }
}

/// A run of the announcement laid out.
enum Laid<'f> {
    /// With the font's letter rows, `start..end`.
    Retail(render::font::Line, Atlas, (usize, usize)),
    Inconsolata {
        text: &'static str,
        gradient: Gradient,
        font: ab_glyph::PxScaleFont<&'f FontRef<'f>>,
        width: f32,
    },
}

/// How far Inconsolata's outline reaches past its letters, across and down, of its size: as
/// thick against its strokes as the game's fonts' one texel is against theirs.
const OUTLINE_REACH: (f32, f32) = (0.11, 0.13);

/// [`OUTLINE_REACH`] of `font`, in picture texels.
fn outline_reach(font: &ab_glyph::PxScaleFont<&FontRef>) -> (usize, usize) {
    let size = font.scale().y;
    (
        (OUTLINE_REACH.0 * size).round().max(1.0) as usize,
        (OUTLINE_REACH.1 * size).round().max(1.0) as usize,
    )
}

impl Laid<'_> {
    /// Its width, and how far it reaches above and below the baseline, in picture texels, its
    /// outline included. A retail run sits on the baseline.
    fn size(&self) -> (usize, usize, usize) {
        let (sx, sy) = FONT_SCALE;
        match self {
            Laid::Retail(l, _, (top, bottom)) => (l.width * sx, (bottom - top) * sy, 0),
            Laid::Inconsolata { font, width, .. } => {
                let lift = INCONSOLATA_LIFT * font.scale().y;
                let (rx, ry) = outline_reach(font);
                (
                    width.ceil() as usize + 2 * rx,
                    (font.ascent() + lift).ceil() as usize + ry,
                    (-font.descent() - lift).max(0.0).ceil() as usize + ry,
                )
            }
        }
    }
}

/// A line's width, and how far it reaches above and below its baseline.
fn line_size(parts: &[Laid]) -> (usize, usize, usize) {
    let (sx, _) = FONT_SCALE;
    let gaps = parts.len().saturating_sub(1) * ANNOUNCEMENT_PART_GAP * sx;
    parts.iter().map(Laid::size).fold((gaps, 0, 0), |(w, a, b), (pw, pa, pb)| {
        (w + pw, a.max(pa), b.max(pb))
    })
}

/// `text` in `font` into the picture `rgba` of `size`, as the game's fonts look: tinted by
/// `gradient` over its lower case (from the top of an `x` to the baseline; what is above that has
/// the top colour), over an outline [`OUTLINE_REACH`] thick. Its box (`size()`'s) starts at `x`, and its baseline is `baseline` (before the lift).
fn draw_outlined(
    rgba: &mut [u8],
    (w, h): (usize, usize),
    (x, baseline): (usize, usize),
    width: usize,
    text: &str,
    gradient: Gradient,
    font: &ab_glyph::PxScaleFont<&FontRef>,
) {
    let (rx, ry) = outline_reach(font);
    let baseline = baseline as f32 - INCONSOLATA_LIFT * font.scale().y;
    // The coverage in a box around the run, past its glyphs by the outline's reach.
    let top = (baseline - font.ascent()).floor() as i64 - ry as i64;
    let bottom = (baseline - font.descent()).ceil() as i64 + ry as i64;
    let (bw, bh) = (width, (bottom - top) as usize);
    let mut cover = vec![0f32; bw * bh];
    let mut pen = (x + rx) as f32;
    for c in text.chars() {
        let id = font.glyph_id(c);
        let glyph = id.with_scale_and_position(font.scale(), point(pen, baseline));
        pen += font.h_advance(id);
        let Some(outline) = font.outline_glyph(glyph) else {
            continue;
        };
        let bounds = outline.px_bounds();
        outline.draw(|gx, gy, coverage| {
            let bx = bounds.min.x as i64 + gx as i64 - x as i64;
            let by = bounds.min.y as i64 + gy as i64 - top;
            if (0..bw as i64).contains(&bx) && (0..bh as i64).contains(&by) {
                let c = &mut cover[by as usize * bw + bx as usize];
                *c = c.max(coverage);
            }
        });
    }
    // The outline: the most coverage within an ellipse of the reach.
    let reach: Vec<(i64, i64)> = (-(ry as i64)..=ry as i64)
        .flat_map(|dy| (-(rx as i64)..=rx as i64).map(move |dx| (dx, dy)))
        .filter(|&(dx, dy)| {
            let (u, v) = (dx as f32 / rx as f32, dy as f32 / ry as f32);
            u * u + v * v <= 1.0
        })
        .collect();
    let x_height = font
        .outline_glyph(font.glyph_id('x').with_scale_and_position(font.scale(), point(0.0, 0.0)))
        .map_or(font.ascent() / 2.0, |o| -o.px_bounds().min.y);
    let letters = (baseline - x_height).max(0.0) as i64;
    let span = (baseline as i64 - letters).max(1);
    let to_u8 = |c: u32| (c * render::font::FILL[0] as u32 / 0x80).min(0xff) as f32;
    for by in 0..bh {
        let py = top + by as i64;
        if !(0..h as i64).contains(&py) {
            continue;
        }
        let row = (py - letters).clamp(0, span - 1) as usize;
        let fill = gradient.at(row, span as usize).map(to_u8);
        for bx in 0..bw {
            let px = x + bx;
            if px >= w {
                break;
            }
            let ring = reach
                .iter()
                .filter_map(|&(dx, dy)| {
                    let (sx, sy) = (bx as i64 + dx, by as i64 + dy);
                    ((0..bw as i64).contains(&sx) && (0..bh as i64).contains(&sy))
                        .then(|| cover[sy as usize * bw + sx as usize])
                })
                .fold(0f32, f32::max);
            if ring == 0.0 {
                continue;
            }
            let own = cover[by * bw + bx];
            let texel = &mut rgba[(py as usize * w + px) * 4..][..3];
            for (i, t) in texel.iter_mut().enumerate() {
                let under = *t as f32 * (1.0 - ring) + render::font::OUTLINE[i] as f32 * ring;
                *t = (under * (1.0 - own) + fill[i] * own).round() as u8;
            }
        }
    }
}

/// The announcement as the picture of a cloth `aspect` times taller than wide, as big as its text
/// needs, with square texels on the cloth: the same front and back, as each reads the right
/// way round.
fn announcement_picture(fonts: &Fonts, aspect: f32) -> Atlas {
    let inconsolata = FontRef::try_from_slice(BOLD_TTF).expect("Inconsolata Bold parses");
    let (sx, sy) = FONT_SCALE;
    // The large font's letters are what the sizes go by.
    let letter = {
        let (top, bottom) = fonts.atlas(Font::Large).letter_rows();
        bottom - top
    };
    let lines: Vec<Vec<Laid>> = ANNOUNCEMENT_LINES
        .iter()
        .map(|parts| {
            parts
                .iter()
                .map(|part| match *part {
                    AnnouncementPart::Retail(text, font, gradient) => {
                        let atlas: &FontAtlas = fonts.atlas(font);
                        Laid::Retail(atlas.layout(text), atlas.tinted(gradient), atlas.letter_rows())
                    }
                    AnnouncementPart::Inconsolata(text, gradient, size) => {
                        let font = inconsolata
                            .as_scaled(PxScale::from(size * (letter * sy) as f32));
                        let width = text.chars().map(|c| font.h_advance(font.glyph_id(c))).sum();
                        Laid::Inconsolata {
                            text,
                            gradient,
                            font,
                            width,
                        }
                    }
                })
                .collect()
        })
        .collect();
    let sizes: Vec<_> = lines.iter().map(|l| line_size(l)).collect();
    let widest = sizes.iter().map(|s| s.0).max().unwrap_or(0);
    // A gap of half a letter between lines.
    let gap = letter / 2 * sy;
    let tall = sizes.iter().map(|s| s.1 + s.2).sum::<usize>() + gap * lines.len().saturating_sub(1);
    // The text at most `ANNOUNCEMENT_TEXT_FILL` of the width, and of what is between the bands.
    let between = 1.0 - (2 * ANNOUNCEMENT_BAND_ROWS) as f32 / ANNOUNCEMENT_SQUARES as f32;
    let w = (widest as f32 / ANNOUNCEMENT_TEXT_FILL)
        .max(tall as f32 / (ANNOUNCEMENT_TEXT_FILL * between * aspect))
        .ceil() as usize;
    let h = (w as f32 * aspect).round() as usize;

    let square = (h / ANNOUNCEMENT_SQUARES).max(1);
    let band = ANNOUNCEMENT_BAND_ROWS * square;
    let mut rgba = vec![0u8; w * h * 4];
    for row in 0..h {
        for x in 0..w {
            let texel = if (band..h - band).contains(&row) {
                ANNOUNCEMENT_GROUND
            } else if (x / square + row / square) % 2 == 0 {
                [0xff; 4]
            } else {
                ANNOUNCEMENT_DARK_SQUARE
            };
            rgba[(row * w + x) * 4..][..4].copy_from_slice(&texel);
        }
    }

    let mut y = h.saturating_sub(tall) / 2;
    for (parts, &(line_width, above, below)) in lines.iter().zip(&sizes) {
        let baseline = y + above;
        let mut x = w.saturating_sub(line_width) / 2;
        for part in parts {
            let (part_width, part_above, _) = part.size();
            match part {
                &Laid::Retail(ref line, ref picture, (top, bottom)) => {
                    let y0 = baseline - part_above;
                    for placed in &line.glyphs {
                        let g = placed.glyph;
                        for row in top..bottom.min(g.height) {
                            for column in g.ink.0..g.ink.1 {
                                let texel =
                                    &picture.rgba[(row * picture.width + g.x + column) * 4..][..4];
                                if texel[3] == 0 {
                                    continue;
                                }
                                let (dx, dy) = (
                                    x + (placed.x + column - g.ink.0) * sx,
                                    y0 + (row - top) * sy,
                                );
                                for py in dy..(dy + sy).min(h) {
                                    for px in dx..(dx + sx).min(w) {
                                        rgba[(py * w + px) * 4..][..4].copy_from_slice(texel);
                                    }
                                }
                            }
                        }
                    }
                }
                Laid::Inconsolata {
                    text,
                    gradient,
                    font,
                    ..
                } => draw_outlined(&mut rgba, (w, h), (x, baseline), part_width, text, *gradient, font),
            }
            x += part_width + ANNOUNCEMENT_PART_GAP * sx;
        }
        y += above + below + gap;
    }

    let mut both = rgba.clone();
    both.extend(rgba);
    Atlas {
        width: w,
        height: h * 2,
        rgba: both,
    }
}
