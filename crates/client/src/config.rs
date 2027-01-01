//! The player's settings, kept in `config.json` (see `paths.rs`), or in a browser in the page's
//! storage (`web.rs`): read when the viewer starts, and written whenever one changes.
//!
//! * `/config set nick [name]`: what the others call us instead of our key (up to
//!   [`net::NICK_MAX`] characters; none clears it). It can change at any time, in a race too, but
//!   only every [`net::NICK_COOLDOWN`]
//! * `/config set vsync on|off`: whether the window waits for the display (on at first)
//! * `/config set fullscreen [on|off]`: whether the window fills the screen (off at first); with
//!   no value, or F11, it toggles. In a browser, F11 makes the page fill it (`web/play.html`)
//! * `/config set resolution <width>x<height>|auto`: the window's size in pixels, the screen's
//!   own and not the OS's scaled ones, while it is windowed (auto at first: whatever it is
//!   dragged to). Full screen is the screen's
//! * `/config set fps-max <number>`: the most frames a second to draw, 0 for no limit (the
//!   default); the sim has its own clock, see `frame.rs`
//! * `/config set msaa off|2|4`: how many samples of anti-aliasing the cameras draw with (off at
//!   first: the picture is pixel art, and each camera's pass pays for it). It holds at once
//! * `/config set shader-effects on|off`: whether to draw the passes over the whole picture, the
//!   heat shimmer's (`heat.rs`) and the clock's trail (`clock.rs`) (on at first)
//! * `/config set volume music|sfx|voice <0-100>`: how loud the music, the effects and the
//!   voices are, in percent of the game's own volumes (100 at first). The pause menu's Options
//!   set them too
//! * `/config set global-voices on|off`: whether the other karts' voice lines are heard from
//!   anywhere, in the middle at full volume as retail plays them, rather than from where the kart
//!   is (on at first; see `sound.rs`)
//! * `/config set nameplates on|off`: whether names float over the other karts and the ghosts
//!   (on at first; `names.rs`)
//! * `/config set server-records on|off`: whether a solo race downloads its board's #1 from the
//!   score server, to race its ghost (off at first; also the pause menu's Play solo)
//! * `/config set kick-after <3-60>|off`: how many seconds a player may send nothing in the races
//!   we host before we remove them (8 at first; see `net::set_kick_after`)
//!
//! * `/config set render-scale <0.25-1>`: in a browser, the part of the screen's resolution to
//!   draw at, across and down (`web/play.html`)
//!
//! Two network settings are kept here too, and set with `/net`:
//!
//! * `/net relay only on|off`: whether to reach the other players through the relay only, never
//!   straight, so that they do not learn our address (off at first; it costs latency, and holds
//!   from the next lobby we create or join)
//! * `/net relay add <url>`: another relay to use besides the public ones (each once, at most
//!   [`MAX_RELAYS`]; it holds from the next lobby), and `/net relay clear` to drop them all
//!
//! A browser has no vsync, and no relay-only: it shows the frames at the display's refresh
//! itself, and reaches the others through the relay only. Nor has it msaa: the heat shimmer and
//! the warpball's glow (`heat.rs`) read the depth buffer, which WebGL2 cannot when it is
//! multisampled.
//!
//! The last character driven is kept too, and is the one the client starts with, and the
//! keyboard's driving keys, which the pause menu's Controls change (`controls.rs`), and whether
//! the race shows its development text (`/debug hud`, off at first).
//!
//! The cups made with `/cup create` are kept here too, with the tracks by their short names, and
//! can be written by hand (`lobby/cup.rs`).
//!
//! To add a setting: a field of [`Config`], a variant of [`Setting`] with its parse, its arm in
//! [`apply`], its line in [`USAGE`], and its entry in the command line's suggestions
//! (`suggest.rs`, which does not read the parser: nothing but the reader notices a miss).

use std::path::PathBuf;
use std::sync::OnceLock;

use bevy::light::cluster::{ClusterConfig, GlobalClusterSettings};
use bevy::prelude::*;
use bevy::render::view::{DebandDither, Tonemapping};
use bevy::window::{MonitorSelection, WindowMode};
use serde::{Deserialize, Serialize};

use crate::command::{Action, word};
use crate::controls::Controls;
use crate::lobby::Lobby;
use crate::lobby::cup::Cups;
use crate::toast::Toast;

/// How much of the race's development text shows (`/debug hud`).
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum DebugHud {
    Off,
    /// The frame rate alone, for recording video.
    Fps,
    /// The frame rate, the kart's state, the boost reserves, the net summary, the routes...
    Full,
}

impl DebugHud {
    pub fn full(self) -> bool {
        self == DebugHud::Full
    }
}

