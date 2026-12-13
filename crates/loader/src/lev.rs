//! Track geometry from a `LEV` subfile (the game's `struct Level`).
//!
//! A LEV file is a [`DramFile`](crate::dram::DramFile); every pointer in it is
//! an offset into the payload. This module decodes the parts needed for
//! collision and physics: the quad-block mesh, vertices, the BSP tree, driver
//! spawns and restart points, the bots' paths, the skybox and the placed models.
//! Visibility data is not parsed yet.

use std::io;

use crate::dram::DramFile;
use crate::scenery::Scenery;
use crate::water::Water;

/// 16-bit fixed-point position, as stored in the file.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SVec3 {
    pub x: i16,
    pub y: i16,
    pub z: i16,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BoundingBox {
    pub min: SVec3,
    pub max: SVec3,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevVertex {
    pub pos: SVec3,
    pub flags: u16,
    pub color_hi: [u8; 4],
    pub color_lo: [u8; 4],
}

/// `QUADBLOCK_FLAG_*`
pub mod quad_flags {
    pub const REFLECT_SPLIT_LINE_1: u16 = 0x0001;
    pub const LOW_GRAVITY: u16 = 0x0002;
    pub const REFLECT_SPLIT_LINE_0: u16 = 0x0004;
    pub const NO_COLLISION_RESPONSE: u16 = 0x0010;
    pub const TRIGGER: u16 = 0x0040;
    pub const ENGINE_ECHO: u16 = 0x0080;
    pub const KILL_PLANE: u16 = 0x0200;
    pub const DOOR: u16 = 0x0400;
    pub const CAMERA_SEARCH: u16 = 0x0800;
    pub const GROUND: u16 = 0x1000;
    pub const COLLISION_SURFACE: u16 = 0x2000;
    pub const NO_CAMERA_RESPAWN_PROBE: u16 = 0x4000;
    pub const SKIP_WATER_LIST: u16 = 0x8000;
}

/// A 3x3 patch of vertices (9 indices) that forms four quads (or eight triangles).
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct QuadBlock {
    /// Indices into [`Level::vertices`].
    pub vertex_index: [u16; 9],
    pub flags: u16,
    pub draw_order_low: u32,
    pub draw_order_high: u32,
    /// Payload offsets of the mid-detail texture layouts (0 = none).
    pub texture_mid: [u32; 4],
    pub bbox: BoundingBox,
    pub terrain_type: u8,
    pub weather_intensity: u8,
    pub weather_vanish_rate: u8,
    pub mul_norm_vec_y: i8,
    pub block_id: i16,
    pub checkpoint_index: u8,
    pub tri_normal_vec_bit_shift: i8,
    /// Payload offset of the low-detail texture layout (0 = none).
    pub texture_low: u32,
    /// Payload offset of the `PVS` struct (0 = none).
    pub pvs: u32,
    /// Dividends for the per-triangle normals, see `FUN_8001f2dc` in the decomp.
    pub tri_normal_vec_dividend: [i16; 10],
}

/// A reference from a BSP branch to a child node.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum BspChild {
    None,
    Branch(u16),
    Leaf(u16),
}

impl BspChild {
    fn decode(raw: u16) -> Self {
        const INDEX_MASK: u16 = 0x3fff;
        const LEAF_FLAG: u16 = 0x4000;
        if raw == 0xffff {
            Self::None
        } else if raw & LEAF_FLAG != 0 {
            Self::Leaf(raw & INDEX_MASK)
        } else {
            Self::Branch(raw & INDEX_MASK)
        }
    }
}

/// An instance's hitbox, which the leaves it touches list (`struct BSP` as `data.hitbox`): a sphere.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct BspHitbox {
    /// Where the entry is in the file: the game tells hitboxes apart by address.
    pub offset: u32,
    /// `BspHitboxFlag` in the low byte, `BspHitboxClass` in the high one.
    pub flag: u16,
    pub id: i16,
    pub bbox: BoundingBox,
    pub center: SVec3,
    pub radius: i16,
    /// The `InstDef` it belongs to: an index into [`Level::instances`].
    pub instance: Option<usize>,
}

impl BspHitbox {
    /// `BSP_HITBOX_COLLIDABLE`
    pub const COLLIDABLE: u16 = 0x80;

