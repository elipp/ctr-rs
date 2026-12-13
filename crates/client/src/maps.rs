//! The maps of the cache (`paths::cached_maps`; dropped on the window, sent by a host, or made by
//! `ctr-map import`), which the viewer lists
//! after the game's tracks. A map is a track under its own number (`Map::id`, with the top bit set); the
//! rest of the viewer takes that number for a `LevelId`.
//!
//! The exception is the game's own tracks, made from the disc the first time the client runs
//! (`map::builtin`): such a map has the number of the track it is named for, is not listed as a
//! map, and is only taken from the folder of what is made from the disc (`paths::builtin_maps`),
//! never from our own maps or from what other players sent.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};

use map::{Map, builtin};
use race::solo::Kind;

/// A map there is. Only its file is kept: all of them decoded at once are hundreds of MB, which
/// a phone swaps out or is killed for. [`get`] reads one when it is needed.
struct Entry {
    id: u32,
    /// `Map::hash`, which tells two maps of the same id apart.
    hash: u64,
    /// `race::track::board_hash` for a relic race and a time trial: what its solo boards and
    /// personal bests are kept by.
    boards: [u64; 2],
    /// `Map::name`.
    name: String,
    /// What a player who lacks the map is sent.
    file: File,
}

/// Where the bytes of a map's file are.
enum File {
    Disk(PathBuf),
    /// A map sent to us in a browser, which has no folder to keep it in: the bytes as they came,
    /// which the page keeps as well (`web.rs`).
    #[cfg(target_arch = "wasm32")]
    Held(Vec<u8>),
}

/// The maps there are: read once, then added to by the ones that come in over the network (they
/// live as long as the program, so that the rest of the viewer can hold on to them).
static MAPS: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static LOADED: Once = Once::new();
/// The map [`get`] read last, by id and hash: the track being raced is asked for again and again.
static LAST: Mutex<Option<(u32, u64, Arc<Map>)>> = Mutex::new(None);
/// Where the maps of the game's own tracks are.
fn builtin_directory() -> PathBuf {
    crate::paths::builtin_maps()
}

/// Where the maps are kept that other players sent, that were dropped on the window, or that
/// `ctr-map import` made: everything in it may go (`/cache purge`).
fn cache_directory() -> PathBuf {
    crate::paths::cached_maps()
}

/// Reads the maps there are, once, before the log is set up (what is wrong with a file is
/// printed). A file that is not a map is told of and left out.
pub fn load() {
    LOADED.call_once(|| {
        let mut maps = Vec::new();
        // Whether the folder is the one the game's own tracks are in.
        for (builtins, dir) in [(true, builtin_directory()), (false, cache_directory())] {
            // (Through the store for the game's tracks, which a browser keeps there; in a browser
            // the cache folder is in no store, see below.)
            let Ok(entries) = loader::store::list(&dir) else {
                continue;
            };
            for path in entries {
                if path.extension().is_none_or(|e| e != "ctrmap") {
                    continue;
                }
                let read = Map::read(&path).and_then(|m| Ok((m.id()?, m.hash()?, m)));
                let (mut id, hash, map) = match read {
                    Ok(read) => read,
                    Err(e) => {
                        tell!("{}: {e}", path.display());
                        continue;
                    }
                };
                if builtin::is_builtin_name(&map.name) != builtins {
                    let why = if builtins {
                        "that folder is for the game's own tracks"
                    } else {
                        "a custom track cannot be named for one of the game's tracks"
                    };
                    tell!("{}: {why}", path.display());
                    continue;
                }
                if builtins {
                    match builtin::level_of(&map.name) {
                        Some(level) => id = level.0,
                        None => {
                            tell!("{}: not one of the game's tracks", path.display());
                            continue;
                        }
                    }
                }
                maps.push(Entry {
                    id,
                    hash,
                    boards: boards(&map),
                    name: map.name,
                    file: File::Disk(path),
                });
            }
        }
        // In a browser, the maps sent to us are kept by the page.
        #[cfg(target_arch = "wasm32")]
        for bytes in crate::web::take_maps() {
            match Map::from_bytes(&bytes).and_then(|m| Ok((m.id()?, m.hash()?, m))) {
                Ok((_, _, map)) if builtin::is_builtin_name(&map.name) => {
                    tell!(
                        "{}: a custom track cannot be named for one of the game's tracks",
                        map.name
                    );
                }
                Ok((id, hash, map)) => maps.push(Entry {
                    id,
                    hash,
                    boards: boards(&map),
                    name: map.name,
                    file: File::Held(bytes),
                }),
                Err(e) => tell!("A kept track: {e}"),
            }
        }
        maps.sort_by(|a, b| a.name.cmp(&b.name));
        MAPS.lock().unwrap().extend(maps);
    });
}

