//! Which `driver_spawns` point each driver starts on: `BOTS_Adv_AdjustDifficulty` copies a
//! table of `data.kartSpawnOrder` into `sdata->kartSpawnOrderArray` by game mode, and
//! `VehBirth_TeleportSelf` then reads `DriverSpawn[order[driverID]]`.
//!
//! A level has eight of those points. The karts past the eighth (not retail) start in rows behind
//! them, which [`behind`] finds room for.

use coll::Collision;
use loader::lev::{Level, NavFrame, SVec3, quad_flags};

/// The words of `data.kartSpawnOrder`, a byte per driver (little endian, as on the PSX).
mod table {
    pub const VS_2P: [u32; 2] = [0x0402_0100, 0x0703_0605];
    pub const VS_3P_4P: [u32; 2] = [0x0302_0100, 0x0706_0504];
    pub const TIME_TRIAL: [u32; 2] = [0x0300_0201, 0x0706_0504];
    pub const DEFAULT: [u32; 2] = [0x0302_0100, 0x0706_0504];
}

/// The `gameMode1` flags that pick a table, in the order the reference tests them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridMode {
    /// `RELIC_RACE` or `TIME_TRIAL`: the lone kart starts in the middle of the track.
    TimeTrial,
    CrystalChallenge,
    BossChallenge,
    /// `ADVENTURE_CUP` with `cupID == 4`.
    PurpleCup,
    /// Any other adventure mode race: the array keeps what it had.
    Adventure,
    /// Everything else: arcade races, versus and battle.
    Arcade,
}

/// `driver id -> index into driver_spawns`.
pub type SpawnOrder = [u8; 8];

fn bytes(words: [u32; 2]) -> SpawnOrder {
    let [a, b] = words.map(u32::to_le_bytes);
    [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]]
}

/// The order at the start of a race or of a cup (`cup.trackIndex == 0`), as the reference
/// fills it: the versus tables by player count first, then the mode's table over them.
///
/// `previous` is the array as it was, which only an adventure race that has no table of its own
/// leaves in place.
pub fn spawn_order(mode: GridMode, players: usize, previous: SpawnOrder) -> SpawnOrder {
    let mut order = previous;
    if players == 2 {
        order = bytes(table::VS_2P);
    } else if players > 2 {
        order = bytes(table::VS_3P_4P);
    }
    match mode {
        GridMode::TimeTrial => bytes(table::TIME_TRIAL),
        GridMode::CrystalChallenge | GridMode::BossChallenge | GridMode::PurpleCup => {
            bytes(table::DEFAULT)
        }
        GridMode::Adventure => order,
        // `else if ((gameMode1 & ADVENTURE_MODE) == 0)`: this replaces the versus tables
        // above, so versus starts in driver order too.
        GridMode::Arcade => bytes(table::DEFAULT),
    }
}

/// The later races of a cup (`MainGameEnd`): the driver who came `n`th starts on spawn `n`.
pub fn spawn_order_from_ranks(ranks: [u8; 8]) -> SpawnOrder {
    ranks
}

/// The karts of retail's grid.
pub const RETAIL_KARTS: usize = 8;

/// `place` (from 0) among `racers`, as the place among eight it is most like, for what retail has
/// a table by place for. The first is only like the first, and the last is like the last. Up to
/// eight racers it is `place` itself.
pub fn place_of_eight(place: usize, racers: usize) -> usize {
    if racers <= RETAIL_KARTS {
        place
    } else {
        (place * (RETAIL_KARTS - 1)).div_ceil(racers - 1).min(RETAIL_KARTS - 1)
    }
}

/// Where a kart starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Start {
    pub pos: SVec3,
    /// `rotCurr`
    pub rot: [i16; 3],
}

impl Start {
    /// The start in `place`: one of the level's own, or of the rows `behind` them. If those have
    /// too few it is one of the level's again, where the karts push each other apart.
    pub fn of(level: &Level, behind: &[Start], place: usize) -> Start {
        if let Some(&start) = place.checked_sub(RETAIL_KARTS).and_then(|i| behind.get(i)) {
            return start;
        }
        let spawn = &level.driver_spawns[place % RETAIL_KARTS];
        Start {
            pos: spawn.pos,
            rot: [
                spawn.rot.x,
                ((spawn.rot.y as i32 + 0x400) & 0xfff) as i16,
                spawn.rot.z,
            ],
        }
    }
}

/// The lanes and the rows are as far apart as on retail's grids.
const LANE: i64 = 190;
const ROW: i64 = 250;
const LANES: i64 = 4;
/// How far a kart stays from the edge of the road.
const EDGE: i64 = 80;
/// The road is looked over in steps of this, out to [`REACH`] either way from the bot path. It
/// ends where it rises or drops by more than [`STEP_RISE`] in one.
const STEP: i64 = 32;
const STEP_RISE: i64 = 22;
const REACH: i64 = 700;
/// How high over the road a wall is looked for.
const WALL_HEIGHT: i64 = 48;
/// The rows this close behind the grid keep to its middle, the others to the bot path.
const NEAR_GRID: i64 = 600;
/// No two starts are closer than this, where the rows of a tight bend fan into each other.
const APART: i64 = 130;
/// Further than this above or below is another road.
pub(crate) const OTHER_ROAD: i64 = 300;