    /// `Coll_BspHitboxClass`
    pub fn class(&self) -> u8 {
        (self.flag >> 8) as u8
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum BspKind {
    Branch {
        /// Split plane (x, y, z, w) as stored; the exact meaning is still to be worked out.
        axis: [i16; 4],
        children: [BspChild; 4],
    },
    Leaf {
        /// Range into [`Level::quad_blocks`].
        quad_blocks: std::ops::Range<usize>,
        /// The instance hitboxes of the leaf (`bspHitboxArray`, up to its zero flag).
        hitboxes: Vec<BspHitbox>,
    },
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct BspNode {
    pub flag: u16,
    pub id: i16,
    pub bbox: BoundingBox,
    pub kind: BspKind,
}

impl BspNode {
    /// `BSP_LEAF_FLAG_WATER`
    pub fn is_water(&self) -> bool {
        self.flag & 0x2 != 0
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpawnPoint {
    pub pos: SVec3,
    pub rot: SVec3,
}

/// A respawn / progress node (`struct CheckpointNode`).
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckpointNode {
    pub pos: SVec3,
    pub dist_to_finish: u16,
    pub next_forward: u8,
    pub next_left: u8,
    pub next_backward: u8,
    pub next_right: u8,
}

/// A point of a bot path (`struct NavFrame`): the authored racing line the AI follows.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NavFrame {
    pub pos: SVec3,
    /// The kart's orientation here, in 0x100 = a full turn (`rot[4]`; the last byte is unused
    /// padding as far as is known).
    pub rot: [u8; 4],
    /// `distToNextNavXYZ`: the distance to the next frame.
    pub dist_to_next_xyz: i16,
    /// `distToNextNavXZ`: the same, on the ground plane.
    pub dist_to_next_xz: i16,
    /// What the kart does here: see [`NavFrame::TURBO`] and the others. Bits 4..=7 are a terrain.
    pub flags: u16,
    /// `pathChangeOpcode`: where a bot may switch to another path.
    pub path_change_opcode: i16,
    /// `goBackCount`: how many frames a bot that hits a kill plane is put back.
    pub go_back_count: u8,
    /// `specialBits`: with 0x10 the low nibble picks [`NavPath::ramp_phys_xz`] / `_y`, with 0x20
    /// it is a reflection value; 0x40 runs level instance collision, 0x80 is moon gravity.
    pub special_bits: u8,
}

impl NavFrame {
    pub const TURBO: u16 = 0x0001;
    pub const SKID_BACK: u16 = 0x0002;
    pub const SKID_FRONT: u16 = 0x0004;
    pub const TERRAIN_SHIFT: u16 = 4;
    pub const TERRAIN_MASK: u16 = 0x00f0;
    pub const SUPER_TURBO: u16 = 0x0100;
    pub const KILL_PLANE: u16 = 0x0200;
    pub const JUMP: u16 = 0x0400;
    pub const DRIFT_LEFT: u16 = 0x0800;
    pub const DRIFT_RIGHT: u16 = 0x1000;
    pub const ECHO: u16 = 0x2000;
    pub const SPLIT_LINE: u16 = 0x8000;

    /// The terrain in bits 4..=7 of [`NavFrame::flags`].
    pub fn terrain(&self) -> u8 {
        ((self.flags & Self::TERRAIN_MASK) >> Self::TERRAIN_SHIFT) as u8
    }
}

/// One of the level's bot paths (`struct NavHeader` and the frames after it).
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct NavPath {
    /// `posY_firstNode`.
    pub pos_y_first_node: i32,
    /// `rampPhys1`: the speed on the ground plane of a bot leaving a ramp, by the index in
    /// [`NavFrame::special_bits`].
    pub ramp_phys_xz: [i16; 0x10],
    /// `rampPhys2`: the vertical speed for the same.
    pub ramp_phys_y: [i16; 0x10],
    /// Empty where the level has no path here, or the path is of an old format
    /// (`BOTS_InitNavPath` gives those no points).
    pub frames: Vec<NavFrame>,
}

/// A skybox vertex (`struct ShortVertex`).
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkyVertex {
    pub pos: SVec3,
    pub color: [u8; 3],
}

/// A band of the sky's glow (`glowGradient`, drawn by `CAM_SkyboxGlow`): a gradient across the
/// screen, `from` and `to` rows above the horizon, which the camera's pitch moves and its roll
/// tilts. The colors are at those rows.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Glow {
    pub from: i16,
    pub to: i16,
    pub color_from: [u8; 3],
    pub color_to: [u8; 3],
}

/// The sky dome (`struct Skybox`): gouraud triangles around the camera, split into
/// 8 segments by heading. The game draws the 4 segments nearest the camera's yaw;
/// the rest are out of view anyway.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Skybox {
    pub vertices: Vec<SkyVertex>,
    pub segments: [Vec<SkyFace>; 8],
}

/// A triangle of the sky dome (`struct SkyboxFace`).
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkyFace {
    /// Indices into [`Skybox::vertices`].
    pub vertices: [u16; 3],
    /// Where `DrawSky_Piece` links it: a byte offset from the farthest slot of the ordering table,
    /// which is drawn first. The dome is all at one depth, this is what layers it (the mountains
    /// of Dingo Canyon over the sky behind them).
    pub ot_offset: i16,
}

/// A point of a recorded path (`struct SpawnPosRot`).
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PosRot {
    pub pos: SVec3,
    /// Angles, 0x1000 = a full turn.
    pub rot: SVec3,
}

/// `NavFrame::flags`
pub mod nav_flags {
    pub const TURBO: u16 = 0x1;
    pub const BACK_SKID: u16 = 0x2;
    pub const FRONT_SKID: u16 = 0x4;
    pub const SUPER_TURBO: u16 = 0x100;
    pub const KILLPLANE: u16 = 0x200;
    pub const JUMP: u16 = 0x400;
    pub const DRIFT_LEFT: u16 = 0x800;
    pub const DRIFT_RIGHT: u16 = 0x1000;
    pub const ENGINE_ECHO: u16 = 0x2000;
    pub const SPLIT_LINE: u16 = 0x8000;
}

/// `NavFrame::specialBits`: the low four bits are an index whose meaning the high ones pick.
pub mod nav_special {
    /// The low bits index [`NavPath::ramp_phys_xz`](super::NavPath) and `ramp_phys_y`.
    pub const RAMP_PHYS: u8 = 0x10;
    /// The low bits are the reflection.
    pub const REFLECTIVE: u8 = 0x20;
    pub const LEVEL_INST_COLL: u8 = 0x40;
    pub const MOON_GRAVITY: u8 = 0x80;
    pub const INDEX_MASK: u8 = 0xf;
}

/// A placed model (`struct InstDef`): a mushroom, a crate, the start banner.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct InstDef {
    pub name: String,
    /// Payload offset of the `struct Model` (0 = none).
    pub model: u32,
    /// The name in that `struct Model`: what picks the object's behaviour (`"armadillo"`).
    pub model_name: String,
    /// 0x1000 = 1.0
    pub scale: SVec3,
    pub color_rgba: u32,
    pub flags: u32,
    pub pos: SVec3,
    /// Angles, 0x1000 = a full turn.
    pub rot: SVec3,
    pub model_id: i32,
}

/// The start-line fly-in (`ST1_CAMERA_PATH`): the points the camera and what it looks at pass,
/// one for each frame of the fly-in, in a frame that is set by the start of the grid.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct FlyIn {
    /// What the camera looks at (`FlyInData::ptrStart`).
    pub target: Vec<SVec3>,
    /// Where the camera is (`FlyInData::ptrEnd`).
    pub eye: Vec<SVec3>,
}

