//! A map as the sim races on it. Shared by the client's scene, its personal-best replays and the
//! leaderboard's verifier: anything here that the sim reads must come out the same for all of
//! them, or a run re-times differently off the scene.

use instance::lev_init::{LevMode, lev_init_all};
use loader::dram::DramFile;
use loader::lev::Level;
use loader::model::Model;
use loader::nav_amend::Amendments;
use loader::vram::VramImage;
use map::Map;

pub struct SimLevel<'a> {
    pub level: Level,
    pub dram: &'a DramFile,
    pub vram: &'a [VramImage],
    /// Bot path amendments that didn't apply: the caller logs them.
    pub left_out: Vec<String>,
}

/// The level a race of `mode` on `map` (track number `track`) runs on. A relic race and a time
/// trial are on the map's relic LEV where it has one (`Map::relic`), as retail's `levelLOD` 8 is
/// for both (`LOAD_TenStages`).
pub fn sim_level(map: &Map, track: u32, mode: LevMode) -> SimLevel<'_> {
    let (level, dram, vram) = lev(map, mode);
    let mut level = level.clone();
    lev_init_all(&mut level.instances, mode);
    let left_out = Amendments::builtin().apply(track, &mut level.nav_paths);
    SimLevel {
        level,
        dram,
        vram,
        left_out,
    }
}

fn lev(map: &Map, mode: LevMode) -> (&Level, &DramFile, &[VramImage]) {
    match (&map.relic, mode) {
        (Some(r), LevMode::Relic | LevMode::TimeTrial) => (&r.level, &r.dram, &r.vram),
        _ => (&map.level, &map.dram, &map.vram),
    }
}

/// What a solo board is keyed by (and its seed made of): a hash of what the sim reads of the LEV
/// a race of `mode` on `map` runs on, so that what only the renderer or the sound reads (the sky,
/// textures, audio) can change without moving the boards and the personal bests. A field of
/// `Level` is in here iff a sim crate reads it. `Map::hash` is still what a sent map is checked
/// by. Changing what goes in moves every board: `realm-server migrate` and `pb::moved_maps`.
pub fn board_hash(map: &Map, mode: LevMode) -> u64 {
    let (l, dram, _) = lev(map, mode);
    let read = (
        (&l.instances, &l.spawn_delays, &l.fly_in, &l.position_paths, &l.paths),
        (&l.quad_blocks, &l.vertices, &l.bsp),
        (&l.driver_spawns, &l.restart_points, &l.restart_point_past_end, &l.nav_paths),
        (l.config_flags, l.jump_vertical_speed_cap, l.split_lines),
        dram,
    );
    map::fnv1a(&bitcode::serialize(&read).expect("a level encodes"))
}

/// The track number the client gives `map`: the game's track it stands in for, or its own id.
pub fn track_of(map: &Map) -> std::io::Result<u32> {
    match map::builtin::level_of(&map.name) {
        Some(level) => Ok(level.0),
        None => map.id(),
    }
}

/// The frames of the first eight animations of a kart `model` (`Driver::animNumFrames`).
pub fn anim_num_frames(model: &Model) -> [u16; 8] {
    let mut frames = [0; 8];
    for (n, anim) in frames.iter_mut().zip(&model.headers[0].animations) {
        *n = anim.num_frames;
    }
    frames
}

/// [`anim_num_frames`] of every character's kart (`GAME_CHARACTER_IDS` order), as the retail
/// disc's hi models have them: for whoever replays runs without the models (the leaderboard).
/// `tests/anim_frames.rs` checks them against the disc.
pub const ANIM_NUM_FRAMES: [[u16; 8]; loader::source::CHARACTERS as usize] = {
    const KART: [u16; 8] = [21, 7, 15, 4, 0, 0, 0, 0];
    const OXIDE: [u16; 8] = [21, 1, 1, 1, 0, 0, 0, 0];
    [
        KART, KART, KART, KART, KART, KART, KART, KART, KART, KART, KART, KART, KART, KART, KART,
        OXIDE,
    ]
};

#[cfg(test)]
mod tests {
    use loader::lev::SpawnPoint;

    use super::*;

    fn level() -> Level {
        let spawn = SpawnPoint {
            pos: Default::default(),
            rot: Default::default(),
        };
        Level {
            rain_buffer: Default::default(),
            instances: Vec::new(),
            models: Vec::new(),
            spawn_delays: vec![1, 2],
            fly_in: None,
            position_paths: Vec::new(),
            paths: Vec::new(),
            skybox: None,
            clear_colors: [None; 3],
            background: [0; 3],
            quad_blocks: Vec::new(),
            vertices: Vec::new(),
            bsp: Vec::new(),
            driver_spawns: [spawn; 8],
            restart_points: Vec::new(),
            restart_point_past_end: None,
            nav_paths: Default::default(),
            water: Default::default(),
            scenery: Default::default(),
            config_flags: 2,
            glow: Default::default(),
            jump_vertical_speed_cap: 3,
            split_lines: [5, -6],
        }
    }

    fn dram(byte: u8) -> DramFile {
        let file: Vec<u8> = (-1i32).to_le_bytes().into_iter().chain([byte, 2, 3, 4]).collect();
        DramFile::parse(&file).unwrap()
    }

    fn map() -> Map {
        Map {
            name: "tiny".into(),
            level: level(),
            dram: dram(1),
            vram: Vec::new(),
            audio: None,
            relic: None,
        }
    }

    fn solo(map: &Map) -> u64 {
        board_hash(map, LevMode::TimeTrial)
    }

    #[test]
    fn what_only_is_drawn_keeps_the_board() {
        let before = map();
        let mut after = map();
        after.name = "renamed".into();
        after.level.clear_colors = [Some([1, 2, 3]), None, Some([4, 5, 6])];
        after.level.background = [7, 8, 9];
        after.level.rain_buffer.num_particles_max = 40;
        after.vram = vec![VramImage { x: 1, y: 2, w: 1, h: 1, pixels: vec![9, 8] }];
        assert_ne!(after.hash().unwrap(), before.hash().unwrap());
        assert_eq!(solo(&after), solo(&before));
    }

    #[test]
    fn what_the_sim_reads_moves_the_board() {
        let before = solo(&map());
        let changes: [fn(&mut Map); 4] = [
            |m| m.level.config_flags ^= 2,
            |m| m.level.spawn_delays.push(3),
            |m| m.level.split_lines[0] += 1,
            |m| m.dram = dram(9),
        ];
        for change in changes {
            let mut after = map();
            change(&mut after);
            assert_ne!(solo(&after), before);
        }
    }

    #[test]
    fn a_solo_board_is_of_the_relic_lev() {
        let mut with_relic = map();
        with_relic.relic = Some(Box::new(map::Relic {
            level: Level { jump_vertical_speed_cap: 9, ..level() },
            dram: dram(1),
            vram: Vec::new(),
        }));
        let relic = solo(&with_relic);
        assert_ne!(relic, solo(&map()));
        assert_eq!(board_hash(&with_relic, LevMode::Relic), relic);
        // (The 1P level is not what a solo race is on, so it doesn't name the board.)
        with_relic.level.config_flags ^= 2;
        assert_eq!(solo(&with_relic), relic);
    }
}
