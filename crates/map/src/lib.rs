//! A map as a file of its own (`.ctrmap`): a track of the game that a community patch changed,
//! kept as the viewer's parsed `Level`, its `DramFile` (the rest of the level's data: models and
//! textures) and its VRAM images, so that nothing of the disc or of the patch is needed to load it.
//! `ctr-map import` makes one from an `.xdelta` file.
//!
//! A map takes the place of nothing: it is a track of its own, which the viewer lists after the
//! game's. What tells it from the others is [`Map::id`], made from its contents, so that two
//! players who have the same map agree on which it is (and a player who has not got it can ask
//! for it by that id).
//!
//! The file is the magic, the [`VERSION`] and the [`Map`] in `bitcode`, compressed with zstd.

pub mod audio;
pub mod builtin;
pub mod import;

use std::io;
use std::path::Path;

use loader::dram::DramFile;
use loader::lev::Level;
use loader::vram::VramImage;
use serde::{Deserialize, Serialize};

const MAGIC: &[u8; 8] = b"CTRMAP\0\0";

/// The version of the format: changes with the structs that are saved in it.
pub const VERSION: u32 = 13;

/// zstd's level for a map file: it is made once and sent many times.
const COMPRESSION: i32 = 19;

/// The most a map may unpack to: what a map file says it holds is not to be believed, so a
/// file that would unpack to more is refused before it is allocated.
const MAX_UNPACKED: usize = 256 << 20;

/// The top bit of the `u32` that names a track: the game's tracks are small numbers, a map's id
/// has this set (and the rest of the id from its contents).
const MAP_ID_BIT: u32 = 0x8000_0000;

/// Whether a track number (a `LevelId`) is a map's.
pub fn is_map_id(track: u32) -> bool {
    track & MAP_ID_BIT != 0
}

/// A track, as the viewer loads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Map {
    /// What it is called: the name of the patch it was made from.
    pub name: String,
    pub level: Level,
    pub dram: DramFile,
    /// The level's own texture pages (`LevFile::Vram`); the pages shared by every track come from
    /// the disc.
    pub vram: Vec<VramImage>,
    /// The music, reverb and samples the patch gave the track; none for a track of the game.
    pub audio: Option<Audio>,
    /// What a relic race is on: retail ships a whole `Lod::Relic` LEV and VRAM per track (the 1P
    /// geometry with time crates, without weapon/fruit crates), and so do patches that change
    /// that slot. Grafting the crates onto the 1P level would move models, texture pages and BSP
    /// hitboxes between files. None: the 1P level is all modes' (`instance::lev_init` hides what
    /// a mode doesn't show).
    pub relic: Option<Box<Relic>>,
}

/// A map's relic LEV ([`Map::relic`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relic {
    pub level: Level,
    pub dram: DramFile,
    pub vram: Vec<VramImage>,
}

/// The audio a patch changed on the track it replaced (`audio::carve`). What the map does not
/// carry is the game's, for the track it was made over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Audio {
    /// The track the map was made over (a `LevelId`): its song pack and reverb are the map's
    /// where it carries none.
    pub level: u32,
    /// The reverb mode (`howl::tables::REVERBS`).
    pub reverb: Option<u8>,
    /// The music the patch gives: one for each song pack it changes, the one the track plays
    /// first. A player can step through them; none is the game's own.
    pub soundtracks: Vec<Soundtrack>,
}

/// One of a map's soundtracks: a song pack, and the samples it plays that the patch changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Soundtrack {
    /// The number of the pack in `KART.HWL` that the patch changed (for telling them apart).
    pub pack: u8,
    /// The song pack (`loader::howl::Cseq`) as it is in `KART.HWL`.
    pub song_pack: Vec<u8>,
    /// The ADPCM of samples that the patch changed and the pack plays, by sample number.
    pub samples: Vec<(u16, Vec<u8>)>,
}

/// What a song pack may take (`MAX_CSEQ_SIZE` of the game).
const MAX_SONG_PACK: usize = 11 * 2048;
/// How many soundtracks a map may have.
pub const MAX_SOUNDTRACKS: usize = 16;
/// How many samples a soundtrack may bring, how long each may be, and all together (the SPU has
/// 512 KB).
const MAX_SAMPLES: usize = 64;
const MAX_SAMPLE: usize = 256 << 10;
const MAX_SAMPLE_BYTES: usize = 512 << 10;