impl FlyIn {
    /// `FlyInData::frameCount2` and `frameCount1`.
    pub const TARGET_POINTS: usize = 0x8e;
    pub const EYE_POINTS: usize = 0x96;
}

/// Where the minimap's dots go (`struct UIMapSpawnMetadata`): the part of the world the picture
/// covers, the corner and size of that part on the screen, and how the picture is turned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Minimap {
    pub world_end: (i16, i16),
    pub world_start: (i16, i16),
    pub icon_size: (i16, i16),
    pub icon_start: (i16, i16),
    /// A quarter turn each: 0 to 3.
    pub mode: i16,
    /// The picture's top half is drawn only when this is 0.
    pub top_half_mode: i16,
}

impl Minimap {
    /// `ST1_MAP` of a level file, the first entry of its `ptrSpawnType1`: none on levels without
    /// a map. (Read from the file, not kept in [`Level`], whose encoding names a map.)
    pub fn parse(file: &DramFile) -> io::Result<Option<Minimap>> {
        let p = Payload(&file.data);
        let at = match p.u32(LEVEL_SPAWN_TYPE_1)? {
            0 => return Ok(None),
            at => at as usize,
        };
        if p.u32(at)? == 0 {
            return Ok(None);
        }
        let map = match p.u32(at + 4)? {
            0 => return Ok(None),
            map => map as usize,
        };
        let pair = |k: usize| -> io::Result<(i16, i16)> {
            Ok((p.i16(map + k * 2)?, p.i16(map + k * 2 + 2)?))
        };
        Ok(Some(Minimap {
            world_end: pair(0)?,
            world_start: pair(2)?,
            icon_size: pair(4)?,
            icon_start: pair(6)?,
            mode: p.i16(map + 0x10)?,
            top_half_mode: p.i16(map + 0x12)?,
        }))
    }
}

/// The camera path of an adventure hub (`ST1_CAMERA_PATH`, as `CAM_Path_Move` reads it): runs of
/// points, one a frame, each a position and the camera's angles as stored. A racing track keeps
/// its [`FlyIn`] in that entry instead, so this is read from the file on its own, like [`Minimap`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraPath {
    pub runs: Vec<CameraRun>,
}

/// A run of a [`CameraPath`]: its flags (`CAM_Path_Move`'s `pathFlagsOut`) and its points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraRun {
    pub flags: u16,
    pub points: Vec<PosRot>,
}

impl CameraPath {
    /// None if the level has no such entry, or an empty one.
    pub fn parse(file: &DramFile) -> io::Result<Option<CameraPath>> {
        const ST1_CAMERA_PATH: usize = 3;
        let p = Payload(&file.data);
        let at = match p.u32(LEVEL_SPAWN_TYPE_1)? {
            0 => return Ok(None),
            at => at as usize,
        };
        if p.u32(at)? as usize <= ST1_CAMERA_PATH {
            return Ok(None);
        }
        let mut cursor = match p.u32(at + 4 + 4 * ST1_CAMERA_PATH)? {
            0 => return Ok(None),
            path => path as usize,
        };
        let mut runs = Vec::new();
        loop {
            let count = p.u16(cursor)?;
            if count == 0 {
                break;
            }
            let flags = p.u16(cursor + 2)?;
            cursor += 4;
            let points = (0..count as usize)
                .map(|i| {
                    let at = cursor + i * POS_ROT_SIZE;
                    Ok(PosRot {
                        pos: p.svec3(at)?,
                        rot: p.svec3(at + 6)?,
                    })
                })
                .collect::<io::Result<_>>()?;
            cursor += count as usize * POS_ROT_SIZE;
            runs.push(CameraRun { flags, points });
        }
        Ok((!runs.is_empty()).then_some(CameraPath { runs }))
    }

    /// `CAM_Path_GetNumPoints`: the frames of the whole path.
    pub fn num_points(&self) -> i16 {
        self.runs
            .iter()
            .fold(0u16, |n, run| n.wrapping_add(run.points.len() as u16)) as i16
    }