/// The map that has the track number `id`, read from its file unless it was the last one asked
/// for. Hold it only while it is used.
pub fn get(id: u32) -> Option<Arc<Map>> {
    let hash = hash(id)?;
    if let Some((_, _, map)) = LAST.lock().unwrap().as_ref().filter(|l| (l.0, l.1) == (id, hash)) {
        return Some(map.clone());
    }
    let (hash, bytes) = file(id)?;
    let map = match Map::from_bytes(&bytes) {
        Ok(map) => Arc::new(map),
        Err(e) => {
            bevy::log::warn!("{}: {e}", name(id));
            return None;
        }
    };
    // (The one before goes as soon as nothing holds it.)
    *LAST.lock().unwrap() = Some((id, hash, map.clone()));
    Some(map)
}

/// Whether there is a map with the track number `id`, without reading it.
pub fn exists(id: u32) -> bool {
    MAPS.lock().unwrap().iter().any(|e| e.id == id)
}

/// The hash of the contents of the map `id`: a game track's too, whose map is made from the disc.
pub fn hash(id: u32) -> Option<u64> {
    let maps = MAPS.lock().unwrap();
    maps.iter().find(|e| e.id == id).map(|e| e.hash)
}

const SOLO: [Kind; 2] = [Kind::Relic, Kind::TimeTrial];

fn boards(map: &Map) -> [u64; 2] {
    SOLO.map(|kind| race::track::board_hash(map, kind.lev_mode()))
}

/// Every map's track number and `Map::hash`.
pub fn hashes() -> Vec<(u32, u64)> {
    MAPS.lock().unwrap().iter().map(|e| (e.id, e.hash)).collect()
}

/// The board hash of the map `id` for `kind` (see [`Entry::boards`]).
pub fn board_hash(id: u32, kind: Kind) -> Option<u64> {
    let maps = MAPS.lock().unwrap();
    let e = maps.iter().find(|e| e.id == id)?;
    Some(e.boards[SOLO.iter().position(|&k| k == kind)?])
}

/// Whether we have the map `id` with these very contents. For one of the game's own tracks, whose
/// map is made from our disc, it is whether ours is the same as the host's: that, or there is
/// nothing to tell (no `hash`, or none of ours). A host never sends those, so the other answer
/// is "ask, and be told no".
pub fn has(id: u32, hash: u64) -> bool {
    if !map::is_map_id(id) {
        return hash == 0 || self::hash(id).is_none_or(|ours| ours == hash);
    }
    let maps = MAPS.lock().unwrap();
    maps.iter().any(|e| e.id == id && e.hash == hash)
}

/// The hash of the map `id`, and its file's bytes: what the others are sent when they lack it.
pub fn file(id: u32) -> Option<(u64, Vec<u8>)> {
    let (hash, path) = {
        let maps = MAPS.lock().unwrap();
        let e = maps.iter().find(|e| e.id == id)?;
        match &e.file {
            File::Disk(path) => (e.hash, path.clone()),
            #[cfg(target_arch = "wasm32")]
            File::Held(bytes) => return Some((e.hash, bytes.clone())),
        }
    };
    Some((hash, loader::store::read(&path).ok()?))
}

/// Takes in a map that was sent to us as the bytes of its file: it has to be the map `id` with
/// this `hash`. It is saved to the cache (`.cache/custom-tracks/`), or kept by the page in a browser, and
/// listed from then on.
pub fn receive(id: u32, hash: u64, bytes: &[u8]) -> Result<(), String> {
    let map = Map::from_bytes(bytes).map_err(|e| e.to_string())?;
    if builtin::is_builtin_name(&map.name) {
        return Err("a custom track cannot be named for one of the game's tracks".into());
    }
    let got = (
        map.id().map_err(|e| e.to_string())?,
        map.hash().map_err(|e| e.to_string())?,
    );
    if got != (id, hash) {
        return Err(format!(
            "the track sent is {:#x} / {:#x}, not the {id:#x} / {hash:#x} asked for",
            got.0, got.1
        ));
    }
    let mut maps = MAPS.lock().unwrap();
    if maps.iter().any(|e| e.id == id) {
        // Another map has this id (about one in two billion): not ours to replace.
        return Err(format!("a different track already has the id {id:#x}"));
    }
    let file = keep(&map.name, id, bytes)?;
    maps.push(Entry {
        id,
        hash,
        boards: boards(&map),
        name: map.name,
        file,
    });
    Ok(())
}

/// Saves a map that was sent to us to the cache.
#[cfg(not(target_arch = "wasm32"))]
fn keep(name: &str, id: u32, bytes: &[u8]) -> Result<File, String> {
    save_in(cache_directory(), name, id, bytes)
}