pub(crate) type P = [i64; 3];

pub(crate) fn point(p: SVec3) -> P {
    [p.x, p.y, p.z].map(i64::from)
}

/// What the segment `from`..`to` hits first of the quad blocks without any of the flags `but`:
/// where, and the block.
fn cast(coll: &mut Collision, level: &Level, from: P, to: P, but: u16) -> Option<(P, u32)> {
    let vec = |p: P| {
        let [x, y, z] = p.map(|v| i16::try_from(v).ok());
        Some(SVec3 { x: x?, y: y?, z: z? })
    };
    let q = &mut coll.sps.quad_block_coll;
    q.quad_flags_wanted = (quad_flags::GROUND | quad_flags::COLLISION_SURFACE) as u32;
    q.quad_flags_ignored = but as u32;
    q.search_flags = coll::search_flags::HIGH_LOD;
    coll.search_quadblocks(level, vec(to)?, vec(from)?, 0);
    if coll.sps.did_touch_quadblock == 0 {
        return None;
    }
    let quad = coll.sps.hit.quad?;
    Some((point(coll.sps.quad_block_coll.hit_pos), quad))
}

/// The height of the road within `reach` of `p`, above or below, and its quad block. None over a
/// kill plane too.
pub(crate) fn ground(coll: &mut Collision, level: &Level, p: P, reach: i64) -> Option<(i64, u32)> {
    let [x, y, z] = p;
    cast(coll, level, [x, y + reach, z], [x, y - reach, z], 0)
        .filter(|&(_, quad)| level.quad_blocks[quad as usize].flags & quad_flags::KILL_PLANE == 0)
        .map(|(hit, quad)| (hit[1], quad))
}

fn road(coll: &mut Collision, level: &Level, p: P, reach: i64) -> Option<i64> {
    ground(coll, level, p, reach).map(|(y, _)| y)
}

/// The bot path the grid goes back along: the middle one, if the level has it.
pub(crate) fn middle_path(level: &Level) -> Option<&[NavFrame]> {
    [1, 0, 2]
        .map(|i| level.nav_paths[i].frames.as_slice())
        .into_iter()
        .find(|f| f.len() > 1)
}

/// How far the road goes from `at` (on it) along `side` (0x1000 long), up to [`REACH`].
pub(crate) fn road_width(coll: &mut Collision, level: &Level, at: P, side: [i64; 2]) -> i64 {
    let mut out = 0;
    let mut here = at;
    while out < REACH {
        let next = across(at, side, out + STEP);
        let Some(y) = road(coll, level, [next[0], here[1], next[2]], STEP * 2) else {
            break;
        };
        let next = [next[0], y, next[2]];
        let raised = |p: P| [p[0], p[1] + WALL_HEIGHT, p[2]];
        let open = quad_flags::NO_COLLISION_RESPONSE | quad_flags::TRIGGER;
        if (y - here[1]).abs() > STEP_RISE
            || cast(coll, level, raised(here), raised(next), open).is_some()
        {
            break;
        }
        out += STEP;
        here = next;
    }
    out
}

/// `at` moved `by` along `side`.
pub(crate) fn across(at: P, side: [i64; 2], by: i64) -> P {
    [at[0] + side[0] * by / 0x1000, at[1], at[2] + side[1] * by / 0x1000]
}

pub(crate) fn flat_distance(a: P, b: P) -> i64 {
    ((a[0] - b[0]).pow(2) + (a[2] - b[2]).pow(2)).isqrt()
}

/// The point of the loop `frames` nearest to `p`, and the frame it comes after.
fn nearest(frames: &[NavFrame], p: P) -> (usize, P) {
    let near = |i: usize| {
        let (a, b) = (point(frames[i].pos), point(frames[(i + 1) % frames.len()].pos));
        let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
        let len2 = (dx * dx + dz * dz).max(1);
        let t = ((p[0] - a[0]) * dx + (p[2] - a[2]) * dz).clamp(0, len2);
        std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t / len2)
    };
    let off = |q: P| (0..3).map(|k| (q[k] - p[k]).pow(2)).sum::<i64>();
    (0..frames.len())
        .map(|i| (i, near(i)))
        .min_by_key(|&(_, q)| off(q))
        .expect("a path has frames")
}

/// The frame of the loop `frames` that a kart at `pos` (level units) goes for: the first ahead of
/// it that it is not already at.
pub(crate) fn frame_ahead(frames: &[NavFrame], pos: SVec3) -> usize {
    let p = point(pos);
    let next = (nearest(frames, p).0 + 1) % frames.len();
    if flat_distance(p, point(frames[next].pos)) < APART {
        (next + 1) % frames.len()
    } else {
        next
    }
}