    /// `CAM_Path_Move`: the camera at `frame` (its position, and its angles as a push buffer
    /// takes them), and the flags of its run; none past either end.
    pub fn at(&self, frame: i32) -> Option<(PosRot, u16)> {
        let mut frame = frame as i16;
        if frame < 0 || frame >= self.num_points() {
            return None;
        }
        for run in &self.runs {
            let len = run.points.len() as i16;
            if frame < len {
                let point = run.points[frame as usize];
                let rot = point.rot;
                let turned = SVec3 {
                    x: (((rot.x >> 4) as u16).wrapping_add(0x800) & 0xfff) as i16,
                    y: (rot.y as u16 >> 4) as i16,
                    z: (rot.z as u16 >> 4) as i16,
                };
                return Some((
                    PosRot {
                        pos: point.pos,
                        rot: turned,
                    },
                    run.flags,
                ));
            }
            frame -= len;
        }
        None
    }
}

/// `struct RainBuffer` as the level file has it (`Level::rainBuffer`): the level's rain or snow,
/// which every camera starts from. The counts are for one player.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RainBuffer {
    pub num_particles_curr: i32,
    pub num_particles_max: i16,
    pub vanish_rate: i16,
    /// The scroll (the particles' offset in their box) and how far it moves each frame; x and y
    /// are two halfwords of one word, as the game keeps them.
    pub scroll_xy: u32,
    pub scroll_z: i32,
    pub velocity_xy: u32,
    pub velocity_z: i32,
    pub color_top: u32,
    pub color_bottom: u32,
    /// The GPU's draw mode of the particles: how they blend.
    pub fill_mode: u32,
    /// Which slot of the ordering table they are drawn in.
    pub offset_ot: i32,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Level {
    pub rain_buffer: RainBuffer,
    pub instances: Vec<InstDef>,
    /// Where the level's models are in the payload (`ptrModelsPtrArray`): the ones the code
    /// finds by their `id`, like the shadow of the spiders.
    pub models: Vec<u32>,
    /// `ptrSpawnType1`'s spawn array: how long each armadillo waits before it first moves, in
    /// ticks, indexed by the digit its instance name ends in; the plants have two halfwords each
    /// (a cooldown and a side), at twice that digit.
    pub spawn_delays: Vec<u16>,
    /// The fly-in of the start of a race; none on tracks without one (the battle arenas).
    pub fly_in: Option<FlyIn>,
    /// The position-only paths (`ptrSpawnType2`): the minecarts of Dragon Mines follow the first,
    /// and several other objects (seals, spiders, turtles) use the others.
    pub position_paths: Vec<Vec<SVec3>>,
    /// The recorded paths of the rolling objects (`ptrSpawnType2_PosRot`): the snowball and the
    /// barrels follow one each, picked by the digit their instance name ends in.
    pub paths: Vec<Vec<PosRot>>,
    pub skybox: Option<Skybox>,
    /// The flat colors behind the sky (`clearColor`): the top half of the screen, the bottom half
    /// and the glow gradient. `None` where the level does not enable them.
    pub clear_colors: [Option<[u8; 3]>; 3],
    /// `clearColorRGBA`: what the screen is cleared to before anything draws (the draw
    /// environment's background, `MainInit_FinalizeInit`), so what shows where neither a clear
    /// color nor the dome does. Retail skips that clear in 1P when both halves are enabled.
    pub background: [u8; 3],
    pub quad_blocks: Vec<QuadBlock>,
    pub vertices: Vec<LevVertex>,
    pub bsp: Vec<BspNode>,
    pub driver_spawns: [SpawnPoint; 8],
    pub restart_points: Vec<CheckpointNode>,
    /// The bytes after the restart points, read as one more: Papu Pyramid's bot paths name it,
    /// and the lap counter of retail reads it.
    pub restart_point_past_end: Option<CheckpointNode>,
    /// The bots' paths (`LevNavTable`, read by `BOTS_InitNavPath`).
    pub nav_paths: [NavPath; NAV_PATH_COUNT],
    pub water: Water,
    pub scenery: Scenery,
    pub config_flags: u32,
    /// Drawn in one player's view where `config_flags & 1`; retail's split screen draws them in
    /// every view, in place of the dome.
    pub glow: [Glow; 3],
    pub jump_vertical_speed_cap: u8,
    /// `splitLines`: the heights, in level units, of the surfaces that reflect (ice) or hide
    /// what is under them (mud, water); a quad block picks one with `REFLECT_SPLIT_LINE_0` or `_1`.
    pub split_lines: [i16; 2],
}

/// Bounds-checked little-endian reads from the payload.
struct Payload<'a>(&'a [u8]);

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

impl<'a> Payload<'a> {
    fn bytes(&self, at: usize, len: usize) -> io::Result<&'a [u8]> {
        at.checked_add(len)
            .and_then(|end| self.0.get(at..end))
            .ok_or_else(|| {
                invalid(format!(
                    "LEV read of {len} bytes at {at:#x} is out of range"
                ))
            })
    }
    fn u8(&self, at: usize) -> io::Result<u8> {
        Ok(self.bytes(at, 1)?[0])
    }
    fn u16(&self, at: usize) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.bytes(at, 2)?.try_into().unwrap()))
    }
    fn i16(&self, at: usize) -> io::Result<i16> {
        Ok(self.u16(at)? as i16)
    }
    fn u32(&self, at: usize) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(at, 4)?.try_into().unwrap()))
    }
    fn svec3(&self, at: usize) -> io::Result<SVec3> {
        Ok(SVec3 {
            x: self.i16(at)?,
            y: self.i16(at + 2)?,
            z: self.i16(at + 4)?,
        })
    }
    fn bbox(&self, at: usize) -> io::Result<BoundingBox> {
        Ok(BoundingBox {
            min: self.svec3(at)?,
            max: self.svec3(at + 6)?,
        })
    }
    /// A payload pointer that must be non-null.
    fn ptr(&self, at: usize, what: &str) -> io::Result<usize> {
        match self.u32(at)? {
            0 => Err(invalid(format!("LEV {what} pointer is null"))),
            p => Ok(p as usize),
        }
    }
    fn array<T>(
        &self,
        base: usize,
        count: usize,
        stride: usize,
        parse: impl Fn(&Self, usize) -> io::Result<T>,
    ) -> io::Result<Vec<T>> {
        // Fail on the whole range up front so a huge bogus count can't allocate.
        self.bytes(
            base,
            count
                .checked_mul(stride)
                .ok_or_else(|| invalid("LEV array too large"))?,
        )?;
        (0..count).map(|i| parse(self, base + i * stride)).collect()
    }
}