/// Saves a map that a player dropped on the window (see [`add`]), in the cache with the ones sent
/// to us: easy to make again. In a browser the page keeps it like the ones sent to us.
#[cfg(not(target_arch = "wasm32"))]
fn keep_own(name: &str, id: u32, bytes: &[u8]) -> Result<File, String> {
    save_in(cache_directory(), name, id, bytes)
}

#[cfg(target_arch = "wasm32")]
fn keep_own(name: &str, id: u32, bytes: &[u8]) -> Result<File, String> {
    keep(name, id, bytes)
}

/// Writes a map's file into `dir` under a name made from the map's.
#[cfg(not(target_arch = "wasm32"))]
fn save_in(dir: PathBuf, name: &str, id: u32, bytes: &[u8]) -> Result<File, String> {
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // The name of the patch may be one that we have a map of already.
    let stem: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut path = dir.join(format!("{stem}.ctrmap"));
    // An older build's file under the name was refused at load: it is only in the way.
    if path.exists() && Map::is_current(&path) {
        path = dir.join(format!("{stem}-{id:08x}.ctrmap"));
    }
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(File::Disk(path))
}

/// Adds a map the player made or was given (a dropped patch or `.ctrmap`) to the maps that are
/// ours, saved in `maps/`, and lists it at once: it can be picked and, in a lobby we host, sent to
/// the others when a race starts on it. Returns its track number, and whether it is new (a map we
/// have already is not saved twice).
pub fn add(map: Map) -> Result<(u32, bool), String> {
    if builtin::is_builtin_name(&map.name) {
        return Err("a custom track cannot be named for one of the game's tracks".into());
    }
    let id = map.id().map_err(|e| e.to_string())?;
    let hash = map.hash().map_err(|e| e.to_string())?;
    let bytes = map.to_bytes().map_err(|e| e.to_string())?;
    let mut maps = MAPS.lock().unwrap();
    if let Some(have) = maps.iter().find(|e| e.id == id) {
        return if have.hash == hash {
            Ok((id, false))
        } else {
            Err(format!("a different track already has the id {id:#x}"))
        };
    }
    let file = keep_own(&map.name, id, &bytes)?;
    maps.push(Entry {
        id,
        hash,
        boards: boards(&map),
        name: map.name,
        file,
    });
    // `cycle` lists the maps in this order.
    maps.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((id, true))
}

/// A browser has no folder: there the page keeps a map sent to us, and it is held in memory.
#[cfg(target_arch = "wasm32")]
fn keep(_name: &str, id: u32, bytes: &[u8]) -> Result<File, String> {
    crate::web::save_map(&format!("{id:08x}"), bytes);
    Ok(File::Held(bytes.to_vec()))
}

/// Deletes the cache and forgets the maps that were in it; returns how many. (A map that is on
/// screen stays up until the level changes.)
pub fn purge() -> Result<usize, String> {
    let dir = cache_directory();
    let mut maps = MAPS.lock().unwrap();
    let before = maps.len();
    // The files too: one that could not be read (another version) is in the folder, not the list.
    #[cfg(not(target_arch = "wasm32"))]
    let files = std::fs::read_dir(&dir).map_or(0, |d| {
        d.filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "ctrmap"))
            .count()
    });
    maps.retain(|e| match &e.file {
        File::Disk(path) => !path.starts_with(&dir),
        #[cfg(target_arch = "wasm32")]
        File::Held(_) => false,
    });
    #[cfg(target_arch = "wasm32")]
    crate::web::purge_maps();
    *LAST.lock().unwrap() = None;
    // (They are taken again; they would only go stale here.)
    #[cfg(not(target_arch = "wasm32"))]
    let _ = std::fs::remove_dir_all(crate::paths::track_pictures());
    #[cfg(not(target_arch = "wasm32"))]
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    }
    #[cfg(not(target_arch = "wasm32"))]
    return Ok((before - maps.len()).max(files));
    #[cfg(target_arch = "wasm32")]
    Ok(before - maps.len())
}

/// Makes the maps of the game's racing tracks that we lack, or have of an older version, from the
/// disc, which takes a while the first time. (`disc::locate` has seen to it that there is a disc
/// when there are any to make.) Returns the tracks whose older maps were replaced, by track number,
/// with the old map's hash: for `pb::moved_maps`, once the new ones are loaded.
pub fn make_builtins() -> Vec<(u32, u64)> {
    let dir = builtin_directory();
    if map::builtin::missing_count(&dir) == 0 {
        return Vec::new();
    }
    let Some(image) = crate::disc::image() else {
        tell!("The game's own tracks are missing, and there is no disc image to make them from");
        return Vec::new();
    };
    let outdated = map::builtin::outdated(&dir);
    tell!("Making the game's own tracks from the disc (this is done once)...");
    match map::builtin::export(&image, &dir) {
        Ok(made) => tell!("Made {made} tracks in {}", dir.display()),
        Err(e) => {
            tell!("Could not make the game's own tracks: {e}");
            return Vec::new();
        }
    }
    outdated.into_iter().map(|(level, hash)| (level.0, hash)).collect()
}

