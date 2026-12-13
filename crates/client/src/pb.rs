//! Personal bests of solo runs: the best run (`race::solo::Run`) per kind, map and lap count, in
//! `paths::pbs()` natively, in the page's IndexedDB in a browser (`web/play.html`). No time
//! is stored: a best's time is whatever our sim makes of its run, so a sim change re-times (or
//! voids) old bests instead of leaving stale times next to runs that no longer make them.

use std::collections::HashMap;
use std::sync::Mutex;

use bevy::prelude::*;
use race::solo::{Ghost, Kind, Outcome, Run, board_seed};

use crate::props::Sim;
use crate::race_on::CurrentRace;

/// What the run just finished did to the personal best.
pub enum Verdict {
    /// None before (or the old one no longer finishes in our sim, or can't be read).
    First,
    Better { old: Outcome },
    Worse { best: Outcome },
}

/// The name of a best's files without the extension, a file's or a storage key: a run's header
/// and a [`Timed`] both have its parts, so a browser's store is read back without its keys.
fn stem(kind: Kind, board_hash: u64, laps: u8) -> String {
    let kind = match kind {
        Kind::Relic => "relic",
        Kind::TimeTrial => "trial",
    };
    format!("{board_hash:016x}-{laps}laps-{kind}")
}

/// What a best's run timed at, kept next to it (`.time` beside `.run`) so that a best can be
/// shown without replaying it: on a track in a free drive the relic LEV isn't even loaded. It is
/// only believed for the run bytes it was made of (`run_digest`) and our `SIM_VERSION`; anything
/// else replays the run and writes it anew, so the times-are-the-sim's rule above still holds as
/// long as sim changes bump `SIM_VERSION`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Timed {
    kind: Kind,
    board_hash: u64,
    laps: u8,
    sim_version: u32,
    run_digest: u64,
    /// None: the run no longer finishes. Kept too, or a dead best would replay on every look.
    outcome: Option<Outcome>,
    /// The board's id of the run, once the score server has taken it. Here because it holds
    /// exactly as long as the time does: a new best is other bytes, and a new `SIM_VERSION` is
    /// another board.
    run_id: Option<i64>,
    /// When the run was driven; None for a best from before this was kept (`OLD_LEN`'s).
    set_at: Option<jiff::Timestamp>,
}

impl Timed {
    const MAGIC: &[u8; 4] = b"CTRT";
    const LEN: usize = 54;
    /// Without `set_at`.
    const OLD_LEN: usize = 45;

    fn to_bytes(self) -> Vec<u8> {
        let mut b = Self::MAGIC.to_vec();
        b.push(match self.kind {
            Kind::Relic => 0,
            Kind::TimeTrial => 1,
        });
        b.extend(self.board_hash.to_le_bytes());
        b.push(self.laps);
        b.extend(self.sim_version.to_le_bytes());
        b.extend(self.run_digest.to_le_bytes());
        let o = self.outcome;
        b.push(o.is_some() as u8);
        b.extend(o.map_or(0, |o| o.final_ms).to_le_bytes());
        b.push(o.is_some_and(|o| o.perfect) as u8);
        b.extend(o.map_or(0, |o| o.finish_tick).to_le_bytes());
        b.push(self.run_id.is_some() as u8);
        b.extend(self.run_id.unwrap_or(0).to_le_bytes());
        b.push(self.set_at.is_some() as u8);
        b.extend(self.set_at.map_or(0, |at| at.as_second()).to_le_bytes());
        debug_assert_eq!(b.len(), Self::LEN);
        b
    }

