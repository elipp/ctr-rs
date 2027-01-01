//! Not retail, and no rule of the race: `CTR_CRATE_ROWS=<1 to 128>` puts up to that many more rows
//! of weapon crates on a level, for videos of many karts. Whoever sims the race must have it set
//! alike, a `.race` file's replay too (the file doesn't tell). `net::ALPN` keeps clients that
//! differ in it apart.

use std::sync::LazyLock;

use coll::Collision;
use loader::lev::{BspChild, BspHitbox, BspKind, InstDef, Level, NavFrame, SVec3};

use crate::grid::{self, P};

/// `PU_RANDOM_CRATE`
const WEAPON_CRATE: i32 = 8;
/// As far apart as in Coco Park's rows.
const LANE: i64 = 380;
const LANES: i64 = 4;
/// How far a crate's middle stays from the edge of the road: its hitbox's radius is 76.
const EDGE: i64 = 110;
/// How high over the ground levels put their crates.
const LIFT: i64 = 15;
/// How far the hitbox's center is over the instance.
const CENTER: i64 = 48;
/// A row this close to a crate that is there already is left out.
const APART: i64 = 1000;

/// `CTR_CRATE_ROWS`, if set.
pub fn asked() -> Option<u8> {
    static ASKED: LazyLock<Option<u8>> = LazyLock::new(|| {
        let rows = std::env::var("CTR_CRATE_ROWS").ok()?.parse().ok()?;
        (1..=128).contains(&rows).then_some(rows)
    });
    *ASKED
}

/// Adds the crates of `rows` rows, evenly apart along the middle bot path, each across the road.
/// Returns how many: none on a level with no weapon crate to copy, or no bot path. All integers,
/// so that every client has the same.
///
/// On a level `lev_init_all` has been over, before its `Objects` are made.
pub fn add(level: &mut Level, rows: u8) -> usize {
    let Some((crate_def, hitbox)) = template(level) else {
        return 0;
    };
    let spots = spots(level, rows);
    // Hitboxes are told apart by their offset in the file: these are past all of it.
    let mut offset = hitboxes(level).map(|h| h.offset).max().unwrap_or(0);
    let parents = parents(level);
    for &(pos, leaf) in &spots {
        let instance = level.instances.len();
        level.instances.push(InstDef {
            pos,
            rot: SVec3::default(),
            ..crate_def.clone()
        });
        offset += 0x20;
        let center = SVec3 {
            y: pos.y + CENTER as i16,
            ..pos
        };
        let r = hitbox.radius;
        let mut bbox = hitbox.bbox;
        bbox.min = SVec3 { x: center.x - r, y: center.y - r, z: center.z - r };
        bbox.max = SVec3 { x: center.x + r, y: center.y + r, z: center.z + r };
        if let BspKind::Leaf { hitboxes, .. } = &mut level.bsp[leaf].kind {
            hitboxes.push(BspHitbox {
                offset,
                bbox,
                center,
                instance: Some(instance),
                ..hitbox.clone()
            });
        }
        // Like retail's: in one leaf, which is grown to hold it. Its branches too, or a search for
        // something above the ground would not come to it.
        let mut node = Some(leaf);
        while let Some(i) = node {
            let b = &mut level.bsp[i].bbox;
            b.min.x = b.min.x.min(bbox.min.x);
            b.min.y = b.min.y.min(bbox.min.y);
            b.min.z = b.min.z.min(bbox.min.z);
            b.max.x = b.max.x.max(bbox.max.x);
            b.max.y = b.max.y.max(bbox.max.y);
            b.max.z = b.max.z.max(bbox.max.z);
            node = parents[i];
        }
    }
    spots.len()
}

fn hitboxes(level: &Level) -> impl Iterator<Item = &BspHitbox> {
    level.bsp.iter().flat_map(|node| match &node.kind {
        BspKind::Leaf { hitboxes, .. } => hitboxes.as_slice(),
        BspKind::Branch { .. } => &[],
    })
}

