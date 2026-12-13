//! `migrate [apply]`: runs on boards that no map in `--maps` has, moved onto the map they replay
//! to the same time on. For when what goes into `race::track::board_hash` changes (or the
//! sim-read part of a map does) while the sim itself doesn't: the board hash changes, and with
//! it the seed, so each run is re-seeded and re-simmed, and only moved if its time and perfect
//! hold. Without `apply`, nothing is written. Resumable: a moved run's board is in `--maps`.

use std::collections::BTreeMap;
use std::sync::Arc;

use race::solo::{Kind, Run, board_seed};

use crate::db::{Db, Stored};
use crate::tracks::{self, Track, Tracks};

pub fn run(db: &Db, tracks: &Tracks, apply: bool) -> Result<(), String> {
    let e = |e: rusqlite::Error| e.to_string();
    let mut gone: BTreeMap<(u8, u64), (Kind, Vec<Stored>)> = BTreeMap::new();
    for stored in db.runs_of_sim(race::SIM_VERSION).map_err(e)? {
        if tracks.get(stored.kind, stored.board_hash).is_none() {
            let key = (stored.kind as u8, stored.board_hash);
            gone.entry(key).or_insert_with(|| (stored.kind, Vec::new())).1.push(stored);
        }
    }
    if gone.is_empty() {
        println!("every run of sim {} is on a board of --maps", race::SIM_VERSION);
        return Ok(());
    }
    for ((_, old), (kind, runs)) in gone {
        // A wrong map won't give the same time: the first run that does names the map for all.
        let found = runs
            .iter()
            .find_map(|stored| tracks.iter().find(|t| moved(t, stored).is_ok()));
        let Some(track) = found else {
            println!(
                "{kind:?} board {old:016x}: {} runs, none replays to its time on any map",
                runs.len()
            );
            continue;
        };
        println!(
            "{kind:?} board {old:016x} -> {:016x} {} ({}): {} runs",
            track.board_hash(kind),
            track.file,
            track.map.name,
            runs.len()
        );
        for stored in &runs {
            let time = race::clock::time(stored.final_ms);
            match moved(track, stored) {
                Err(why) => println!("  run {}, {time}: {why}, left as it is", stored.id),
                Ok(_) if !apply => println!("  run {}, {time}: would move", stored.id),
                Ok(bytes) => match db.move_run(stored.id, track.board_hash(kind), &bytes).map_err(e)? {
                    true => println!("  run {}, {time}: moved", stored.id),
                    false => println!(
                        "  run {}, {time}: the player has the same pads on the new board, left as it is",
                        stored.id
                    ),
                },
            }
        }
    }
    if !apply {
        println!("nothing written: `migrate apply` writes it");
    }
    Ok(())
}

/// The bytes of `stored` on `track`, if it replays there to the time and perfect it was ranked by.
fn moved(track: &Arc<Track>, stored: &Stored) -> Result<Vec<u8>, String> {
    let mut run = Run::from_bytes(&stored.run)?;
    let frames = *race::track::ANIM_NUM_FRAMES
        .get(run.demo.character)
        .ok_or("bad character")?;
    let board_hash = track.board_hash(run.kind);
    run.board_hash = board_hash;
    run.seed = board_seed(run.kind, board_hash, run.laps);
    let outcome = tracks::replay(track, &run, frames).ok_or("no finish on the new board")?;
    if outcome.finish_tick + 1 != run.demo.length {
        return Err(format!("finishes at tick {} on the new board", outcome.finish_tick));
    }
    if (outcome.final_ms, outcome.perfect) != (stored.final_ms, stored.perfect) {
        return Err(format!(
            "replays to {}{} on the new board",
            race::clock::time(outcome.final_ms),
            if outcome.perfect { " perfect" } else { "" }
        ));
    }
    Ok(run.to_bytes())
}