/// `debug_hud` was a bool before `fps`: an old file must not reset the whole config.
fn debug_hud_or_bool<'de, D: serde::Deserializer<'de>>(d: D) -> Result<DebugHud, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum File {
        Old(bool),
        Mode(DebugHud),
    }
    Ok(match File::deserialize(d)? {
        File::Old(true) => DebugHud::Full,
        File::Old(false) => DebugHud::Off,
        File::Mode(mode) => mode,
    })
}

#[derive(Resource, Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    /// What we are called in a lobby, empty to be known by our key (see `net::clean_nick`).
    pub nickname: String,
    /// The last character driven (`CHARACTERS` order).
    pub character: Option<u32>,
    /// The disc image (see `disc.rs`), once a picked or written one has proved to be a disc.
    pub iso: Option<PathBuf>,
    /// Whether the window waits for the display to draw (`/config set vsync`).
    pub vsync: bool,
    /// The most frames a second to draw, 0 for no limit (`/config set fps-max`).
    pub fps_max: u32,
    /// The samples of multisampling per pixel, 1 (off), 2 or 4 (`/config set msaa`).
    pub msaa: u8,
    /// Whether the heat shimmer and the clock's trail are drawn (`/config set shader-effects`).
    pub shader_effects: bool,
    /// Whether to play through the relay only (`/net relay only`).
    pub relay_only: bool,
    /// The relays to use besides the public ones (`/net relay add`).
    pub relays: Vec<String>,
    /// The effects', the music's and the voices' volumes, 0 to 100 (`/config set volume`).
    pub volume_fx: u8,
    pub volume_music: u8,
    pub volume_voice: u8,
    /// Whether the other karts' voice lines are heard wherever they are (`/config set
    /// global-voices`).
    pub global_voices: bool,
    /// Names over the other karts and the ghosts (`/config set nameplates`); not the podium's.
    pub nameplates: bool,
    /// The keyboard's driving keys.
    pub controls: Controls,
    /// What of the race's development text shows (`/debug hud`).
    #[serde(deserialize_with = "debug_hud_or_bool")]
    pub debug_hud: DebugHud,
    /// The part of the screen's resolution a browser draws at (`/config set render-scale`), which
    /// the page reads by this name.
    pub render_scale: f32,
    /// The cups made (`/cup create`).
    pub cups: Cups,
    /// The weapons (`vehicle::item::held`) the roulette of the races we host leaves out, as the
    /// pause menu's weapons page masks them. (A list, not `Roulette::masked`'s bits, to stay
    /// readable in the file.)
    pub masked_weapons: Vec<u8>,
    /// The roulette of the races we host gives every weapon alike, not by retail's item sets.
    pub even_weapon_odds: bool,
    /// How many of the window's pixels make one of the game's, 1 for the window's own resolution
    /// (`/config set pixel-scale`).
    pub pixel_scale: u32,
    /// Whether the window fills the screen (`/config set fullscreen`, F11).
    pub fullscreen: bool,
    /// The windowed window's size in physical pixels, `None` to leave it be (`/config set
    /// resolution`).
    pub resolution: Option<[u32; 2]>,
    /// Which of a solo run's ghosts to race against (`ghost.rs`).
    pub ghosts: crate::ghost::GhostPick,
    /// The ghost's key has been pressed once: the race start stops saying what it does.
    pub ghost_hint_done: bool,
    /// A solo race asks the score server for its board's #1, to race its ghost (the pause menu's
    /// Play solo). Off until opted into: it reaches out to a server.
    pub server_records: bool,
    /// How many seconds a player may send nothing in the races we host before we remove them, 0
    /// for however long (`/config set kick-after`).
    pub kick_after: u32,
    /// How a split screen of two, or of seven or eight, shares the window (the pause menu's
    /// Layout).
    pub split_layout: crate::drive::SplitLayout,
}

/// The most relays that can be added; every one is probed when an endpoint starts.
const MAX_RELAYS: usize = 8;

impl Default for Config {
    fn default() -> Config {
        Config {
            nickname: String::new(),
            character: None,
            iso: None,
            vsync: true,
            fps_max: 0,
            msaa: 1,
            shader_effects: true,
            relay_only: false,
            relays: Vec::new(),
            volume_fx: 100,
            volume_music: 100,
            volume_voice: 100,
            global_voices: true,
            nameplates: true,
            controls: Controls::default(),
            debug_hud: DebugHud::Off,
            render_scale: 1.0,
            cups: Cups::default(),
            masked_weapons: Vec::new(),
            even_weapon_odds: false,
            pixel_scale: 1,
            fullscreen: false,
            resolution: None,
            ghosts: crate::ghost::GhostPick::default(),
            ghost_hint_done: false,
            server_records: false,
            kick_after: net::KICK_AFTER_DEFAULT,
            split_layout: crate::drive::SplitLayout::default(),
        }
    }
}

