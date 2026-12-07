//! The minimap of a race (`UI_Map_DrawMap`, `UI_Map_DrawDrivers`): the level's picture of the
//! track at the bottom right, and a dot on it for each kart.
//!
//! The picture is two icons of the level's own, a top and a bottom half, drawn semi-transparent
//! in the PS1's additive mode: its texels with the STP bit add to the picture behind, the others
//! cover it. [`map_image`] keeps that in one premultiplied picture, alpha 0 for the texels that
//! add and 255 for the ones that cover, which a premultiplied blend (`src + dst * (1 - alpha)`)
//! draws as the PS1 does.

use loader::icons::{Icon, IconGroup};
use loader::lev::Minimap;
use loader::vram::Vram;

use crate::mesh::Atlas;

/// `gGT->ptrIcons` of the picture's top and bottom halves.
pub const TOP_ICON: i32 = 3;
pub const BOTTOM_ICON: i32 = 4;

/// Where the picture's bottom right corner is, on retail's 512 by 240 screen.
pub const RIGHT: i32 = 500;
pub const BOTTOM: i32 = 195;

/// `gGT->iconGroup[UI_MAP_ICON_GROUP]`, and the dots in it of a kart a bot drives
/// (`UI_MAP_PLAYER_ICON_AI`) and of one a player does (`UI_MAP_PLAYER_ICON_HUMAN`).
pub const ICON_GROUP: i16 = 5;
pub const BOT_DOT: usize = 0x31;
pub const PLAYER_DOT: usize = 0x32;

/// `UI_MAP_ICON_Y_OFFSET`
const ICON_Y_OFFSET: f32 = 16.0;

/// Whether a dot steps across the map a texel at a time, as the PS1's does, or glides.
pub const DOTS_STEP: bool = true;

/// Where the dot of a kart at world `x`, `z` (retail's `pos`, in 1/256 units) has its top left
/// corner, as fractions of the picture's width and height from its top left; `picture` is the
/// picture's size in texels. As `UI_Map_GetIconPos` (one player) places it on retail's screen,
/// where the level's layout is, with the picture's bottom right at [`RIGHT`], [`BOTTOM`]; on
/// whole texels as retail rounds them if [`DOTS_STEP`].
pub fn dot_position(map: &Minimap, picture: (usize, usize), x: i32, z: i32) -> (f32, f32) {
    // Retail's `pos >> 8`, and `(s32)((u32)pos * size) / range` going towards 0. (Its product
    // wraps too, which no track comes near.)
    let world = |pos: i32| {
        let pos = pos as f32 / 256.0;
        if DOTS_STEP { pos.floor() } else { pos }
    };
    let (x, z) = (world(x), world(z));
    let range_x = (i32::from(map.world_end.0) - i32::from(map.world_start.0)) as f32;
    let range_z = (i32::from(map.world_end.1) - i32::from(map.world_start.1)) as f32;
    let (size_x, size_y) = (map.icon_size.0 as f32, map.icon_size.1 as f32);
    let (start_x, start_y) = (
        map.icon_start.0 as f32,
        map.icon_start.1 as f32 - ICON_Y_OFFSET,
    );
    // Not taken from the world start first: the layout's icon start is the world's origin.
    let scale = |pos: f32, range: f32, size: f32| {
        let texels = if range == 0.0 { 0.0 } else { pos * size / range };
        if DOTS_STEP { texels.trunc() } else { texels }
    };
    let across = |pos, range| scale(pos, range, size_x);
    let down = |pos, range| scale(pos, range, size_y * 2.0);
    let (sx, sy) = match map.mode {
        0 => (start_x + across(x, range_x), start_y + down(z, range_z)),
        1 => (start_x - across(z, range_z), start_y + down(x, range_x)),
        2 => (start_x - across(x, range_x), start_y - down(z, range_z)),
        _ => (start_x + across(z, range_z), start_y - down(x, range_x)),
    };
    let (w, h) = (picture.0 as f32, picture.1 as f32);
    let (left, top) = (RIGHT as f32 - w, BOTTOM as f32 - h);
    ((sx - left) / w, (sy - top) / h)
}

/// An icon's size in texels, `u1 - u0` by `v2 - v0`.
fn size(icon: &Icon) -> (usize, usize) {
    let [(u0, v0), (u1, _), (_, v2), _] = icon.layout.uv;
    (u1.wrapping_sub(u0) as usize, v2.wrapping_sub(v0) as usize)
}

/// Each texel of `icon`, from its top left, with its STP bit; `None` for the clear ones.
fn texels(
    icon: &Icon,
    vram: &Vram,
) -> impl Iterator<Item = (usize, usize, Option<([u8; 4], bool)>)> {
    let (width, height) = size(icon);
    let (u0, v0) = icon.layout.uv[0];
    (0..height).flat_map(move |y| {
        (0..width).map(move |x| {
            let (u, v) = (u0.wrapping_add(x as u8), v0.wrapping_add(y as u8));
            (x, y, vram.texel_stp(&icon.layout, u, v).ok().flatten())
        })
    })
}