// `struct Level` field offsets
const LEVEL_MESH_INFO: usize = 0x0;
const LEVEL_SKYBOX: usize = 0x4;
const LEVEL_NUM_INSTANCES: usize = 0xc;
const LEVEL_INSTANCES: usize = 0x10;
const LEVEL_NUM_MODELS: usize = 0x14;
const LEVEL_MODELS: usize = 0x18;
const INST_DEF_SIZE: usize = 0x40;
const LEVEL_RAIN_BUFFER: usize = 0x104;
const LEVEL_SPAWN_TYPE_1: usize = 0x134;
const LEVEL_NUM_POSITION_PATHS: usize = 0x138;
const LEVEL_POSITION_PATHS: usize = 0x13c;
const LEVEL_NUM_PATHS: usize = 0x140;
const LEVEL_PATHS: usize = 0x144;
const PATH_ENTRY_SIZE: usize = 8;
const POS_ROT_SIZE: usize = 0xc;
const LEVEL_DRIVER_SPAWN: usize = 0x6c;
const LEVEL_BACKGROUND: usize = 0xd8;
const LEVEL_CONFIG_FLAGS: usize = 0xdc;
const LEVEL_GLOW: usize = 0x48;
const GLOW_SIZE: usize = 12;
const LEVEL_CLEAR_COLORS: usize = 0x160;
const LEVEL_RESTART_COUNT: usize = 0x148;
const LEVEL_RESTART_PTR: usize = 0x14c;
const LEVEL_NAV_TABLE: usize = 0x188;
const LEVEL_JUMP_SPEED_CAP: usize = 0x18c;
const LEVEL_SPLIT_LINES: usize = 0x184;

const QUAD_BLOCK_SIZE: usize = 0x5c;
const VERTEX_SIZE: usize = 0x10;
const BSP_SIZE: usize = 0x20;
const CHECKPOINT_SIZE: usize = 0xc;
/// How many bot paths a level has (`BOTS_NAV_PATH_COUNT`).
pub const NAV_PATH_COUNT: usize = 3;
const NAV_HEADER_SIZE: usize = 0x4c;
const NAV_FRAME_SIZE: usize = 0x14;
/// `NavHeader::magicNumber` of the current format (`-0x1303`).
const NAV_MAGIC: u16 = 0xecfd;

const SKY_VERTEX_SIZE: usize = 12;
const SKY_FACE_SIZE: usize = 8;

impl Level {
    fn parse_glow(p: &Payload) -> io::Result<[Glow; 3]> {
        let mut glow = [Glow::default(); 3];
        for (i, band) in glow.iter_mut().enumerate() {
            let at = LEVEL_GLOW + i * GLOW_SIZE;
            let rgb = |at| p.bytes(at, 3).map(|c| [c[0], c[1], c[2]]);
            *band = Glow {
                from: p.i16(at)?,
                to: p.i16(at + 2)?,
                color_from: rgb(at + 4)?,
                color_to: rgb(at + 8)?,
            };
        }
        Ok(glow)
    }

    fn parse_clear_colors(p: &Payload) -> io::Result<[Option<[u8; 3]>; 3]> {
        let mut colors = [None; 3];
        for (i, color) in colors.iter_mut().enumerate() {
            let at = LEVEL_CLEAR_COLORS + i * 4;
            if p.u8(at + 3)? != 0 {
                *color = Some([p.u8(at)?, p.u8(at + 1)?, p.u8(at + 2)?]);
            }
        }
        Ok(colors)
    }

    fn parse_skybox(p: &Payload) -> io::Result<Option<Skybox>> {
        let Some(sky) = (match p.u32(LEVEL_SKYBOX)? {
            0 => None,
            at => Some(at as usize),
        }) else {
            return Ok(None);
        };
        let num_vertex = p.u32(sky)? as usize;
        let verts_at = p.ptr(sky + 4, "skybox vertex array")?;
        let vertices = p.array(verts_at, num_vertex, SKY_VERTEX_SIZE, |p, at| {
            let c = p.bytes(at + 8, 3)?;
            Ok(SkyVertex {
                pos: p.svec3(at)?,
                color: [c[0], c[1], c[2]],
            })
        })?;
        let mut segments: [Vec<SkyFace>; 8] = Default::default();
        for (i, segment) in segments.iter_mut().enumerate() {
            let count = p.i16(sky + 8 + i * 2)?.max(0) as usize;
            if count == 0 {
                continue;
            }
            let faces_at = p.ptr(sky + 0x18 + i * 4, "skybox faces")?;
            *segment = p.array(faces_at, count, SKY_FACE_SIZE, |p, at| {
                let mut tri = [0u16; 3];
                for (k, v) in tri.iter_mut().enumerate() {
                    let offset = p.u16(at + k * 2)? as usize;
                    let index = offset / SKY_VERTEX_SIZE;
                    if !offset.is_multiple_of(SKY_VERTEX_SIZE) || index >= num_vertex {
                        return Err(invalid(format!("skybox face vertex offset {offset:#x}")));
                    }
                    *v = index as u16;
                }
                Ok(SkyFace {
                    vertices: tri,
                    ot_offset: p.i16(at + 6)?,
                })
            })?;
        }
        Ok(Some(Skybox { vertices, segments }))
    }