/// `count` starts behind the level's own, the nearest first: rows of up to four, as many as the
/// road is wide enough for, back along the middle bot path. A row that would be over a gap is
/// left out. Fewer than `count` if the level has no bot path, or is full.
///
/// All of it is integers, so that every client has the same grid.
pub fn behind(level: &Level, count: usize) -> Vec<Start> {
    let mut starts: Vec<Start> = Vec::with_capacity(count);
    let Some(path) = middle_path(level) else {
        return starts;
    };
    if count == 0 {
        return starts;
    }
    let mut coll = Collision::default();
    let rear = &level.driver_spawns[RETAIL_KARTS / 2..];
    let grid: P = std::array::from_fn(|k| {
        rear.iter().map(|s| point(s.pos)[k]).sum::<i64>() / rear.len() as i64
    });
    let mut taken: Vec<P> = level.driver_spawns.iter().map(|s| point(s.pos)).collect();

    let (mut frame, mut at) = nearest(path, grid);
    // How far it is back to the next row, how far back `at` is, and the frames gone past.
    let (mut left, mut back, mut passed) = (ROW, 0, 0);
    while starts.len() < count && passed < path.len() {
        let a = point(path[frame].pos);
        let step = flat_distance(at, a);
        if step < left {
            (left, back, at) = (left - step, back + step, a);
            frame = (frame + path.len() - 1) % path.len();
            passed += 1;
            continue;
        }
        at = std::array::from_fn(|k| at[k] + (a[k] - at[k]) * left / step);
        back += left;
        left = ROW;

        let next = &path[(frame + 1) % path.len()];
        let b = point(next.pos);
        let length = flat_distance(a, b).max(1);
        let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
        let side = [-dz * 0x1000 / length, dx * 0x1000 / length];
        if (path[frame].flags | next.flags) & NavFrame::KILL_PLANE != 0 {
            continue;
        }
        let Some(y) = road(&mut coll, level, at, 0x80) else {
            continue;
        };
        let middle = [at[0], y, at[2]];
        let mut low = EDGE - road_width(&mut coll, level, middle, side.map(|v| -v));
        let mut high = road_width(&mut coll, level, middle, side) - EDGE;
        if high < low {
            (low, high) = (0, 0);
        }
        let lanes = LANES.min(1 + (high - low) / LANE);
        let width = (lanes - 1) * LANE;
        let wanted = if back < NEAR_GRID {
            ((grid[0] - at[0]) * side[0] + (grid[2] - at[2]) * side[1]) / 0x1000
        } else {
            0
        };
        let first = (wanted - width / 2).clamp(low, high - width);
        let angle = (math::ratan2(dx as i32, dz as i32) & 0xfff) as i16;
        for lane in 0..lanes {
            let [x, _, z] = across(middle, side, first + lane * LANE);
            let Some(y) = road(&mut coll, level, [x, y, z], OTHER_ROAD) else {
                continue;
            };
            let p = [x, y, z];
            let free = |t: &P| flat_distance(*t, p) >= APART || (t[1] - y).abs() > OTHER_ROAD;
            if starts.len() < count && taken.iter().all(free) {
                taken.push(p);
                starts.push(Start {
                    // (In range: the road was hit there.)
                    pos: SVec3 {
                        x: x as i16,
                        y: y as i16,
                        z: z as i16,
                    },
                    rot: [0, angle, 0],
                });
            }
        }
    }
    starts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_of_many_is_like_one_of_eight() {
        let places = |racers| (0..racers).map(|p| place_of_eight(p, racers)).collect::<Vec<_>>();
        assert_eq!(places(8), [0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(places(5), [0, 1, 2, 3, 4]);
        assert_eq!(places(16), [0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 7]);
        let many = places(128);
        assert_eq!((many[0], many[1], many[127]), (0, 1, 7));
    }

    #[test]
    fn tables_decode_to_driver_order() {
        let identity = [0, 1, 2, 3, 4, 5, 6, 7];
        assert_eq!(spawn_order(GridMode::Arcade, 8, [0; 8]), identity);
        assert_eq!(
            spawn_order(GridMode::TimeTrial, 1, [0; 8]),
            [1, 2, 0, 3, 4, 5, 6, 7]
        );
        assert_eq!(bytes(table::VS_2P), [0, 1, 2, 4, 5, 6, 3, 7]);
    }

    #[test]
    fn arcade_overrides_the_versus_tables() {
        assert_eq!(
            spawn_order(GridMode::Arcade, 2, [0; 8]),
            [0, 1, 2, 3, 4, 5, 6, 7]
        );
        assert_eq!(
            spawn_order(GridMode::Adventure, 2, [0; 8]),
            [0, 1, 2, 4, 5, 6, 3, 7]
        );
        assert_eq!(spawn_order(GridMode::Adventure, 1, [9; 8]), [9; 8]);
    }
}
