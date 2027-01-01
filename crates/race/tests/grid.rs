//! Grids of more karts than the levels have starts for, on the game's tracks. Skipped without the
//! disc image.

#[path = "../../loader/tests/common/mod.rs"]
mod common;

use instance::Objects;
use loader::bigindex::{BigIndex, LevFile, Lod};
use loader::dram::DramFile;
use loader::lev::Level;
use loader::level::LevelId;
use race::{CAPACITY, KartSpec, Pad, RACING_TRACKS, Race};
use vehicle::bot::{Setup, difficulty_level};
use vehicle::{actions, buttons, grid};

fn level(id: u32) -> Option<(Level, Objects)> {
    let mut b = common::open_bigfile()?;
    let idx = BigIndex::level(LevelId(id), Lod::OnePlayer, LevFile::Lev);
    let dram = DramFile::parse(&b.big.read(&mut b.disc, idx.get()).unwrap()).unwrap();
    let level = Level::parse(&dram).unwrap();
    let objects = Objects::new(&level, &dram, Default::default());
    Some((level, objects))
}

fn spec(character: usize) -> KartSpec {
    KartSpec {
        character: character % 15,
        anim_num_frames: [0; 8],
        bot: false,
        line: None,
    }
}

#[test]
fn needs_disc_every_track_has_room_for_all() {
    for id in 0..RACING_TRACKS {
        let Some((level, objects)) = level(id) else {
            return;
        };
        let count = CAPACITY - grid::RETAIL_KARTS;
        let behind = grid::behind(&level, count);
        assert_eq!(behind.len(), count, "track {id}");
        // The nearest are the same however many are asked for.
        assert_eq!(grid::behind(&level, 8), behind[..8], "track {id}");
        let race = Race::new(&level, objects, &vec![spec(0); CAPACITY], true);
        // (Not the level's own starts: retail's probe ends 0x80 below them, just short of the road
        // under two of Tiger Temple's. Those karts are put where it ends, which is on the road.)
        for (slot, kart) in race.karts.iter().enumerate().skip(grid::RETAIL_KARTS) {
            assert!(kart.driver.last_valid.is_some(), "track {id}: {slot} is on no road");
        }
    }
}

/// Every kart drives off: a pad that holds the gas for a moment moves it forward along the track.
#[test]
fn needs_disc_the_rows_face_along_the_track() {
    for id in 0..RACING_TRACKS {
        let Some((level, objects)) = level(id) else {
            return;
        };
        let mut race = Race::new(&level, objects, &vec![spec(0); 16], false);
        let gas = Pad {
            held: buttons::CROSS,
            ..Pad::default()
        };
        race.tick(&level, &[gas; 16]);
        let before: Vec<u32> = race.karts.iter().map(|k| k.driver.distance_to_finish_curr).collect();
        for _ in 0..20 {
            race.tick(&level, &[gas; 16]);
        }
        for (slot, kart) in race.karts.iter().enumerate().skip(8) {
            let after = kart.driver.distance_to_finish_curr;
            assert!(after < before[slot], "track {id}, {slot}: {} to {after}", before[slot]);
        }
    }
}

#[test]
fn needs_disc_sixteen_retail_karts_finish() {
    for id in [LevelId::CRASH_COVE, LevelId::POLAR_PASS, LevelId::SEWER_SPEEDWAY] {
        let Some((level, objects)) = level(id.0) else {
            return;
        };
        let mut race = Race::new(&level, objects, &[spec(0)], true);
        let setup = Setup {
            difficulty: difficulty_level::MEDIUM,
            track: Some(id.0 as u8),
            cup: false,
            players: 1,
        };
        race.add_bots(&level, setup, &(1..16).map(spec).collect::<Vec<_>>());
        assert_eq!(race.karts.len(), 16);
        race.start_ceremony(&level);
        let finished = |race: &Race| {
            (race.karts[1..].iter())
                .filter(|k| k.driver.actions_flag_set & actions::RACE_FINISHED != 0)
                .count()
        };
        while finished(&race) < 15 && race.tick < 30 * 60 * 8 {
            race.tick(&level, &[Pad::default()]);
        }
        assert_eq!(finished(&race), 15, "{id:?}");
    }
}

#[test]
fn needs_disc_the_added_crates_can_be_hit() {
    for id in 0..RACING_TRACKS {
        let Some((mut level, _)) = level(id) else {
            return;
        };
        let before = level.instances.len();
        let added = vehicle::crate_rows::add(&mut level, 16);
        assert!(added >= 8, "track {id}: {added}");
        assert_eq!(level.instances.len(), before + added);
        for (i, inst) in level.instances.iter().enumerate().skip(before) {
            let found = coll::instance::instances_in_reach(&level, inst.pos, 100, 100 * 100);
            assert!(found.contains(&i), "track {id}: crate {i} at {:?}", inst.pos);
        }
    }
}