/// The map's picture, premultiplied (see the module): the bottom half, and above it the top half
/// if `top` is given, both against the right edge as retail draws them. `None` if the level has
/// no bottom half.
pub fn map_image(icons: &[Icon], vram: &Vram, top: bool) -> Option<Atlas> {
    let find = |id| icons.iter().find(|i| i.global_index == id);
    let bottom = find(BOTTOM_ICON)?;
    let top = top.then(|| find(TOP_ICON)).flatten();
    let halves: Vec<&Icon> = top.into_iter().chain([bottom]).collect();
    let width = halves.iter().map(|i| size(i).0).max()?;
    let height = halves.iter().map(|i| size(i).1).sum();
    let mut rgba = vec![0u8; width * height * 4];
    let mut row = 0;
    for icon in halves {
        let (w, h) = size(icon);
        for (x, y, texel) in texels(icon, vram) {
            let Some(([r, g, b, _], stp)) = texel else {
                continue;
            };
            let at = ((row + y) * width + width - w + x) * 4;
            rgba[at..at + 4].copy_from_slice(&[r, g, b, if stp { 0 } else { 255 }]);
        }
        row += h;
    }
    Some(Atlas {
        width,
        height,
        rgba,
    })
}

/// Dot `id` of the racer pack's `groups`, for the UI to tint per kart. `None` if the pack lacks
/// it.
pub fn dot_image(groups: &[IconGroup], vram: &Vram, id: usize) -> Option<Atlas> {
    crate::hud_icons::group_icon_at(groups, vram, ICON_GROUP, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use loader::bigindex::{BigIndex, LevFile, Lod};
    use loader::disc::open_bigfile;
    use loader::dram::DramFile;
    use loader::icons::{parse_groups, parse_level_icons};
    use loader::level::LevelId;
    use loader::vram::parse_vram_file;

    fn map(mode: i16) -> Minimap {
        Minimap {
            world_end: (1000, 2000),
            world_start: (-1000, -2000),
            icon_size: (100, 50),
            icon_start: (400, 150),
            mode,
            top_half_mode: 0,
        }
    }

    #[test]
    fn dots_turn_with_the_map() {
        // The picture's top left on retail's screen is (400, 145).
        let at = |mode, x, z| {
            let (fx, fy) = dot_position(&map(mode), (100, 50), x, z);
            ((fx * 100.0).round() as i32 + 400, (fy * 50.0).round() as i32 + 145)
        };
        // Across: 300 * 100 / 2000 = 15; down: 800 * 50 * 2 / 4000 = 20, from 150 - 16.
        assert_eq!(at(0, 300 << 8, 800 << 8), (415, 154));
        // A quarter turn: z across (800 * 100 / 4000), x down (300 * 100 / 2000).
        assert_eq!(at(1, 300 << 8, 800 << 8), (380, 149));
        assert_eq!(at(2, 300 << 8, 800 << 8), (385, 114));
        assert_eq!(at(3, 300 << 8, 800 << 8), (420, 119));
        // The quotient goes towards 0, as in C.
        if DOTS_STEP {
            assert_eq!(at(0, -301 << 8, 0), (385, 134));
        }
    }

    #[test]
    fn needs_disc_every_track_has_a_map() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/ctr-u.bin");
        let Ok((mut disc, big)) = open_bigfile(&path) else {
            return;
        };
        let shared =
            parse_vram_file(&big.read(&mut disc, BigIndex::SHARED_MPK_VRM.get()).unwrap()).unwrap();
        let mut vram = Vram::default();
        for img in &shared {
            vram.upload(img).unwrap();
        }
        let pack = big.read(&mut disc, BigIndex::ARCADE_1P_PACK.get()).unwrap();
        let groups = parse_groups(&DramFile::parse(&pack).unwrap()).unwrap();
        for id in [BOT_DOT, PLAYER_DOT] {
            let dot = dot_image(&groups, &vram, id).expect("the pack has the dots");
            assert!(
                dot.rgba.chunks(4).any(|p| p[3] != 0),
                "dot {id:#x} is clear"
            );
        }
        for id in LevelId::DINGO_CANYON.0..=LevelId::TURBO_TRACK.0 {
            let mut read = |f| {
                big.read(
                    &mut disc,
                    BigIndex::level(LevelId(id), Lod::OnePlayer, f).get(),
                )
                .unwrap()
            };
            let lev = DramFile::parse(&read(LevFile::Lev)).unwrap();
            let mut vram = Vram::default();
            for img in parse_vram_file(&read(LevFile::Vram))
                .unwrap()
                .iter()
                .chain(&shared)
            {
                vram.upload(img).unwrap();
            }
            let layout = Minimap::parse(&lev).unwrap().expect("a track has a map");
            let icons = parse_level_icons(&lev).unwrap();
            let image = map_image(&icons, &vram, layout.top_half_mode == 0).unwrap();
            assert!(
                image.rgba.chunks(4).any(|p| p[3] == 255),
                "level {id}'s map is clear"
            );
            // The track's edge adds to the scene behind.
            assert!(image.rgba.chunks(4).any(|p| p[3] == 0 && p[..3] != [0; 3]));
        }
    }
}