    /// `ST1_CAMERA_PATH`, which a track has if its table has four entries.
    fn parse_fly_in(p: &Payload) -> io::Result<Option<FlyIn>> {
        const ST1_CAMERA_PATH: usize = 3;
        let at = match p.u32(LEVEL_SPAWN_TYPE_1)? {
            0 => return Ok(None),
            at => at as usize,
        };
        if p.u32(at)? as usize <= ST1_CAMERA_PATH {
            return Ok(None);
        }
        let path = match p.u32(at + 4 + 4 * ST1_CAMERA_PATH)? {
            0 => return Ok(None),
            path => path as usize,
        };
        let points = |first: usize, n: usize| -> io::Result<Vec<SVec3>> {
            (0..n).map(|i| p.svec3(first + i * 6)).collect()
        };
        let eye_at = path + FlyIn::TARGET_POINTS * 6;
        Ok(Some(FlyIn {
            target: points(path, FlyIn::TARGET_POINTS)?,
            eye: points(eye_at, FlyIn::EYE_POINTS)?,
        }))
    }

    /// The halfwords of `ST1_SPAWN`: twenty at most. The armadillos take one for each digit a name
    /// can end in, the plants two (a cooldown and a side).
    fn parse_spawn_delays(p: &Payload) -> io::Result<Vec<u16>> {
        const ST1_SPAWN: usize = 1;
        const DIGITS: usize = 20;
        let Some(at) = (match p.u32(LEVEL_SPAWN_TYPE_1)? {
            0 => None,
            at => Some(at as usize),
        }) else {
            return Ok(Vec::new());
        };
        if p.u32(at)? as usize <= ST1_SPAWN {
            return Ok(Vec::new());
        }
        // Most tracks have no such table.
        let delays = match p.u32(at + 4 + 4 * ST1_SPAWN)? {
            0 => return Ok(Vec::new()),
            delays => delays as usize,
        };
        (0..DIGITS)
            .map_while(|i| p.u16(delays + i * 2).ok())
            .map(Ok)
            .collect()
    }

    fn parse_position_paths(p: &Payload) -> io::Result<Vec<Vec<SVec3>>> {
        let count = p.u32(LEVEL_NUM_POSITION_PATHS)? as usize;
        if count == 0 {
            return Ok(Vec::new());
        }
        let at = p.ptr(LEVEL_POSITION_PATHS, "position paths")?;
        p.array(at, count, PATH_ENTRY_SIZE, |p, at| {
            let points = p.u32(at)? as usize;
            if points == 0 {
                return Ok(Vec::new());
            }
            let first = p.ptr(at + 4, "path positions")?;
            p.array(first, points, 6, |p, at| p.svec3(at))
        })
    }

    fn parse_paths(p: &Payload) -> io::Result<Vec<Vec<PosRot>>> {
        let count = p.u32(LEVEL_NUM_PATHS)? as usize;
        if count == 0 {
            return Ok(Vec::new());
        }
        let at = p.ptr(LEVEL_PATHS, "recorded paths")?;
        p.array(at, count, PATH_ENTRY_SIZE, |p, at| {
            let points = p.u32(at)? as usize;
            if points == 0 {
                return Ok(Vec::new());
            }
            let first = p.ptr(at + 4, "path points")?;
            p.array(first, points, POS_ROT_SIZE, |p, at| {
                Ok(PosRot {
                    pos: p.svec3(at)?,
                    rot: p.svec3(at + 6)?,
                })
            })
        })
    }

    fn parse_nav_paths(p: &Payload) -> io::Result<[NavPath; NAV_PATH_COUNT]> {
        let mut paths: [NavPath; NAV_PATH_COUNT] = Default::default();
        let table = p.u32(LEVEL_NAV_TABLE)? as usize;
        if table == 0 {
            return Ok(paths);
        }
        for (i, path) in paths.iter_mut().enumerate() {
            let at = p.u32(table + i * 4)? as usize;
            if at == 0 {
                continue;
            }
            let ramp = |base: usize| -> io::Result<[i16; 0x10]> {
                let mut out = [0; 0x10];
                for (j, v) in out.iter_mut().enumerate() {
                    *v = p.i16(at + base + j * 2)?;
                }
                Ok(out)
            };
            *path = NavPath {
                pos_y_first_node: p.u32(at + 4)? as i32,
                ramp_phys_xz: ramp(0xc)?,
                ramp_phys_y: ramp(0x2c)?,
                frames: Vec::new(),
            };
            if p.u16(at)? != NAV_MAGIC {
                continue;
            }
            let count = p.i16(at + 2)?.max(0) as usize;
            path.frames = p.array(at + NAV_HEADER_SIZE, count, NAV_FRAME_SIZE, |p, at| {
                Ok(NavFrame {
                    pos: p.svec3(at)?,
                    rot: p.bytes(at + 6, 4)?.try_into().unwrap(),
                    dist_to_next_xyz: p.i16(at + 0xa)?,
                    dist_to_next_xz: p.i16(at + 0xc)?,
                    flags: p.u16(at + 0xe)?,
                    path_change_opcode: p.i16(at + 0x10)?,
                    go_back_count: p.u8(at + 0x12)?,
                    special_bits: p.u8(at + 0x13)?,
                })
            })?;
        }
        Ok(paths)
    }