    fn from_bytes(bytes: &[u8]) -> Option<Timed> {
        let rest = (bytes.strip_prefix(Self::MAGIC))
            .filter(|_| [Self::LEN, Self::OLD_LEN].contains(&bytes.len()))?;
        let u32_at = |at: usize| u32::from_le_bytes(rest[at..at + 4].try_into().unwrap());
        let u64_at = |at: usize| u64::from_le_bytes(rest[at..at + 8].try_into().unwrap());
        let kind = match rest[0] {
            0 => Kind::Relic,
            1 => Kind::TimeTrial,
            _ => return None,
        };
        let outcome = (rest[22] != 0).then(|| Outcome {
            final_ms: u32_at(23) as i32,
            perfect: rest[27] != 0,
            finish_tick: u32_at(28),
        });
        let run_id = (rest[32] != 0).then(|| i64::from_le_bytes(rest[33..41].try_into().unwrap()));
        let set_at = (rest.get(41).is_some_and(|&b| b != 0))
            .then(|| i64::from_le_bytes(rest[42..50].try_into().unwrap()))
            .and_then(|at| jiff::Timestamp::from_second(at).ok());
        Some(Timed {
            kind,
            board_hash: u64_at(1),
            laps: rest[9],
            sim_version: u32_at(10),
            run_digest: u64_at(14),
            outcome,
            run_id,
            set_at,
        })
    }

    fn of(run: &Run, run_bytes: &[u8], outcome: Option<Outcome>) -> Timed {
        Timed {
            kind: run.kind,
            board_hash: run.board_hash,
            laps: run.laps,
            sim_version: race::SIM_VERSION,
            run_digest: map::fnv1a(run_bytes),
            outcome,
            run_id: None,
            set_at: None,
        }
    }