impl Config {
    /// The multisampling of the cameras.
    pub fn msaa(&self) -> Msaa {
        if cfg!(target_arch = "wasm32") {
            return Msaa::Off;
        }
        let samples = sample_counts()
            .iter()
            .copied()
            .filter(|&n| n <= self.msaa)
            .max()
            .unwrap_or(1);
        match samples {
            2 => Msaa::Sample2,
            4 => Msaa::Sample4,
            _ => Msaa::Off,
        }
    }

    /// How the window presents what it draws.
    pub fn present_mode(&self) -> bevy::window::PresentMode {
        if self.vsync {
            bevy::window::PresentMode::AutoVsync
        } else {
            bevy::window::PresentMode::AutoNoVsync
        }
    }

    /// The window's mode.
    pub fn window_mode(&self) -> WindowMode {
        if self.fullscreen {
            WindowMode::BorderlessFullscreen(MonitorSelection::Current)
        } else {
            WindowMode::Windowed
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn path() -> PathBuf {
    crate::paths::config_file()
}

/// Where the settings are kept, to tell of a failure.
fn place() -> String {
    if cfg!(target_arch = "wasm32") {
        "the browser's storage".to_string()
    } else {
        crate::paths::config_file().display().to_string()
    }
}

/// The text of the settings, none if there are none yet.
#[cfg(not(target_arch = "wasm32"))]
fn read() -> Result<Option<String>, String> {
    match loader::fs::read_to_string(path()) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", place())),
    }
}

/// The text of the settings, none if there are none yet (or the page cannot read them; it tells
/// the console why).
#[cfg(target_arch = "wasm32")]
fn read() -> Result<Option<String>, String> {
    Ok(crate::web::load_config())
}

#[cfg(not(target_arch = "wasm32"))]
fn write(text: &str) -> Result<(), String> {
    let path = path();
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            loader::fs::create_dir_all(dir)?;
        }
        loader::fs::write(&path, text)
    };
    write().map_err(|e| format!("Could not save {}: {e}", place()))
}

#[cfg(target_arch = "wasm32")]
fn write(text: &str) -> Result<(), String> {
    match crate::web::save_config(text) {
        None => Ok(()),
        Some(e) => Err(format!("Could not save the settings: {e}")),
    }
}

/// Moves the settings to where they are no longer read, nor overwritten by the next ones saved,
/// and says where.
#[cfg(not(target_arch = "wasm32"))]
fn set_aside() -> Result<String, String> {
    let to = path().with_extension("json.broken");
    loader::fs::rename(path(), &to).map_err(|e| format!("Could not move {}: {e}", place()))?;
    Ok(to.display().to_string())
}

#[cfg(target_arch = "wasm32")]
fn set_aside() -> Result<String, String> {
    match crate::web::set_config_aside() {
        None => Ok("ctr-rs.config.broken in the browser's storage".to_string()),
        Some(e) => Err(format!("Could not move the settings: {e}")),
    }
}

