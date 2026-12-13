//! The levels runs are verified on: a folder of `.ctrmap`s, by kind and
//! `race::track::board_hash`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use map::Map;
use race::solo::{Kind, Outcome, Run};
use tracing::{info, warn};

pub struct Track {
    pub map: Map,
    pub number: u32,
    pub file: String,
}

impl Track {
    pub fn board_hash(&self, kind: Kind) -> u64 {
        race::track::board_hash(&self.map, kind.lev_mode())
    }
}

pub struct Tracks {
    by_board: HashMap<(Kind, u64), Arc<Track>>,
    all: Vec<Arc<Track>>,
}

impl Tracks {
    pub fn load(maps: &Path) -> Result<Tracks, String> {
        let (mut by_board, mut all) = (HashMap::new(), Vec::new());
        let entries = std::fs::read_dir(maps).map_err(|e| format!("{}: {e}", maps.display()))?;
        for entry in entries {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.extension().is_none_or(|e| e != "ctrmap") {
                continue;
            }
            let loaded = Map::read(&path).and_then(|map| {
                let number = race::track::track_of(&map)?;
                Ok((map, number))
            });
            let (map, number) = match loaded {
                Ok(loaded) => loaded,
                Err(e) => {
                    warn!("{}: {e}", path.display());
                    continue;
                }
            };
            let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let track = Arc::new(Track { map, number, file });
            all.push(track.clone());
            for kind in [Kind::Relic, Kind::TimeTrial] {
                let hash = track.board_hash(kind);
                info!("{kind:?} board {hash:016x}: {} ({})", track.file, track.map.name);
                if let Some(other) = by_board.insert((kind, hash), track.clone()) {
                    warn!("{} is the same {kind:?} level as {}", path.display(), other.file);
                }
            }
        }
        if by_board.is_empty() {
            return Err(format!("no maps in {}", maps.display()));
        }
        Ok(Tracks { by_board, all })
    }

    pub fn get(&self, kind: Kind, board_hash: u64) -> Option<Arc<Track>> {
        self.by_board.get(&(kind, board_hash)).cloned()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Arc<Track>> {
        self.all.iter()
    }
}

/// `run` replayed on `track` as the client plays it. Slow (a whole race): off the async threads.
pub fn replay(track: &Track, run: &Run, anim_num_frames: [u16; 8]) -> Option<Outcome> {
    let made = race::track::sim_level(&track.map, track.number, run.kind.lev_mode());
    let objects = instance::Objects::new(&made.level, made.dram, run.kind.lev_mode());
    let spec = race::KartSpec {
        character: run.demo.character,
        anim_num_frames,
        bot: false,
        line: None,
    };
    run.replay(&made.level, objects, spec)
}