/// A weapon crate of the level that can be hit, and its hitbox.
fn template(level: &Level) -> Option<(InstDef, BspHitbox)> {
    hitboxes(level).find_map(|hitbox| {
        let def = &level.instances[hitbox.instance?];
        (def.model_id == WEAPON_CRATE && def.flags & coll::instance::DRAW_COLLISION_MASK != 0)
            .then(|| (def.clone(), hitbox.clone()))
    })
}

/// The branch each node of the BSP hangs off.
fn parents(level: &Level) -> Vec<Option<usize>> {
    let mut parents = vec![None; level.bsp.len()];
    for (i, node) in level.bsp.iter().enumerate() {
        if let BspKind::Branch { children, .. } = &node.kind {
            // (`coll::search_bsp` goes to the first two only.)
            for child in &children[..2] {
                if let BspChild::Branch(c) | BspChild::Leaf(c) = *child {
                    parents[c as usize] = Some(i);
                }
            }
        }
    }
    parents
}

/// Where the crates go, and the BSP leaf of the ground under each.
fn spots(level: &Level, rows: u8) -> Vec<(SVec3, usize)> {
    let mut spots = Vec::new();
    let Some(path) = grid::middle_path(level) else {
        return spots;
    };
    let there: Vec<P> = (level.instances.iter())
        .filter(|i| matches!(i.model_id, 7 | WEAPON_CRATE))
        .map(|i| grid::point(i.pos))
        .collect();
    let steps: Vec<(P, P)> = (0..path.len())
        .map(|i| (grid::point(path[i].pos), grid::point(path[(i + 1) % path.len()].pos)))
        .collect();
    let length: i64 = steps.iter().map(|&(a, b)| grid::flat_distance(a, b)).sum();
    let mut coll = Collision::default();
    let mut gone = 0;
    let mut row = 0;
    for (i, &(a, b)) in steps.iter().enumerate() {
        let step = grid::flat_distance(a, b);
        while row < i64::from(rows) && length * row / i64::from(rows) < gone + step {
            let along = length * row / i64::from(rows) - gone;
            row += 1;
            let at: P = std::array::from_fn(|k| a[k] + (b[k] - a[k]) * along / step);
            let flags = path[i].flags | path[(i + 1) % path.len()].flags;
            if flags & NavFrame::KILL_PLANE != 0
                || there.iter().any(|&c| {
                    grid::flat_distance(c, at) < APART && (c[1] - at[1]).abs() < grid::OTHER_ROAD
                })
            {
                continue;
            }
            let side = [-(b[2] - a[2]) * 0x1000 / step, (b[0] - a[0]) * 0x1000 / step];
            // (None where the path is in the air.)
            let Some((y, _)) = grid::ground(&mut coll, level, at, 0x80) else {
                continue;
            };
            let middle = [at[0], y, at[2]];
            let low = EDGE - grid::road_width(&mut coll, level, middle, side.map(|v| -v));
            let high = grid::road_width(&mut coll, level, middle, side) - EDGE;
            if high < low {
                continue;
            }
            let lanes = LANES.min(1 + (high - low) / LANE);
            let first = (low + high - (lanes - 1) * LANE) / 2;
            for lane in 0..lanes {
                let p = grid::across(middle, side, first + lane * LANE);
                let Some((y, quad)) = grid::ground(&mut coll, level, p, grid::OTHER_ROAD) else {
                    continue;
                };
                let leaf = level.bsp.iter().position(|node| {
                    matches!(&node.kind, BspKind::Leaf { quad_blocks, .. }
                        if quad_blocks.contains(&(quad as usize)))
                });
                if let Some(leaf) = leaf {
                    // (In range: the road was hit there.)
                    let pos = SVec3 { x: p[0] as i16, y: (y + LIFT) as i16, z: p[2] as i16 };
                    spots.push((pos, leaf));
                }
            }
        }
        gone += step;
    }
    spots
}