impl Config {
    /// What is kept; the defaults if there is nothing or it cannot be read (it is told of).
    pub fn load() -> Config {
        let text = match read() {
            Ok(Some(text)) => text,
            Ok(None) => return Config::default(),
            Err(why) => {
                tell!("{why}");
                return Config::default();
            }
        };
        match serde_json::from_str::<Config>(&text) {
            Ok(mut config) => {
                config.nickname = net::clean_nick(&config.nickname);
                // Each relay once, as written the same way (the file may be edited by hand).
                let mut relays: Vec<String> = Vec::new();
                for url in config.relays.iter().filter_map(|u| net::parse_relay(u).ok()) {
                    if !relays.contains(&url) {
                        relays.push(url);
                    }
                }
                config.relays = relays;
                for cup in config.cups.take_invalid() {
                    tell!("{}: dropped the cup {cup:?}", place());
                }
                config
            }
            Err(e) => {
                tell!("{}: {e}", place());
                match set_aside() {
                    Ok(to) => tell!("The defaults are used: what could not be read is in {to}"),
                    Err(why) => tell!("{why}"),
                }
                Config::default()
            }
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Could not save {}: {e}", place()))?;
        write(&text)
    }

    /// Remembers the character we drive, if it is another.
    pub fn set_character(&mut self, character: u32) {
        if self.character != Some(character) {
            self.character = Some(character);
            if let Err(why) = self.save() {
                tell!("{why}");
            }
        }
    }
}

/// A setting to change, as `/config set` names it.
#[derive(Clone, Debug)]
pub enum Setting {
    /// Already cleaned (see `net::clean_nick`).
    Nickname(String),
    Vsync(bool),
    /// `None` toggles.
    Fullscreen(Option<bool>),
    /// In physical pixels, `None` for auto.
    Resolution(Option<[u32; 2]>),
    /// 0 for no limit.
    FpsMax(u32),
    /// 1 (off), 2 or 4 samples.
    Msaa(u8),
    ShaderEffects(bool),
    RelayOnly(bool),
    /// A relay's URL, as `net::parse_relay` keeps it.
    AddRelay(String),
    /// Back to the public relays only.
    ClearRelays,
    /// 0 to 100.
    VolumeSfx(u8),
    VolumeMusic(u8),
    VolumeVoice(u8),
    GlobalVoices(bool),
    Nameplates(bool),
    ServerRecords(bool),
    /// Seconds in `net::KICK_AFTER_RANGE`, or 0 for never.
    KickAfter(u32),
    /// 0.25 to 1.
    RenderScale(f32),
    /// 1 to `pixel::MAX_SCALE`.
    PixelScale(u32),
}

const RESOLUTION_USAGE: &str = "Usage: /config set resolution <width>x<height>|auto";

/// The smallest and the largest a resolution can be, across and down.
const MIN_RESOLUTION: [u32; 2] = [320, 240];
const MAX_RESOLUTION: u32 = 16384;

/// The resolution `value` says ("1920x1080", or "auto" for none), if it is one.
fn resolution(value: &str) -> Option<Option<[u32; 2]>> {
    if value == "auto" {
        return Some(None);
    }
    let (w, h) = value.split_once(['x', 'X'])?;
    let size = [w.trim().parse().ok()?, h.trim().parse().ok()?];
    let fits = (0..2).all(|i| (MIN_RESOLUTION[i]..=MAX_RESOLUTION).contains(&size[i]));
    fits.then_some(Some(size))
}

const PIXEL_SCALE_USAGE: &str = "Usage: /config set pixel-scale <1 to 8>";

const KICK_AFTER_USAGE: &str = "Usage: /config set kick-after <3 to 60 seconds>|off";

const RENDER_SCALE_USAGE: &str = "Usage: /config set render-scale <0.25 to 1>";

/// The render scale that `value` says, if it is one.
fn render_scale(value: &str) -> Option<f32> {
    value
        .parse()
        .ok()
        .filter(|scale| (0.25..=1.0).contains(scale))
}

#[cfg(not(target_arch = "wasm32"))]
const USAGE: &str = "Usage: /config set nick [name, up to 12 characters]\n\
    /config set vsync on|off\n\
    /config set fullscreen [on|off]\n\
    /config set resolution <width>x<height>|auto\n\
    /config set fps-max <frames a second, 0 for no limit>\n\
    /config set msaa off|2|4\n\
    /config set shader-effects on|off\n\
    /config set pixel-scale <1 to 8>\n\
    /config set volume music|sfx|voice <0-100>\n\
    /config set global-voices on|off\n\
    /config set nameplates on|off\n\
    /config set server-records on|off\n\
    /config set kick-after <3 to 60 seconds>|off";
#[cfg(target_arch = "wasm32")]
const USAGE: &str = "Usage: /config set nick [name, up to 12 characters]\n\
    /config set fps-max <frames a second, 0 for no limit>\n\
    /config set shader-effects on|off\n\
    /config set render-scale <0.25 to 1>\n\
    /config set volume music|sfx|voice <0-100>\n\
    /config set global-voices on|off\n\
    /config set nameplates on|off\n\
    /config set server-records on|off\n\
    /config set kick-after <3 to 60 seconds>|off";

impl Setting {
    /// The setting a line after `/config set` names, or what is wrong with it.
    pub fn parse(line: &str) -> Result<Setting, String> {
        let (key, value) = word(line);
        if cfg!(target_arch = "wasm32") {
            match key {
                "vsync" => {
                    return Err("In a browser, the browser waits for the display".into());
                }
                "msaa" => {
                    return Err("In a browser, anti-aliasing is off for the heat shimmer".into());
                }
                "fullscreen" => {
                    return Err("In a browser, F11 makes the page fill the screen".into());
                }
                "resolution" => {
                    return Err("In a browser, the page's size is the resolution".into());
                }
                _ => {}
            }
        }
        if cfg!(target_os = "android") && key == "resolution" {
            return Err("On Android, the screen's size is the resolution".into());
        }
        if cfg!(not(target_arch = "wasm32")) && key == "render-scale" {
            return Err("Render scale is only for the browser build".into());
        }
        if cfg!(target_arch = "wasm32") && key == "pixel-scale" {
            return Err("Pixel scale is not for the browser build: use render-scale".into());
        }
        match key {
            "pixel-scale" => value
                .parse()
                .ok()
                .filter(|n| (1..=crate::pixel::MAX_SCALE).contains(n))
                .map(Setting::PixelScale)
                .ok_or_else(|| PIXEL_SCALE_USAGE.to_string()),
            "render-scale" => render_scale(value)
                .map(Setting::RenderScale)
                .ok_or_else(|| RENDER_SCALE_USAGE.to_string()),
            "nick" => {
                if value.chars().count() > net::NICK_MAX {
                    return Err(format!("A nickname is up to {} characters", net::NICK_MAX));
                }
                if let Some(c) = value.chars().find(|&c| !net::nick_char(c)) {
                    return Err(format!("A nickname cannot hold '{}'", c.escape_default()));
                }
                Ok(Setting::Nickname(value.to_string()))
            }
            "vsync" => match value {
                "on" => Ok(Setting::Vsync(true)),
                "off" => Ok(Setting::Vsync(false)),
                _ => Err("Usage: /config set vsync on|off".into()),
            },
            "fullscreen" => match value {
                "" => Ok(Setting::Fullscreen(None)),
                "on" => Ok(Setting::Fullscreen(Some(true))),
                "off" => Ok(Setting::Fullscreen(Some(false))),
                _ => Err("Usage: /config set fullscreen [on|off]".into()),
            },
            "resolution" => resolution(value)
                .map(Setting::Resolution)
                .ok_or_else(|| RESOLUTION_USAGE.to_string()),
            "fps-max" => value.parse().map(Setting::FpsMax).map_err(|_| {
                "Usage: /config set fps-max <frames a second, 0 for no limit>".to_string()
            }),
            "msaa" => match value {
                "off" => Ok(Setting::Msaa(1)),
                "2" => Ok(Setting::Msaa(2)),
                "4" => Ok(Setting::Msaa(4)),
                _ => Err("Usage: /config set msaa off|2|4".into()),
            },
            "shader-effects" => match value {
                "on" => Ok(Setting::ShaderEffects(true)),
                "off" => Ok(Setting::ShaderEffects(false)),
                _ => Err("Usage: /config set shader-effects on|off".into()),
            },
            "global-voices" => match value {
                "on" => Ok(Setting::GlobalVoices(true)),
                "off" => Ok(Setting::GlobalVoices(false)),
                _ => Err("Usage: /config set global-voices on|off".into()),
            },
            "nameplates" => match value {
                "on" => Ok(Setting::Nameplates(true)),
                "off" => Ok(Setting::Nameplates(false)),
                _ => Err("Usage: /config set nameplates on|off".into()),
            },
            "server-records" => match value {
                "on" => Ok(Setting::ServerRecords(true)),
                "off" => Ok(Setting::ServerRecords(false)),
                _ => Err("Usage: /config set server-records on|off".into()),
            },
            "kick-after" => match value {
                "off" => Some(0),
                _ => value.parse().ok().filter(|s| net::KICK_AFTER_RANGE.contains(s)),
            }
            .map(Setting::KickAfter)
            .ok_or_else(|| KICK_AFTER_USAGE.to_string()),
            "volume" => {
                const USAGE: &str = "Usage: /config set volume music|sfx|voice <0-100>";
                let (kind, percent) = word(value);
                let percent: u8 = percent
                    .parse()
                    .ok()
                    .filter(|p| *p <= 100)
                    .ok_or_else(|| USAGE.to_string())?;
                match kind {
                    "music" => Ok(Setting::VolumeMusic(percent)),
                    "sfx" => Ok(Setting::VolumeSfx(percent)),
                    "voice" => Ok(Setting::VolumeVoice(percent)),
                    _ => Err(USAGE.into()),
                }
            }
            "" => Err(USAGE.into()),
            _ => Err(format!("Unknown setting: {key}\n{USAGE}")),
        }
    }
}

pub struct ConfigPlugin;

impl Plugin for ConfigPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ResolutionAsked>()
            .add_systems(PreStartup, find_sample_counts)
            .add_systems(Startup, (no_gpu_clustering, greet_realm))
            .add_systems(
                Update,
                (apply, present_mode, net_transport, msaa),
            )
            // Before `pixel::Follow` in the same frame: a size the app sets sends no
            // `WindowResized`, so only `follow` makes every camera on the window measure it
            // again. A frame in between lets some cameras (any whose projection changed) see the
            // new size and others the old, and Bevy sizes a target's colour and depth textures
            // by whichever camera comes first, mismatched.
            .add_systems(PreUpdate, window_mode.before(crate::pixel::Follow))
            .add_observer(new_camera_defaults);
        #[cfg(not(target_arch = "wasm32"))]
        app.add_systems(Update, fullscreen_key);
        // (Where no resolution can be set, `Setting::parse`, it does nothing.)
        app.add_systems(
            PreUpdate,
            window_size.after(window_mode).before(crate::pixel::Follow),
        );
    }
}