impl Audio {
    /// Whether what came in a map file is what the sound engine can take: a map is whatever
    /// another player sent.
    fn check(&self) -> io::Result<()> {
        if self.soundtracks.len() > MAX_SOUNDTRACKS {
            return Err(invalid("the track has too many soundtracks"));
        }
        for track in &self.soundtracks {
            if track.song_pack.len() > MAX_SONG_PACK {
                return Err(invalid("the track's song pack is too big"));
            }
            loader::howl::Cseq::parse(track.song_pack.clone())
                .map_err(|e| invalid(format!("the track's song pack: {e}")))?;
            let samples = &track.samples;
            if samples.len() > MAX_SAMPLES
                || samples
                    .iter()
                    .any(|(_, s)| s.len() > MAX_SAMPLE || s.len() % 16 != 0)
                || samples.iter().map(|(_, s)| s.len()).sum::<usize>() > MAX_SAMPLE_BYTES
            {
                return Err(invalid("the track's samples are too many or too big"));
            }
        }
        if self
            .reverb
            .is_some_and(|r| r as usize >= howl::tables::REVERBS.len())
        {
            return Err(invalid("the track's reverb is not one of the game's"));
        }
        Ok(())
    }
}

/// FNV-1a over `bytes`, 64 bits.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ byte as u64).wrapping_mul(0x100_0000_01b3)
    })
}

/// Unpacks a zstd stream of at most `max` bytes, refusing a longer one. Grows to what the stream
/// holds rather than reserving `max` up front as `zstd::bulk::decompress` does: in wasm, whose
/// memory never shrinks, that reservation per map (256 MB) was the high-water mark.
pub fn unpack_capped(packed: &[u8], max: usize) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    zstd::stream::read::Decoder::new(packed)?
        .take(max as u64 + 1)
        .read_to_end(&mut out)?;
    if out.len() > max {
        return Err(invalid(format!("unpacks to more than {max} bytes")));
    }
    Ok(out)
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

impl Map {
    fn encode(&self) -> io::Result<Vec<u8>> {
        bitcode::serialize(self).map_err(|e| invalid(format!("saving the track: {e}")))
    }

    /// The number that names the map as a track (a `LevelId`): [`is_map_id`] is true of it, and
    /// the rest is FNV-1a of the map's contents, so the same map has the same id everywhere. (Two
    /// different maps share one in about one in two billion; whoever sends a map also sends
    /// [`Map::hash`], which tells them apart.)
    pub fn id(&self) -> io::Result<u32> {
        let hash = fnv1a(&self.encode()?);
        Ok(MAP_ID_BIT | ((hash ^ hash >> 32) as u32 & !MAP_ID_BIT))
    }

    /// The hash of the map's contents (FNV-1a, 64 bits): not a defence against someone who makes
    /// a map to collide, but enough to know that a map that was received is the one asked for.
    pub fn hash(&self) -> io::Result<u64> {
        Ok(fnv1a(&self.encode()?))
    }

    /// The map as a file: this is also what is sent to a player who has not got it.
    pub fn to_bytes(&self) -> io::Result<Vec<u8>> {
        self.to_bytes_at(COMPRESSION)
    }

    /// As [`Map::to_bytes`], at zstd's `level`: what reads it doesn't care, and neither do
    /// [`Map::hash`] and [`Map::id`], which are of the contents.
    pub fn to_bytes_at(&self, level: i32) -> io::Result<Vec<u8>> {
        let mut out = MAGIC.to_vec();
        out.extend(VERSION.to_le_bytes());
        out.extend(zstd::stream::encode_all(self.encode()?.as_slice(), level)?);
        Ok(out)
    }

    pub fn from_bytes(bytes: &[u8]) -> io::Result<Map> {
        let rest = bytes
            .strip_prefix(MAGIC)
            .ok_or_else(|| invalid("not a .ctrmap file"))?;
        let (version, rest) = rest
            .split_first_chunk::<4>()
            .ok_or_else(|| invalid("the .ctrmap file ends in its header"))?;
        let version = u32::from_le_bytes(*version);
        if version != VERSION {
            return Err(invalid(format!(
                "the track file is version {version}, this build reads version {VERSION}"
            )));
        }
        let unpacked = unpack_capped(rest, MAX_UNPACKED)
            .map_err(|e| invalid(format!("unpacking the track: {e}")))?;
        let map: Map = bitcode::deserialize(&unpacked)
            .map_err(|e| invalid(format!("reading the track: {e}")))?;
        if let Some(audio) = &map.audio {
            audio.check()?;
        }
        Ok(map)
    }

    /// The [`Map::hash`] the build that wrote `bytes` gave the map, whatever version the file is
    /// of: the hash is of the packed contents, which no version changes the place of.
    pub fn hash_of_file(bytes: &[u8]) -> io::Result<u64> {
        let rest = bytes
            .strip_prefix(MAGIC)
            .and_then(|rest| rest.get(4..))
            .ok_or_else(|| invalid("not a .ctrmap file"))?;
        Ok(fnv1a(&unpack_capped(rest, MAX_UNPACKED)?))
    }