    /// Every change to a best writes its `.time`, so this is where [`BESTS`] forgets it.
    fn save(&self) {
        if let Ok(mut bests) = BESTS.lock() {
            bests.remove(&(self.kind, self.board_hash, self.laps));
        }
        let name = format!("{}.time", stem(self.kind, self.board_hash, self.laps));
        if let Err(e) = store::save(&name, &self.to_bytes()) {
            warn!("personal best {name}: {e}");
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod store {
    /// The best's bytes; None if there is none, an error if there is one we can't read.
    pub fn load(name: &str) -> Result<Option<Vec<u8>>, String> {
        let path = crate::paths::pbs().join(name);
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    /// The names of the files there are.
    pub fn names() -> Result<Vec<String>, String> {
        let dir = crate::paths::pbs();
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        };
        Ok(entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect())
    }

    pub fn save(name: &str, bytes: &[u8]) -> Result<(), String> {
        let dir = crate::paths::pbs();
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(dir.join(name), bytes))
            .map_err(|e| format!("{}: {e}", dir.join(name).display()))
    }
}

/// IndexedDB is async: the page reads every best before the game starts (`ctrTakePbs`), and
/// a save goes to it without waiting.
#[cfg(target_arch = "wasm32")]
mod store {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    static SAVED: OnceLock<Mutex<HashMap<String, Vec<u8>>>> = OnceLock::new();

    fn saved() -> &'static Mutex<HashMap<String, Vec<u8>>> {
        SAVED.get_or_init(|| {
            let saved = crate::web::take_pbs().into_iter().filter_map(|bytes| {
                let name = if let Some(t) = super::Timed::from_bytes(&bytes) {
                    format!("{}.time", super::stem(t.kind, t.board_hash, t.laps))
                } else {
                    let run = race::solo::Run::from_bytes(&bytes).ok()?;
                    format!("{}.run", super::stem(run.kind, run.board_hash, run.laps))
                };
                Some((name, bytes))
            });
            Mutex::new(saved.collect())
        })
    }

    pub fn load(name: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(saved().lock().map_err(|e| e.to_string())?.get(name).cloned())
    }

    pub fn names() -> Result<Vec<String>, String> {
        Ok(saved().lock().map_err(|e| e.to_string())?.keys().cloned().collect())
    }

    pub fn save(name: &str, bytes: &[u8]) -> Result<(), String> {
        saved()
            .lock()
            .map_err(|e| e.to_string())?
            .insert(name.to_string(), bytes.to_vec());
        crate::web::save_pb(name, bytes);
        Ok(())
    }
}

/// The time of the stored best of the solo race's kind, map and laps, on the level loaded (the
/// race's); None if there is none (or it no longer finishes, or can't be read).
pub fn best(level: &loader::lev::Level, sim: &Sim, race: &CurrentRace) -> Option<Outcome> {
    let spec = *race.specs.first()?;
    let kind = race.solo?;
    let (_, timed) = stored(kind, race.board_hash()?, race.rules.laps, |run| {
        run.replay(level, sim.start().clone(), spec_for(run, spec))
    })?;
    timed.outcome
}

/// What [`best_on`] found, by kind, map hash and laps: the track select's rows and the free
/// drive's HUD ask for every track's on each rebuild or frame, and a look reads two files (or
/// replays the run).
static BESTS: std::sync::LazyLock<Mutex<HashMap<(Kind, u64, u8), Option<Outcome>>>> =
    std::sync::LazyLock::new(Default::default);

/// The time of the stored best of `kind` over `laps` on track `id`, whatever level is loaded.
pub fn best_on(id: u32, kind: Kind, laps: u8) -> Option<Outcome> {
    let key = (kind, crate::maps::board_hash(id, kind)?, laps);
    if let Some(&outcome) = BESTS.lock().ok()?.get(&key) {
        return outcome;
    }
    let outcome = stored_on(id, kind, laps).and_then(|(_, timed)| timed.outcome);
    BESTS.lock().ok()?.insert(key, outcome);
    outcome
}

/// The stored best of `kind` over `laps` on track `id`, and its [`Timed`], whatever level is
/// loaded: a replay, if one is needed, builds the race's level off the scene
/// (`assets::sim_level`).
fn stored_on(id: u32, kind: Kind, laps: u8) -> Option<(Vec<u8>, Timed)> {
    let hash = crate::maps::board_hash(id, kind)?;
    stored(kind, hash, laps, |run| {
        let map = crate::maps::get(id)?;
        let (level, dram, _) = crate::assets::sim_level(&map, id, kind.lev_mode());
        let objects = instance::Objects::new(&level, dram, kind.lev_mode());
        run.replay(&level, objects, racer_spec(run.demo.character))
    })
}

/// A stored best as the score server takes it.
pub struct ToSubmit {
    pub kind: Kind,
    pub board_hash: u64,
    pub laps: u8,
    /// `Run::to_bytes`, as stored.
    pub bytes: Vec<u8>,
    pub final_ms: i32,
}

/// The stored best of `kind` over `laps` on track `id`, if it can go to the board: or why not.
pub fn to_submit(id: u32, kind: Kind, laps: u8) -> Result<ToSubmit, String> {
    let (bytes, timed) = stored_on(id, kind, laps).ok_or("No best on this track yet")?;
    if let Some(run_id) = timed.run_id {
        return Err(format!("This best is on the board already (run {run_id})"));
    }
    let outcome = timed.outcome.ok_or("This best no longer finishes in this version")?;
    Ok(ToSubmit {
        kind,
        board_hash: timed.board_hash,
        laps,
        bytes,
        final_ms: outcome.final_ms,
    })
}

/// Notes that the board took `sent` as `run_id`, unless the stored best is another run by now.
pub fn submitted(sent: &ToSubmit, run_id: i64) {
    let stem = stem(sent.kind, sent.board_hash, sent.laps);
    let Ok(Some(bytes)) = store::load(&format!("{stem}.time")) else {
        return;
    };
    let Some(timed) = Timed::from_bytes(&bytes) else {
        return;
    };
    if timed.run_digest == map::fnv1a(&sent.bytes) && timed.sim_version == race::SIM_VERSION {
        Timed { run_id: Some(run_id), ..timed }.save();
    }
}

/// `spec`, if the run is of its character; else the run's own character's.
fn spec_for(run: &Run, spec: race::KartSpec) -> race::KartSpec {
    if run.demo.character == spec.character {
        spec
    } else {
        racer_spec(run.demo.character)
    }
}

fn racer_spec(character: usize) -> race::KartSpec {
    // (Off the scene, with no `Kits` to hand: the sim needs only the model's animations.)
    race::KartSpec {
        character,
        anim_num_frames: crate::assets::load_kit(character).anim_num_frames(),
        bot: false,
        line: None,
    }
}

/// The run stored as the best for `kind`, `board_hash` and `laps`, and its bytes; None if there is
/// none or it can't be read (logged).
fn load(kind: Kind, board_hash: u64, laps: u8) -> Option<(Run, Vec<u8>)> {
    let name = format!("{}.run", stem(kind, board_hash, laps));
    let bytes = match store::load(&name) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return None,
        Err(e) => {
            warn!("personal best {name}: {e}");
            return None;
        }
    };
    match Run::from_bytes(&bytes) {
        Ok(run) if run.board_hash == board_hash && run.laps == laps && run.kind == kind => {
            Some((run, bytes))
        }
        Ok(_) => {
            warn!("personal best {name}: of another kind, map or lap count");
            None
        }
        Err(e) => {
            warn!("personal best {name}: {e}");
            None
        }
    }
}