    fn parse_models(p: &Payload) -> io::Result<Vec<u32>> {
        let count = p.u32(LEVEL_NUM_MODELS)? as usize;
        if count == 0 {
            return Ok(Vec::new());
        }
        let at = p.ptr(LEVEL_MODELS, "models")?;
        p.array(at, count, 4, |p, at| p.u32(at))
    }

    fn parse_instances(p: &Payload) -> io::Result<Vec<InstDef>> {
        let count = p.u32(LEVEL_NUM_INSTANCES)? as usize;
        if count == 0 {
            return Ok(Vec::new());
        }
        let at = p.ptr(LEVEL_INSTANCES, "instance definitions")?;
        p.array(at, count, INST_DEF_SIZE, |p, at| {
            let text = |bytes: &[u8]| {
                let len = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                String::from_utf8_lossy(&bytes[..len]).into_owned()
            };
            let model = p.u32(at + 0x10)?;
            Ok(InstDef {
                name: text(p.bytes(at, 0x10)?),
                model,
                model_name: if model == 0 {
                    String::new()
                } else {
                    text(p.bytes(model as usize, 0x10)?)
                },
                scale: p.svec3(at + 0x14)?,
                color_rgba: p.u32(at + 0x1c)?,
                flags: p.u32(at + 0x20)?,
                pos: p.svec3(at + 0x30)?,
                rot: p.svec3(at + 0x36)?,
                model_id: p.u32(at + 0x3c)? as i32,
            })
        })
    }

    /// The hitboxes at `at` (0 = none), up to the entry with a zero flag.
    fn parse_hitboxes(
        p: &Payload,
        at: usize,
        instances_at: usize,
        num_instances: usize,
    ) -> io::Result<Vec<BspHitbox>> {
        let mut hitboxes = Vec::new();
        if at == 0 {
            return Ok(hitboxes);
        }
        while p.u16(at + hitboxes.len() * BSP_SIZE)? != 0 {
            let at = at + hitboxes.len() * BSP_SIZE;
            let inst_def = p.u32(at + 0x1c)? as usize;
            let instance = inst_def
                .checked_sub(instances_at)
                .filter(|off| inst_def != 0 && off % INST_DEF_SIZE == 0)
                .map(|off| off / INST_DEF_SIZE)
                .filter(|&i| i < num_instances);
            hitboxes.push(BspHitbox {
                offset: at as u32,
                flag: p.u16(at)?,
                id: p.i16(at + 2)?,
                bbox: p.bbox(at + 4)?,
                center: p.svec3(at + 0x10)?,
                radius: p.i16(at + 0x16)?,
                instance,
            });
        }
        Ok(hitboxes)
    }