/// The track numbers of the maps, by name. (Not the game's own tracks, which are maps too.)
pub fn ids() -> Vec<u32> {
    let maps = MAPS.lock().unwrap();
    maps.iter()
        .map(|e| e.id)
        .filter(|&id| map::is_map_id(id))
        .collect()
}

/// What the level `id` is called: the game's track, a map's name, or the track number.
pub fn name(id: u32) -> String {
    if let Some(name) = builtin::display_name(id) {
        return name.into();
    }
    entry_name(id).unwrap_or_else(|| format!("level {id}"))
}

/// What a command calls the level `id`: the short name of a game's track (`dingo_canyon`), or a
/// map's name in lower case with `_` for what is not a letter or a digit.
pub fn slug(id: u32) -> String {
    if let Some(slug) = builtin::slug_of(id) {
        return slug.into();
    }
    entry_name(id).map_or_else(|| format!("{id:#x}"), |n| slugify(&n))
}

fn entry_name(id: u32) -> Option<String> {
    let maps = MAPS.lock().unwrap();
    maps.iter().find(|e| e.id == id).map(|e| e.name.clone())
}

fn slugify(name: &str) -> String {
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    slug.trim_matches('_').to_string()
}

/// The level a command means by `text`: its name, a short name (see [`slug`]), or the level's number
/// (`4`, a custom track's number as `/track list` prints it, or its long one, `80001234`).
pub fn resolve(text: &str) -> Result<u32, String> {
    let text = text.trim();
    let slug = text.to_ascii_lowercase();
    if let Some(id) = builtin::id_of_slug(&slug).or_else(|| builtin::id_of_display_name(text)) {
        return Ok(id);
    }
    // A custom track's number as `/track list` prints it: eight hex digits (the game's numbers
    // are small, so this is nothing else) unless no track has it, when it may be a name.
    if slug.len() == 8
        && slug.bytes().all(|b| b.is_ascii_hexdigit())
        && let Some(id) = u32::from_str_radix(&slug, 16)
            .ok()
            .filter(|id| cycle().contains(id))
    {
        return Ok(id);
    }
    let number = match slug.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => slug.parse(),
    };
    if let Ok(n) = number {
        return if cycle().contains(&n) {
            Ok(n)
        } else {
            by_index(n).ok_or_else(|| format!("No track has the number {text}"))
        };
    }
    let found: Vec<u32> = ids()
        .into_iter()
        .filter(|&id| slug_matches(id, &slug) || name(id).eq_ignore_ascii_case(text))
        .collect();
    match found[..] {
        [id] => Ok(id),
        [] => Err(format!("Unknown track: {text}")),
        _ => Err(format!(
            "More than one track is called {text}: use its number (/track list)"
        )),
    }
}

/// What a command can call the level `id` to find that one again: its short name, or its long
/// number if that name is another track's too.
pub fn stable_name(id: u32) -> String {
    let slug = slug(id);
    if resolve(&slug) == Ok(id) {
        slug
    } else {
        format!("{id:08x}")
    }
}

/// The number a custom track goes by in commands: the game's racing tracks have theirs (0 to 17),
/// and the custom tracks carry on from there, in the order of the list of them (by name), so the
/// numbers change as tracks are added or deleted.
pub fn index_of(id: u32) -> Option<u32> {
    let n = ids().iter().position(|&i| i == id)?;
    Some(loader::level::LevelId::TURBO_TRACK.0 + 1 + n as u32)
}

/// The custom track that has the number `number` (see [`index_of`]).
fn by_index(number: u32) -> Option<u32> {
    let n = number.checked_sub(loader::level::LevelId::TURBO_TRACK.0 + 1)?;
    ids().get(n as usize).copied()
}

/// What `/track list` prints: a line for each track there is.
pub fn listing() -> Vec<String> {
    std::iter::once("  # Name (short name) [custom track id]".to_string())
        .chain(cycle().into_iter().map(|id| match index_of(id) {
            Some(n) => format!("{n:>3} {} ({}) [{id:08x}]", name(id), slug(id)),
            None => format!("{id:>3} {} ({})", name(id), slug(id)),
        }))
        .collect()
}

fn slug_matches(id: u32, slug: &str) -> bool {
    entry_name(id).is_some_and(|n| slugify(&n) == slug)
}

/// The tracks `[` and `]` go through: the game's racing tracks, then the maps.
pub fn cycle() -> Vec<u32> {
    use loader::level::LevelId;
    (LevelId::DINGO_CANYON.0..=LevelId::TURBO_TRACK.0)
        .chain(ids())
        .collect()
}