/// The stored best of the solo race, at tick 0 on the level loaded (the race's), to race against;
/// None if there is none. A best that no longer finishes still drives (it's the run as it was
/// played), so `race.best` is not asked.
pub fn ghost(level: &loader::lev::Level, sim: &Sim, race: &CurrentRace) -> Option<Ghost> {
    ghost_of(level, sim, race, &run(race)?)
}

/// The best's time at each checkpoint, for the split toasts (`drive/overlay.rs`) when there is
/// no server record to be against. Kept across restarts: working them out plays the run through.
#[derive(Resource, Default)]
pub struct BestSplits(Option<(BestKey, Vec<i32>)>);

/// A best, by its board and its time: a new best is always faster.
type BestKey = (Kind, u64, u8, i32);

fn best_key(race: &CurrentRace) -> Option<BestKey> {
    Some((race.attempt()?, race.board_hash()?, race.rules.laps, race.best?))
}

impl BestSplits {
    /// At each start of a solo attempt, once its best's ghost is built.
    pub fn start(&mut self, level: &loader::lev::Level, race: &CurrentRace) {
        let (Some(key), Some(ghost)) = (best_key(race), race.ghosts.best.as_ref()) else {
            return;
        };
        if self.0.as_ref().is_none_or(|(had, _)| *had != key) {
            self.0 = Some((key, ghost.splits(level)));
        }
    }

    pub fn of(&self, race: &CurrentRace) -> Option<&[i32]> {
        let (had, splits) = self.0.as_ref()?;
        (best_key(race)? == *had).then_some(splits.as_slice())
    }
}

/// When the stored best of the solo race was driven, if that is known.
pub fn set_at(race: &CurrentRace) -> Option<jiff::Timestamp> {
    let name = format!("{}.time", stem(race.solo?, race.board_hash()?, race.rules.laps));
    Timed::from_bytes(&store::load(&name).ok()??)?.set_at
}

/// The stored best of the solo race; None if there is none.
pub fn run(race: &CurrentRace) -> Option<Run> {
    Some(load(race.solo?, race.board_hash()?, race.rules.laps)?.0)
}

/// `run` as a ghost of the race, at tick 0 on the level loaded (the race's): only once
/// `drive_tick` has put the sim on the race's grid, as `sim.start()` is then the race's.
pub fn ghost_of(level: &loader::lev::Level, sim: &Sim, race: &CurrentRace, run: &Run) -> Option<Ghost> {
    let spec = *race.specs.first()?;
    Some(Ghost::new(level, sim.start().clone(), spec_for(run, spec), run))
}

/// Notes that no best is on the board any more (`/score forget`).
pub fn forget_submitted() {
    let names = match store::names() {
        Ok(names) => names,
        Err(e) => {
            warn!("personal bests: {e}");
            return;
        }
    };
    for name in names.iter().filter(|n| n.ends_with(".time")) {
        let timed = store::load(name).ok().flatten();
        if let Some(timed) = timed.as_deref().and_then(Timed::from_bytes)
            && timed.run_id.is_some()
        {
            Timed { run_id: None, ..timed }.save();
        }
    }
}