    pub fn parse(file: &DramFile) -> io::Result<Self> {
        let p = Payload(&file.data);

        let mesh = p.ptr(LEVEL_MESH_INFO, "mesh_info")?;
        let num_quads = p.u32(mesh)? as usize;
        let num_verts = p.u32(mesh + 0x4)? as usize;
        let quads_at = p.ptr(mesh + 0xc, "quad block array")?;
        let verts_at = p.ptr(mesh + 0x10, "vertex array")?;
        let bsp_at = p.ptr(mesh + 0x18, "BSP root")?;
        let num_bsp = p.u32(mesh + 0x1c)? as usize;

        let vertices = p.array(verts_at, num_verts, VERTEX_SIZE, |p, at| {
            Ok(LevVertex {
                pos: p.svec3(at)?,
                flags: p.u16(at + 6)?,
                color_hi: p.bytes(at + 8, 4)?.try_into().unwrap(),
                color_lo: p.bytes(at + 0xc, 4)?.try_into().unwrap(),
            })
        })?;

        let quad_blocks = p.array(quads_at, num_quads, QUAD_BLOCK_SIZE, |p, at| {
            let mut vertex_index = [0u16; 9];
            for (i, v) in vertex_index.iter_mut().enumerate() {
                *v = p.u16(at + i * 2)?;
            }
            let mut texture_mid = [0u32; 4];
            for (i, t) in texture_mid.iter_mut().enumerate() {
                *t = p.u32(at + 0x1c + i * 4)?;
            }
            let mut tri_normal_vec_dividend = [0i16; 10];
            for (i, d) in tri_normal_vec_dividend.iter_mut().enumerate() {
                *d = p.i16(at + 0x48 + i * 2)?;
            }
            Ok(QuadBlock {
                vertex_index,
                flags: p.u16(at + 0x12)?,
                draw_order_low: p.u32(at + 0x14)?,
                draw_order_high: p.u32(at + 0x18)?,
                texture_mid,
                bbox: p.bbox(at + 0x2c)?,
                terrain_type: p.u8(at + 0x38)?,
                weather_intensity: p.u8(at + 0x39)?,
                weather_vanish_rate: p.u8(at + 0x3a)?,
                mul_norm_vec_y: p.u8(at + 0x3b)? as i8,
                block_id: p.i16(at + 0x3c)?,
                checkpoint_index: p.u8(at + 0x3e)?,
                tri_normal_vec_bit_shift: p.u8(at + 0x3f)? as i8,
                texture_low: p.u32(at + 0x40)?,
                pvs: p.u32(at + 0x44)?,
                tri_normal_vec_dividend,
            })
        })?;

        let instances_at = p.u32(LEVEL_INSTANCES)? as usize;
        let num_instances = p.u32(LEVEL_NUM_INSTANCES)? as usize;
        let bsp = p.array(bsp_at, num_bsp, BSP_SIZE, |p, at| {
            let flag = p.u16(at)?;
            let kind = if flag & 1 == 0 {
                let mut axis = [0i16; 4];
                let mut children = [BspChild::None; 4];
                for i in 0..4 {
                    axis[i] = p.i16(at + 0x10 + i * 2)?;
                    children[i] = BspChild::decode(p.u16(at + 0x18 + i * 2)?);
                }
                BspKind::Branch { axis, children }
            } else {
                let num = p.u32(at + 0x18)? as usize;
                let first = match p.u32(at + 0x1c)? as usize {
                    0 => 0,
                    off if off >= quads_at && (off - quads_at) % QUAD_BLOCK_SIZE == 0 => {
                        (off - quads_at) / QUAD_BLOCK_SIZE
                    }
                    off => {
                        return Err(invalid(format!(
                            "BSP leaf quad pointer {off:#x} is not a quad block"
                        )));
                    }
                };
                BspKind::Leaf {
                    quad_blocks: first..first + num,
                    hitboxes: Self::parse_hitboxes(
                        p,
                        p.u32(at + 0x14)? as usize,
                        instances_at,
                        num_instances,
                    )?,
                }
            };
            Ok(BspNode {
                flag,
                id: p.i16(at + 2)?,
                bbox: p.bbox(at + 4)?,
                kind,
            })
        })?;

        let mut driver_spawns = [SpawnPoint {
            pos: SVec3::default(),
            rot: SVec3::default(),
        }; 8];
        for (i, s) in driver_spawns.iter_mut().enumerate() {
            let at = LEVEL_DRIVER_SPAWN + i * 12;
            *s = SpawnPoint {
                pos: p.svec3(at)?,
                rot: p.svec3(at + 6)?,
            };
        }

        let restart_count = p.u32(LEVEL_RESTART_COUNT)? as usize;
        let checkpoint = |p: &Payload, at: usize| -> io::Result<CheckpointNode> {
            Ok(CheckpointNode {
                pos: p.svec3(at)?,
                dist_to_finish: p.u16(at + 6)?,
                next_forward: p.u8(at + 8)?,
                next_left: p.u8(at + 9)?,
                next_backward: p.u8(at + 10)?,
                next_right: p.u8(at + 11)?,
            })
        };
        let (restart_points, restart_point_past_end) = if restart_count == 0 {
            (Vec::new(), None)
        } else {
            let at = p.ptr(LEVEL_RESTART_PTR, "restart points")?;
            (
                p.array(at, restart_count, CHECKPOINT_SIZE, checkpoint)?,
                checkpoint(&p, at + restart_count * CHECKPOINT_SIZE).ok(),
            )
        };

        let rain = LEVEL_RAIN_BUFFER;
        let rain_buffer = RainBuffer {
            num_particles_curr: p.u32(rain)? as i32,
            num_particles_max: p.i16(rain + 0x4)?,
            vanish_rate: p.i16(rain + 0x6)?,
            scroll_xy: p.u32(rain + 0x8)?,
            scroll_z: p.u32(rain + 0xc)? as i32,
            velocity_xy: p.u32(rain + 0x10)?,
            velocity_z: p.u32(rain + 0x14)? as i32,
            color_top: p.u32(rain + 0x20)?,
            color_bottom: p.u32(rain + 0x24)?,
            fill_mode: p.u32(rain + 0x28)?,
            offset_ot: p.u32(rain + 0x2c)? as i32,
        };

        Ok(Self {
            rain_buffer,
            instances: Self::parse_instances(&p)?,
            models: Self::parse_models(&p)?,
            spawn_delays: Self::parse_spawn_delays(&p)?,
            fly_in: Self::parse_fly_in(&p)?,
            position_paths: Self::parse_position_paths(&p)?,
            paths: Self::parse_paths(&p)?,
            skybox: Self::parse_skybox(&p)?,
            clear_colors: Self::parse_clear_colors(&p)?,
            background: [
                p.u8(LEVEL_BACKGROUND)?,
                p.u8(LEVEL_BACKGROUND + 1)?,
                p.u8(LEVEL_BACKGROUND + 2)?,
            ],
            quad_blocks,
            vertices,
            bsp,
            driver_spawns,
            restart_points,
            restart_point_past_end,
            nav_paths: Self::parse_nav_paths(&p)?,
            water: Water::parse(&file.data, verts_at, num_verts)?,
            scenery: Scenery::parse(&file.data, verts_at, num_verts)?,
            config_flags: p.u32(LEVEL_CONFIG_FLAGS)?,
            glow: Self::parse_glow(&p)?,
            jump_vertical_speed_cap: p.u8(LEVEL_JUMP_SPEED_CAP)?,
            split_lines: [p.i16(LEVEL_SPLIT_LINES)?, p.i16(LEVEL_SPLIT_LINES + 2)?],
        })
    }
}