    /// Whether the file at `path` starts as a map file of this build's [`VERSION`] does: what
    /// tells a map that was made by an older build, which `Map::read` refuses, without reading
    /// it all.
    pub fn is_current(path: &Path) -> bool {
        let head = MAGIC.len() + 4;
        loader::store::read_prefix(path, head).is_ok_and(|bytes| {
            bytes.len() == head
                && bytes.starts_with(MAGIC)
                && bytes[MAGIC.len()..] == VERSION.to_le_bytes()
        })
    }

    /// (Through `loader::store`, so the maps made from the disc are kept in a browser too.)
    pub fn write(&self, path: &Path) -> io::Result<()> {
        loader::store::write(path, &self.to_bytes()?)
    }

    pub fn read(path: &Path) -> io::Result<Map> {
        Map::from_bytes(&loader::store::read(path)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny() -> Map {
        let file: Vec<u8> = (-1i32)
            .to_le_bytes()
            .into_iter()
            .chain([1, 2, 3, 4])
            .collect();
        let dram = DramFile::parse(&file).unwrap();
        let spawn = loader::lev::SpawnPoint {
            pos: Default::default(),
            rot: Default::default(),
        };
        Map {
            name: "tiny".into(),
            level: Level {
                instances: Vec::new(),
                models: Vec::new(),
                spawn_delays: vec![1, 2],
                fly_in: None,
                position_paths: vec![vec![Default::default()]],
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
                config_flags: 7,
                glow: Default::default(),
                jump_vertical_speed_cap: 3,
                split_lines: [5, -6],
                rain_buffer: Default::default(),
            },
            dram,
            vram: vec![VramImage {
                x: 1,
                y: 2,
                w: 1,
                h: 1,
                pixels: vec![9, 8],
            }],
            audio: None,
            relic: None,
        }
    }

    #[test]
    fn a_map_comes_back_as_it_was_saved() {
        let map = tiny();
        let bytes = map.to_bytes().unwrap();
        assert_eq!(Map::from_bytes(&bytes).unwrap(), map);
    }

    #[test]
    fn the_id_is_the_contents_and_marks_a_map() {
        let map = tiny();
        let id = map.id().unwrap();
        assert!(is_map_id(id) && !is_map_id(24));
        assert_eq!(id, tiny().id().unwrap());
        let other = Map {
            name: "other".into(),
            ..tiny()
        };
        assert_ne!(other.id().unwrap(), id);
        assert_ne!(other.hash().unwrap(), map.hash().unwrap());
    }

    #[test]
    fn the_file_is_compressed() {
        let mut map = tiny();
        map.vram[0].pixels = vec![7; 100_000];
        assert!(map.to_bytes().unwrap().len() < 1_000);
    }

    #[test]
    fn a_file_that_unpacks_to_too_much_is_refused() {
        use std::io::Write;
        // 1 GiB of zeros is a few dozen KiB packed. It is written in pieces, so the frame does
        // not record its size, which a bomb would not tell the truth about either.
        let mut encoder = zstd::stream::Encoder::new(Vec::new(), 1).unwrap();
        let zeros = vec![0u8; 1 << 20];
        for _ in 0..1024 {
            encoder.write_all(&zeros).unwrap();
        }
        let mut bytes = MAGIC.to_vec();
        bytes.extend(VERSION.to_le_bytes());
        bytes.extend(encoder.finish().unwrap());
        assert!(bytes.len() < 1 << 20);
        let err = Map::from_bytes(&bytes).unwrap_err();
        assert!(err.to_string().contains("unpacking the track"), "{err}");
    }

    #[test]
    fn a_file_tells_its_hash_whatever_its_version() {
        let map = tiny();
        let mut bytes = map.to_bytes().unwrap();
        assert_eq!(Map::hash_of_file(&bytes).unwrap(), map.hash().unwrap());
        bytes[8] = 99;
        assert_eq!(Map::hash_of_file(&bytes).unwrap(), map.hash().unwrap());
        assert!(Map::hash_of_file(b"nope").is_err());
        assert!(Map::hash_of_file(&bytes[..MAGIC.len() + 2]).is_err());
    }

    #[test]
    fn other_files_and_versions_are_refused() {
        assert!(Map::from_bytes(b"nope").is_err());
        let mut bytes = tiny().to_bytes().unwrap();
        bytes[8] = 99;
        let error = Map::from_bytes(&bytes).unwrap_err();
        assert!(error.to_string().contains("version 99"), "{error}");
    }
}