/// A camera starts with the multisampling the config says, not Bevy's 4x, and without the
/// tonemapping and the dither that Bevy gives a 3D camera: the game's colors are the disc's, and
/// each of those is a pass over the whole picture. Nor does it sort lights into clusters: there
/// are no lights, every material is unlit.
fn new_camera_defaults(add: On<Add<Camera3d>>, config: Res<Config>, mut commands: Commands) {
    commands.entity(add.entity).insert((
        config.msaa(),
        Tonemapping::None,
        DebandDither::Disabled,
        ClusterConfig::None,
    ));
}

/// The multisample counts the GPU takes for what the cameras draw to (`find_sample_counts`): any
/// other fails wgpu's validation, which Bevy quits the app over. WebGPU only promises 1 and 4.
static SAMPLE_COUNTS: OnceLock<Vec<u8>> = OnceLock::new();

/// Off only, until the renderer is there to ask.
pub(crate) fn sample_counts() -> &'static [u8] {
    SAMPLE_COUNTS.get().map_or(&[1], Vec::as_slice)
}

/// As wgpu validates a multisampled texture: by what the adapter says of the format only if the
/// device has asked for that, or is below WebGPU anyway. The formats are Bevy's main texture
/// (without HDR) and its depth.
fn find_sample_counts(
    device: Res<bevy::render::renderer::RenderDevice>,
    adapter: Res<bevy::render::renderer::RenderAdapter>,
) {
    use bevy::render::render_resource::{DownlevelFlags, TextureFormat, WgpuFeatures};
    let features = device.features();
    let adapter_specific = features.contains(WgpuFeatures::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
        || !adapter
            .get_downlevel_capabilities()
            .flags
            .contains(DownlevelFlags::WEBGPU_TEXTURE_FORMAT_SUPPORT);
    let flags = |format: TextureFormat| {
        if adapter_specific {
            adapter.get_texture_format_features(format).flags
        } else {
            format.guaranteed_format_features(features).flags
        }
    };
    let formats = [TextureFormat::Rgba8UnormSrgb, TextureFormat::Depth32Float];
    let counts: Vec<u8> = [1, 2, 4]
        .into_iter()
        .filter(|&n| formats.iter().all(|&f| flags(f).sample_count_supported(n as u32)))
        .collect();
    info!("multisampling: {counts:?}x");
    let _ = SAMPLE_COUNTS.set(counts);
}

/// Bevy clusters the lights on the GPU (compute passes and a readback, every frame, for every
/// camera) even with no lights and `ClusterConfig::None`; `None` here makes it skip all of it.
fn no_gpu_clustering(mut settings: ResMut<GlobalClusterSettings>) {
    settings.gpu_clustering = None;
}

/// The cameras multisample as the config says, when it changes.
fn msaa(config: Res<Config>, mut cameras: Query<&mut Msaa>) {
    if !config.is_changed() {
        return;
    }
    for mut msaa in &mut cameras {
        if *msaa != config.msaa() {
            *msaa = config.msaa();
        }
    }
}

/// The realm's recommended relays join the config's for the sessions after they come, and the
/// latest release goes to `version.rs`.
fn greet_realm(mut commands: Commands) {
    commands.insert_resource(crate::version::Asked(net::greet(net::default_realm())));
}

/// The network does as the config says: the relays from the next session on, the kick at once.
fn net_transport(config: Res<Config>) {
    if config.is_changed() {
        net::set_relay_only(config.relay_only);
        net::set_relays(&config.relays);
        net::set_kick_after(config.kick_after);
    }
}

/// The windows present as the config says, when it changes.
fn present_mode(config: Res<Config>, mut windows: Query<&mut Window>) {
    if !config.is_changed() {
        return;
    }
    for mut window in &mut windows {
        if window.present_mode != config.present_mode() {
            window.present_mode = config.present_mode();
        }
    }
}

/// The windows fill the screen, or not, as the config says, when it changes.
fn window_mode(config: Res<Config>, mut windows: Query<&mut Window>) {
    if !config.is_changed() {
        return;
    }
    for mut window in &mut windows {
        if window.mode != config.window_mode() {
            window.mode = config.window_mode();
        }
    }
}

/// The windowed window is as many pixels as the config says: set when the setting, the mode or
/// the window's scale factor changes, and a size dragged by hand stays until one does. (The OS
/// keeps a window's logical size across a scale change, as when it starts on a Retina screen or
/// moves to another, so not its pixels. Bevy creates it at its logical size: this is the only
/// place that sets it.)
fn window_size(
    config: Res<Config>,
    mut asked: ResMut<ResolutionAsked>,
    mut windows: Query<&mut Window, With<bevy::window::PrimaryWindow>>,
    mut applied: Local<Option<(bool, Option<[u32; 2]>, u32)>>,
) {
    let Ok(mut window) = windows.single_mut() else {
        return;
    };
    let key = (config.fullscreen, config.resolution, window.scale_factor().to_bits());
    let asked = std::mem::take(&mut asked.0);
    if *applied == Some(key) && !asked {
        return;
    }
    *applied = Some(key);
    if let (false, Some([w, h])) = (config.fullscreen, config.resolution)
        && window.physical_size() != UVec2::new(w, h)
    {
        window.resolution.set_physical_resolution(w, h);
    }
}

/// F11 toggles full screen. (A browser's page takes F11 itself.)
#[cfg(not(target_arch = "wasm32"))]
fn fullscreen_key(keys: Res<ButtonInput<KeyCode>>, mut actions: MessageWriter<Action>) {
    if keys.just_pressed(KeyCode::F11) {
        actions.write(Action::SetConfig(Setting::Fullscreen(None)));
    }
}

/// A resolution was set: [`window_size`] applies it even if it is the one set already, as the
/// window may have been dragged to another size since.
#[derive(Resource, Default)]
struct ResolutionAsked(bool);

/// Does what `/config set` asks: changes the setting, keeps it, and tells whoever it concerns.
fn apply(
    mut actions: MessageReader<Action>,
    mut config: ResMut<Config>,
    lobby: Res<Lobby>,
    time: Res<Time<Real>>,
    mut nickname_changed: Local<Option<f32>>,
    mut toasts: MessageWriter<Toast>,
    mut resolution_asked: ResMut<ResolutionAsked>,
) {
    let now = time.elapsed_secs();
    for action in actions.read() {
        let Action::SetConfig(setting) = action else {
            continue;
        };
        let refuse = |why: String| Toast::error(why, 3000);
        match setting {
            Setting::Nickname(nick) => {
                if *nick == config.nickname {
                    toasts.write(Toast::new("That is your nickname already", 2000));
                    continue;
                }
                let cooldown = net::NICK_COOLDOWN.as_secs_f32();
                if let Some(at) = *nickname_changed
                    && now - at < cooldown
                {
                    let wait = (cooldown - (now - at)).ceil();
                    toasts.write(refuse(format!("You can change your nickname in {wait} s")));
                    continue;
                }
                config.nickname = nick.clone();
                // (It holds for this session even if the file cannot be written.)
                if let Err(why) = config.save() {
                    toasts.write(refuse(why));
                }
                *nickname_changed = Some(now);
                // The others hear of it, in a race too.
                lobby.set_nickname(nick);
                let text = if nick.is_empty() {
                    "Nickname cleared".to_string()
                } else {
                    format!("Nickname: {nick}")
                };
                toasts.write(Toast::new(text, 2500));
            }
            Setting::Vsync(on) => {
                config.vsync = *on;
                if let Err(why) = config.save() {
                    toasts.write(refuse(why));
                }
                toasts.write(Toast::new(
                    format!("Vsync {}", if *on { "on" } else { "off" }),
                    2000,
                ));
            }
            Setting::Fullscreen(on) => {
                config.fullscreen = on.unwrap_or(!config.fullscreen);
                if let Err(why) = config.save() {
                    toasts.write(refuse(why));
                }
                let state = if config.fullscreen { "on" } else { "off" };
                toasts.write(Toast::new(format!("Full screen {state}"), 2000));
            }
            Setting::Resolution(size) => {
                config.resolution = *size;
                resolution_asked.0 = true;
                if let Err(why) = config.save() {
                    toasts.write(refuse(why));
                }
                let text = match size {
                    None => "Resolution: auto".to_string(),
                    Some([w, h]) if config.fullscreen => {
                        format!("Resolution set to {w}x{h} (applies when you exit fullscreen)")
                    }
                    Some([w, h]) => format!("Resolution set to {w}x{h}"),
                };
                toasts.write(Toast::new(text, 2000));
            }
            Setting::FpsMax(max) => {
                config.fps_max = *max;
                if let Err(why) = config.save() {
                    toasts.write(refuse(why));
                }
                let text = match max {
                    0 => "Frame rate: no limit".to_string(),
                    max => format!("Frame rate: at most {max} a second"),
                };
                toasts.write(Toast::new(text, 2000));
            }
            Setting::Msaa(samples) => {
                config.msaa = *samples;
                if let Err(why) = config.save() {
                    toasts.write(refuse(why));
                }
                let text = match config.msaa().samples() as u8 {
                    on if on != *samples => format!("This device can't do {samples}x multisampling"),
                    1 => "Multisampling off".to_string(),
                    samples => format!("Multisampling: {samples}x"),
                };
                toasts.write(Toast::new(text, 2000));
            }
            Setting::ShaderEffects(on) => {
                config.shader_effects = *on;
                if let Err(why) = config.save() {
                    toasts.write(refuse(why));
                }
                toasts.write(Toast::new(
                    format!("Shader effects {}", if *on { "on" } else { "off" }),
                    2000,
                ));
            }
            Setting::RenderScale(scale) => {
                config.render_scale = *scale;
                if let Err(why) = config.save() {
                    toasts.write(refuse(why));
                }
                #[cfg(target_arch = "wasm32")]
                crate::web::set_render_scale(*scale);
                toasts.write(Toast::new(format!("Render scale {scale}"), 2000));
            }
            Setting::PixelScale(scale) => {
                config.pixel_scale = *scale;
                if let Err(why) = config.save() {
                    toasts.write(refuse(why));
                }
                let text = match scale {
                    1 => "Pixel scale off".to_string(),
                    scale => format!("Pixel scale {scale}"),
                };
                toasts.write(Toast::new(text, 2000));
            }
            Setting::AddRelay(url) => {
                let text = if config.relays.contains(url) {
                    format!("Relay already added: {url}")
                } else if config.relays.len() >= MAX_RELAYS {
                    format!("Too many relays (at most {MAX_RELAYS})")
                } else {
                    config.relays.push(url.clone());
                    if let Err(why) = config.save() {
                        toasts.write(refuse(why));
                    }
                    format!("Relay added: {url}\nIt takes hold in the next lobby")
                };
                toasts.write(Toast::new(text, 3000));
            }
            Setting::ClearRelays => {
                let text = if config.relays.is_empty() {
                    "No relays added".to_string()
                } else {
                    config.relays.clear();
                    if let Err(why) = config.save() {
                        toasts.write(refuse(why));
                    }
                    "Relays cleared\nIt takes hold in the next lobby".to_string()
                };
                toasts.write(Toast::new(text, 3000));
            }
            Setting::RelayOnly(on) => {
                config.relay_only = *on;
                if let Err(why) = config.save() {
                    toasts.write(refuse(why));
                }
                let text = match (on, lobby.is_open()) {
                    (true, false) => "Relay only on: other players won't see your IP address",
                    (false, false) => "Relay only off: direct connections are used when possible",
                    (_, true) => "Relay only changed\nTakes effect in your next lobby",
                };
                toasts.write(Toast::new(text, 3500));
            }
            Setting::VolumeSfx(percent)
            | Setting::VolumeMusic(percent)
            | Setting::VolumeVoice(percent) => {
                let (volume, name) = match setting {
                    Setting::VolumeSfx(_) => (&mut config.volume_fx, "Effects"),
                    Setting::VolumeMusic(_) => (&mut config.volume_music, "Music"),
                    _ => (&mut config.volume_voice, "Voice"),
                };
                *volume = *percent;
                if let Err(why) = config.save() {
                    toasts.write(refuse(why));
                }
                toasts.write(Toast::new(format!("{name} volume: {percent}"), 2000));
            }
            Setting::GlobalVoices(on) => {
                config.global_voices = *on;
                if let Err(why) = config.save() {
                    toasts.write(refuse(why));
                }
                let text = if *on {
                    "Other karts' voice lines: always full volume"
                } else {
                    "Other karts' voice lines: louder when nearby"
                };
                toasts.write(Toast::new(text, 2000));
            }
            Setting::Nameplates(on) => {
                config.nameplates = *on;
                if let Err(why) = config.save() {
                    toasts.write(refuse(why));
                }
                toasts.write(Toast::new(
                    format!("Nameplates {}", if *on { "on" } else { "off" }),
                    2000,
                ));
            }
            Setting::KickAfter(seconds) => {
                config.kick_after = *seconds;
                if let Err(why) = config.save() {
                    toasts.write(refuse(why));
                }
                let text = match seconds {
                    0 => "Unresponsive players are never kicked".to_string(),
                    s => format!("Unresponsive players are kicked after {s} seconds"),
                };
                toasts.write(Toast::new(format!("{text}\nApplies to races you host"), 3000));
            }
            Setting::ServerRecords(on) => {
                config.server_records = *on;
                if let Err(why) = config.save() {
                    toasts.write(refuse(why));
                }
                let text = if *on {
                    "Server record ghost on (from your next solo race)"
                } else {
                    "Server record ghost off (from your next solo race)"
                };
                toasts.write(Toast::new(text, 2000));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_render_scale_is_a_part_of_the_resolution() {
        assert_eq!(render_scale("0.5"), Some(0.5));
        assert_eq!(render_scale("1"), Some(1.0));
        assert_eq!(render_scale("0.25"), Some(0.25));
        for wrong in ["0.2", "1.5", "0", "NaN", "half", ""] {
            assert_eq!(render_scale(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_resolution_is_two_sizes_or_auto() {
        assert_eq!(resolution("1920x1080"), Some(Some([1920, 1080])));
        assert_eq!(resolution("1280X720"), Some(Some([1280, 720])));
        assert_eq!(resolution("auto"), Some(None));
        for wrong in ["1920", "x1080", "100x100", "1920x1080x2", "99999x1080", "", "-1x5"] {
            assert_eq!(resolution(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_cups_are_kept() {
        use crate::lobby::cup::CupDef;
        let mut config = Config::default();
        config.cups.set(CupDef {
            name: "fast".into(),
            tracks: vec!["dingo_canyon".into(), "crash_cove".into()],
            laps: 3,
        });
        let text = serde_json::to_string(&config).unwrap();
        let read: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(read.cups.all(), config.cups.all());
        // A config from before there were any is still read.
        let old: Config = serde_json::from_str(r#"{"nickname": "Bob"}"#).unwrap();
        assert_eq!(old.nickname, "Bob");
        assert!(old.cups.all().is_empty());
    }
}