/// Moves the bests kept by a map's content hash (`Map::hash`, as they were before boards had
/// their own) onto the track's board hash: those of the maps there are, and of the old maps of
/// `remade` (track number, old hash), which only this start knows. Each is re-seeded and
/// replayed (the seed may change what it does); its date, and its board id if the time holds, go
/// with it, since the score server moves its runs the same way (`realm-server migrate`) and keeps
/// their ids. The old files are left as they were: one whose move is there is passed over.
pub fn moved_maps(remade: &[(u32, u64)]) {
    let olds: Vec<(u32, u64)> = remade.iter().copied().chain(crate::maps::hashes()).collect();
    let names = match store::names() {
        Ok(names) => names,
        Err(e) => {
            warn!("personal bests: {e}");
            return;
        }
    };
    for name in names.iter().filter(|n| n.ends_with(".run")) {
        let Some(run) = store::load(name).ok().flatten().and_then(|b| Run::from_bytes(&b).ok()) else {
            continue;
        };
        let Some(&(id, old)) = olds.iter().find(|(_, old)| *old == run.board_hash) else {
            continue;
        };
        if let Err(e) = move_best(id, old, run) {
            warn!("personal best {name}: {e}");
        }
    }
}

fn move_best(id: u32, old: u64, mut run: Run) -> Result<(), String> {
    let new = crate::maps::board_hash(id, run.kind).ok_or("its track is gone")?;
    let (kind, laps) = (run.kind, run.laps);
    let name = format!("{}.run", stem(kind, new, laps));
    if store::load(&name)?.is_some() {
        return Ok(());
    }
    let old_stem = stem(kind, old, laps);
    let old_bytes = store::load(&format!("{old_stem}.run"))?.ok_or("gone")?;
    let old_timed = store::load(&format!("{old_stem}.time"))?
        .as_deref()
        .and_then(Timed::from_bytes)
        .filter(|t| t.run_digest == map::fnv1a(&old_bytes));
    // (A best from before board seeds is local-only, and keeps its seed.)
    if run.seed == board_seed(kind, old, laps) {
        run.seed = board_seed(kind, new, laps);
    }
    run.board_hash = new;
    let map = crate::maps::get(id).ok_or("its map can't be read")?;
    let (level, dram, _) = crate::assets::sim_level(&map, id, kind.lev_mode());
    let objects = instance::Objects::new(&level, dram, kind.lev_mode());
    let outcome = run.replay(&level, objects, racer_spec(run.demo.character));
    let bytes = run.to_bytes();
    store::save(&name, &bytes)?;
    let was = old_timed.filter(|t| t.sim_version == race::SIM_VERSION);
    let run_id = was.filter(|t| t.outcome == outcome).and_then(|t| t.run_id);
    let set_at = old_timed.and_then(|t| t.set_at);
    Timed { run_id, set_at, ..Timed::of(&run, &bytes, outcome) }.save();
    match outcome {
        Some(o) => info!("personal best {name}: moved from {old:016x}, {} ms", o.final_ms),
        None => warn!("personal best {name}: moved from {old:016x}, and no longer finishes"),
    }
    Ok(())
}

/// The best stored for `kind`, `board_hash` and `laps`, and its [`Timed`]; if that is missing or
/// stale, made of what `replay` makes of it (and written for next time).
fn stored(
    kind: Kind,
    board_hash: u64,
    laps: u8,
    replay: impl FnOnce(&Run) -> Option<Outcome>,
) -> Option<(Vec<u8>, Timed)> {
    let stem = stem(kind, board_hash, laps);
    let name = format!("{stem}.run");
    let (run, bytes) = load(kind, board_hash, laps)?;
    let fresh = Timed::of(&run, &bytes, None);
    let timed = store::load(&format!("{stem}.time")).ok().flatten();
    let timed = timed.as_deref().and_then(Timed::from_bytes);
    if let Some(timed) = timed
        .as_ref()
        .filter(|t| **t == (Timed { outcome: t.outcome, run_id: t.run_id, set_at: t.set_at, ..fresh }))
    {
        return Some((bytes, *timed));
    }
    // (Re-timed, the run is still the one driven then.)
    let set_at = timed
        .filter(|t| t.run_digest == fresh.run_digest)
        .and_then(|t| t.set_at);
    let outcome = replay(&run);
    if outcome.is_none() {
        warn!(
            "personal best {name}: no longer finishes (played on sim {}, ours is {})",
            run.sim_version,
            race::SIM_VERSION
        );
    }
    let timed = Timed { outcome, set_at, ..fresh };
    timed.save();
    Some((bytes, timed))
}

/// Re-times the run just finished on the level loaded (the race's), and keeps it if it beats
/// the stored best. `race` is a solo race whose kart has finished, and whose finish tick is
/// settled (the demo has every pad up to there). None if the run can't be timed: that is a bug,
/// and logged.
pub fn finished(level: &loader::lev::Level, sim: &Sim, race: &CurrentRace) -> Option<Verdict> {
    let spec = *race.specs.first()?;
    let demo = sim.race.recorded()?.demos.first()?.clone();
    let Some(run) = Run::of_finished(&sim.race, race.board_hash()?, race.rules.seed, demo) else {
        error!("personal best: the recording doesn't reach the finish");
        return None;
    };
    // The live race's time is not trusted on its own: a best's time is always a replay's, and a
    // recording that replays differently would be a broken best.
    let new = run.replay(level, sim.start().clone(), spec);
    let live = sim.race.final_ms(0);
    let Some(new) = new.filter(|o| Some(o.final_ms) == live) else {
        error!("personal best: the run replays as {new:?}, not {live:?} ms; not kept");
        return None;
    };

    let old = best(level, sim, race);
    let verdict = match old {
        Some(best) if best.final_ms <= new.final_ms => return Some(Verdict::Worse { best }),
        Some(old) => Verdict::Better { old },
        None => Verdict::First,
    };
    let name = format!("{}.run", stem(run.kind, run.board_hash, run.laps));
    let bytes = run.to_bytes();
    match store::save(&name, &bytes) {
        Ok(()) => {
            info!("personal best {name}: {} ms", new.final_ms);
            let set_at = jiff::Timestamp::from_second(net::score::unix_now() as i64).ok();
            Timed { set_at, ..Timed::of(&run, &bytes, Some(new)) }.save();
        }
        Err(e) => error!("personal best {name}: {e}"),
    }
    Some(verdict)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_reads_back_as_written() {
        for outcome in [
            None,
            Some(Outcome {
                final_ms: 81_600,
                perfect: true,
                finish_tick: 2_550,
            }),
        ] {
            let timed = Timed {
                kind: Kind::TimeTrial,
                board_hash: 0x0123_4567_89ab_cdef,
                laps: 3,
                sim_version: 12,
                run_digest: 0xfedc_ba98_7654_3210,
                outcome,
                run_id: outcome.map(|_| 42),
                set_at: outcome.map(|_| jiff::Timestamp::from_second(1_790_000_000).unwrap()),
            };
            assert_eq!(Timed::from_bytes(&timed.to_bytes()), Some(timed));
        }
    }

    #[test]
    fn a_time_from_before_set_at_reads_without_one() {
        let timed = Timed {
            kind: Kind::Relic,
            board_hash: 7,
            laps: 3,
            sim_version: 12,
            run_digest: 9,
            outcome: None,
            run_id: Some(5),
            set_at: Some(jiff::Timestamp::from_second(1_790_000_000).unwrap()),
        };
        let old = &timed.to_bytes()[..Timed::OLD_LEN];
        assert_eq!(Timed::from_bytes(old), Some(Timed { set_at: None, ..timed }));
    }
}
