//! The pause menu, in the game's fonts. Escape, P or a pad's Start opens it; P and Start close
//! it from any view. Up and Down (W and S, the D-pad, the left stick pushed most of the way) pick
//! an item, Return or Space (Cross) takes it, and Escape or Backspace (Triangle) go back a view,
//! closing the menu from the top one. The mouse picks an item by pointing at it, and a click takes
//! it, as a tap does on a touch screen. Items that do not fit scroll: with the mouse wheel, and
//! to keep the pick shown as the keys move it.
//!
//! Outside a lobby it also offers "Multiplayer": the realm's list (`public_lobbies.rs`), where
//! taking a lobby joins it, and creating a public or a private lobby. Private lobbies have no
//! name on the wire (`Action::CreateLobby`), so only the public one asks for one.
//! Its "Split screen" (out of a race) is `/players`: Left and Right step it.
//!
//! "Options" has the effects', the music's and the voices' volumes as retail's options menu draws
//! them (`MainFreeze_MenuPtrOptions`): a wedge that grows to the right, with a white knob on it.
//! Left and Right (A and D, the D-pad, the left stick) held move the knob of the volume picked, as fast as
//! retail's 4 of 255 a frame, and the mouse puts it where it presses or drags. While a volume is
//! picked its sound plays to hear it by (`OptionsMenu_TestSound`); online, where the race's song
//! goes on, the music's is that song. The volumes are kept once the view is left. Its "Video"
//! has the display settings (`video_menu.rs`).
//!
//! Its "Controls" lists the keyboard's driving keys (`controls.rs`). Taking one waits for a key,
//! which becomes that control's; Escape (Triangle, Start) leaves it as it was. A key the client
//! uses for something else while driving is refused, with a word on what it does. "Reset" puts
//! the defaults back.
//!
//! "About" has the version, and the licenses (`about.rs`) in an accordion (`accordion.rs`).
//!
//! Rows are generic: `input` handles each [`Kind`] once and only calls item-specific code
//! through `step`/`remove`/`field`/`commit`/`take_icon`. A new row type should be a `Kind`, not
//! a special case on an `Item`. The menu is respawned whenever the `Vec<Entry>` compares unequal,
//! so per-frame state (pick, grid cursor, scroll) lives in `PauseMenu`, not in entries.
//!
//! A free drive or a race alone stops while the menu, or a racer menu, is open ([`Hold`]). A
//! lobby's race goes on, as the others are still racing: the menu only takes our controls, and
//! our kart gets no input until it closes.
//!
//! While it is open it takes the keyboard, as the command line does: its keys do not drive the
//! kart or open the command line.

use bevy::asset::RenderAssetUsages;
use bevy::ecs::system::SystemParam;
use bevy::image::ImageSampler;
use bevy::input::ButtonState;
use bevy::input::InputSystems;
use bevy::input::keyboard::{KeyboardFocusLost, KeyboardInput};
use bevy::input::mouse::MouseWheel;
use bevy::picking::events::{PointerClick, PointerMove, PointerPress, PointerRelease};
use bevy::picking::pointer::{PointerButton, PointerId};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use howl::settings::Slider;
use render::font::{Font, Gradient};
use std::borrow::Cow;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;

use crate::LevelNumber;
use crate::about;
use crate::accordion::{self, Accordion, HasAccordion, Steer};
use crate::bots_menu::{self, BotsItem};
use crate::command::Action;
use crate::config::Config;
use crate::controls::{self, Control};
use crate::cup_wizard::{self, CupItem, Draft, Go};
use crate::weapons_menu::{self, WeaponsItem};
use crate::font::{CtrText, Fonts, TexelSize};
use crate::icon_grid::{self, HasIconGrid, Icons, Steered};
use crate::lobby::{Lobby, Queue};
use crate::maps;
use crate::prompt::Prompt;
use crate::public_lobbies::{self, PublicLobbies, Status};
use crate::race_on::RaceOn;
use crate::situation::{Here, Place, Race, Situation};
use crate::sound::{MENU_BACK_SFX, MENU_MOVE_SFX, MENU_TAKE_SFX, Sounds};
use crate::suggest;
use crate::text_field::{TextField, Typed};
use crate::toast::Toast;
use crate::track_picture::TrackPictures;
use crate::version::VERSION;
use crate::video_menu::{self, VideoItem};

/// Whether the menu is open, and what it was asked to do.
#[derive(Resource, Default)]
pub struct PauseMenu {
    pub open: bool,
    /// What the menu shows: its own items, or the realm's lobbies.
    view: View,
    /// The item picked, of those the menu shows.
    selected: usize,
    /// The item that was clicked, to take in the next update.
    clicked: Option<usize>,
    /// The way the keyboard slides a volume, -1, 0 or 1: Left or Right is held,
    /// pressed (or repeated) with a volume picked.
    slide_keys: i32,
    /// The ways the left stick was pushed the last frame (right and up 1), to tap with it.
    stick: IVec2,
    /// The part of a percent a held key has slid a volume, which is kept in whole ones.
    slid: f32,
    /// A volume or a key changed since the config was last saved.
    unsaved: bool,
    /// The control whose key is waited for.
    pub capturing: Option<Control>,
    /// The about page's list, once it is first shown.
    about: Option<Accordion>,
    /// How far the items are scrolled, in logical pixels, when they are more than [`LIST_TEXELS`]
    /// tall. Kept here, as the menu is built anew whenever what it shows changes.
    scroll: f32,
    /// The pick was moved by a key or a pad: scroll the list to show it, once it is laid out.
    follow: bool,
    /// `None` until first edited; see `cup_wizard::draft`.
    cup: Option<Draft>,
    /// While set, the typing branch of `input` runs first and returns early, so Backspace,
    /// Escape and P never reach the menu's own handling.
    typing: Option<(Item, TextField)>,
    /// One cursor for the whole view: assumes at most one `Kind::Grid` per view.
    grid_cursor: usize,
    /// Arrow clicks and Left/Right both funnel through here so `step` runs in one place.
    stepped: Option<(usize, i32)>,
    /// Set from observers, which lack `Config`; applied in `input`.
    icon_taken: Option<(usize, usize)>,
    /// The pool page's draft: only meaningful in `View::BotPool` (see `bots_menu.rs`).
    bot_pool: u16,
    /// Seeded with a `suggest` name on entering `View::NameLobby`, so a pad or a touch screen,
    /// which can't type, can still create with Create.
    lobby_name: String,
    private_lobby: bool,
    /// The match found (by when it came) that the menu was taken down for.
    ready_check: Option<f32>,
}

/// The pauses: ours, and the host's `/cup pause`. The one place that says so: the clock
/// (`loading::hold_clock`) and the sounds ([`hold_sounds`]) go by it.
#[derive(SystemParam)]
pub(crate) struct Hold<'w> {
    menu: Res<'w, PauseMenu>,
    drive: Option<Res<'w, crate::drive::Drive>>,
    race_on: Res<'w, RaceOn>,
    sim: Option<Res<'w, crate::props::Sim>>,
}

impl Hold<'_> {
    /// Ours, which stops the clock: the menu or a local player's racer menu (`drive/chooser.rs`)
    /// is up, and the race is not a lobby's, which goes on for the others.
    pub(crate) fn on(&self) -> bool {
        let racers = (self.drive.iter()).any(|d| d.views().iter().any(|v| v.chooser.open));
        (self.menu.open || racers) && !self.race_on.shared()
    }

    /// Ours, or the host's, which only stops the race's ticks (`drive_tick`).
    pub(crate) fn sounds(&self) -> bool {
        let host = (self.sim.as_ref()).is_some_and(|sim| self.race_on.host_paused(sim.race.tick()));
        self.on() || host
    }
}

/// A menu sound of what starts or ends the pause. Played straight away, it would be paused with
/// the rest, or cut by the pause's end (`Sounds::unpause`): [`hold_sounds`] plays it after.
#[derive(Message, Clone, Copy)]
pub(crate) struct HoldSound(pub u16);

/// The pause's sounds (`MainFrame_TogglePauseAudio`), as [`Hold::sounds`] changes, and then the
/// [`HoldSound`]s.
fn hold_sounds(
    hold: Hold,
    sounds: Option<Res<Sounds>>,
    mut queued: MessageReader<HoldSound>,
    mut was: Local<bool>,
) {
    let on = hold.sounds();
    let Some(sounds) = sounds else {
        queued.clear();
        return;
    };
    if on != *was {
        if on {
            sounds.pause();
        } else {
            sounds.unpause();
        }
        *was = on;
    }
    for &HoldSound(id) in queued.read() {
        sounds.menu(id);
    }
}

impl PauseMenu {
    /// Systems with their own hotkeys (mute, `/cup pause` key, racer menu) must check this.
    pub fn takes_keys(&self) -> bool {
        self.capturing.is_some() || self.typing.is_some()
    }
}

impl HasIconGrid for PauseMenu {
    fn point_icon(&mut self, grid: usize, icon: usize) {
        self.selected = grid;
        self.grid_cursor = icon;
    }

    fn take_icon(&mut self, grid: usize, icon: usize) {
        self.point_icon(grid, icon);
        self.icon_taken = Some((grid, icon));
    }
}

impl HasAccordion for PauseMenu {
    fn accordion(&mut self) -> Option<&mut Accordion> {
        self.about.as_mut()
    }
}

/// What the menu is showing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum View {
    #[default]
    Main,
    PlaySolo,
    /// Play solo's two leaderboards.
    Leaderboards,
    Multiplayer,
    /// The public lobbies.
    Browser,
    NameLobby,
    /// The volumes.
    Options,
    /// The keyboard's driving keys.
    Controls,
    /// The display settings (`video_menu.rs`).
    Video,
    /// The version and the licenses.
    About,
    /// What the host sets for the lobby: the cup wizard, bots, weapons, slots.
    LobbyOptions,
    CupWizard,
    Weapons,
    /// The same page, opened from the cup wizard.
    CupWeapons,
    Bots,
    BotPool,
    Tracks,
    /// "Quit the game?": Quit is too easy to take by mistake.
    ConfirmQuit,
    /// The host's "Close the lobby?": it ends it for everyone.
    ConfirmCloseLobby,
}

impl View {
    /// The view Back goes to.
    fn parent(self) -> View {
        match self {
            View::Controls | View::Video => View::Options,
            View::CupWizard | View::Bots | View::Weapons => View::LobbyOptions,
            View::CupWeapons => View::CupWizard,
            View::BotPool => View::Bots,
            View::Leaderboards => View::PlaySolo,
            View::Browser | View::NameLobby => View::Multiplayer,
            _ => View::Main,
        }
    }

    /// Whether the view may be up: the row that opens it is offered, and so on up to the main
    /// view. One that no longer may (a race started) is taken down in `input`.
    fn applies(self, now: Situation) -> bool {
        let opener = match self {
            View::Main => return true,
            View::PlaySolo => Item::PlaySolo,
            View::Multiplayer => Item::Multiplayer,
            View::Options => Item::Options,
            View::About => Item::About,
            View::LobbyOptions => Item::LobbyOptions,
            View::CupWizard => Item::CupWizard,
            View::Bots => Item::BotsMenu,
            View::Weapons => Item::WeaponsMenu,
            View::Tracks => Item::TrackSelect,
            View::ConfirmQuit => Item::Quit,
            View::ConfirmCloseLobby => Item::CloseLobby,
            View::Leaderboards
            | View::Browser
            | View::NameLobby
            | View::Controls
            | View::Video
            | View::CupWeapons
            | View::BotPool => return self.parent().applies(now),
        };
        opener.applies(now)
    }
}

/// Something the menu offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    Resume,
    Restart,
    /// `/race stop`: back to the free drive.
    EndRace,
    PlaySolo,
    Solo(race::solo::Kind),
    /// Shows `View::Leaderboards`.
    Leaderboards,
    /// `/score top` of this kind on the track we are on.
    Leaderboard(race::solo::Kind),
    /// `Config::server_records`, which Left, Right and taking it toggle.
    ServerRecords,
    /// How many local players share the screen (`/players`), which Left and Right step.
    SplitScreen,
    /// `Config::split_layout`, which Left, Right and taking it toggle.
    SplitLayout,
    /// `/players reassign`.
    ReassignControllers,
    LeaveLobby,
    Multiplayer,
    /// `/quick`.
    QuickPlay,
    /// `/quick rejoin`.
    Rejoin,
    /// `/quick ready`, `/quick unready`.
    QuickReady,
    QuickUnready,
    /// Shows the realm's list.
    PublicLobbies,
    /// Creates a lobby, public or private as `PauseMenu::private_lobby`, which Left and Right
    /// toggle.
    NewLobby,
    LobbyName,
    /// Creates the public lobby named in `View::NameLobby`.
    CreateLobby,
    /// Shows the volumes.
    Options,
    /// Closes the menu for the help box (`help.rs`), as `/help`.
    Help,
    /// Shows the version and the licenses.
    About,
    CopyCrashLog,
    /// Shows `View::LobbyOptions`.
    LobbyOptions,
    CupWizard,
    Cup(CupItem),
    BotsMenu,
    Bots(BotsItem),
    WeaponsMenu,
    Weapons(WeaponsItem),
    /// `/lobby slots`, which Left, Right and taking it toggle.
    LobbySlots,
    /// The host's Leave lobby: asks first (`View::ConfirmCloseLobby`).
    CloseLobby,
    /// Asks first (`View::ConfirmQuit`).
    Quit,
    QuitNow,
    TrackSelect,
    /// Opens the first player's racer menu (`drive::chooser`).
    CharSelect,
    Track(u32),
    /// A volume, which Left and Right change.
    Volume(Slider),
    /// Shows the driving keys.
    Controls,
    /// Shows the display settings.
    VideoMenu,
    Video(VideoItem),
    /// A driving key, which taking waits for a key to bind.
    Control(Control),
    /// The driving keys back to the defaults.
    ResetControls,
    /// The public lobby at that place of [`PublicLobbies::shown`].
    Join(usize),
    Refresh,
    /// Back to the main view.
    Back,
    /// A line that says something and does nothing.
    Info,
}

impl Item {
    /// Whether the menu offers it `now`: the one place that says so, for the main view's rows and
    /// Multiplayer's ([`offered`]). A row whose action `lobby::commands::refusal` would turn down
    /// has no business in the menu.
    fn applies(self, now: Situation) -> bool {
        let racing = now.racing();
        match self {
            Item::QuickReady => now.ready == Some(false),
            // (Not once the countdown has told the race.)
            Item::QuickUnready => now.ready == Some(true) && !now.starting,
            // (A lobby's host restarts and ends it for everyone, as `/race restart|stop`.)
            Item::Restart | Item::EndRace => now.race == Race::Alone,
            // (Same lock as the racer menu's own key: the racers are fixed in a race or a cup.)
            Item::CharSelect => !racing && !now.racers_locked,
            Item::PlaySolo => now.place == Place::Out && !racing && now.players == 1,
            Item::SplitScreen => !racing && !now.racers_locked,
            // (In a race and a cup too: a pad may fail at any time.)
            Item::ReassignControllers => now.players > 1,
            Item::Multiplayer => now.place == Place::Out && !racing,
            Item::Rejoin => now.last_match,
            // What the lobby's next race is of. (Bots only race in a lobby: offline there's
            // nothing for them to fill.)
            Item::LobbyOptions
            | Item::CupWizard
            | Item::BotsMenu
            | Item::WeaponsMenu
            | Item::LobbySlots => now.place == Place::Host && !racing,
            // (The host's leaving takes the lobby away from everyone in it.)
            Item::CloseLobby => now.place == Place::Host,
            Item::LeaveLobby => {
                matches!(now.place, Place::Searching | Place::Match | Place::Guest)
            }
            Item::CopyCrashLog => crate::crash::crashed_last_time(),
            // A page cannot close its tab: in a browser quitting would only stop the game, on its
            // last frame.
            Item::Quit => cfg!(not(target_arch = "wasm32")),
            _ => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    item: Item,
    label: String,
    kind: Kind,
    section: bool,
    inline: bool,
    font: Font,
    /// Greyed, and neither stepped nor taken; still picked, so its help can say why.
    disabled: bool,
    /// What the row means, in the footer while it is picked.
    help: Option<Cow<'static, str>>,
    /// A button the row takes, in the footer under its help while it is picked.
    prompt: Option<Prompt>,
}

/// What removes the picked row's thing (`remove`).
const REMOVE_KEY: KeyCode = KeyCode::Delete;
const REMOVE_BUTTON: GamepadButton = GamepadButton::West;

/// The prompt of a row that [`REMOVE_KEY`] or [`REMOVE_BUTTON`] removes: `does` is what it says.
pub(crate) fn remove_prompt(does: &'static str) -> Prompt {
    Prompt::new(crate::pad_glyph::PadGlyph::Square, REMOVE_KEY, does)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Kind {
    Button,
    Value(String),
    Cycle(String),
    Field {
        text: String,
        editing: bool,
    },
    Slider(Slider),
    Preview(Icons),
    Grid(Icons),
    /// A `LevelId`; resolved through `TrackPictures` at spawn, as `items` has no `Assets<Image>`.
    TrackPicture(u32),
}

impl Entry {
    pub(crate) fn new(item: Item, label: impl Into<String>, kind: Kind) -> Entry {
        Entry {
            item,
            label: label.into(),
            kind,
            section: false,
            inline: false,
            font: Font::Middle,
            disabled: false,
            help: None,
            prompt: None,
        }
    }

    pub(crate) fn help(mut self, help: impl Into<Cow<'static, str>>) -> Entry {
        self.help = Some(help.into());
        self
    }

    pub(crate) fn prompt(mut self, prompt: Prompt) -> Entry {
        self.prompt = Some(prompt);
        self
    }

    /// Greyed and inert when `disabled`: see [`Entry::disabled`].
    pub(crate) fn disabled_if(mut self, disabled: bool) -> Entry {
        self.disabled = disabled;
        self
    }

    pub(crate) fn large(mut self) -> Entry {
        self.font = Font::Large;
        self
    }

    /// Label and value on one centred line ("Name abc"), instead of in the two columns.
    pub(crate) fn inline(mut self) -> Entry {
        self.inline = true;
        self
    }

    /// Space above this row, to set a group of rows apart. A group ends where the next starts.
    pub(crate) fn starts_section(mut self) -> Entry {
        self.section = true;
        self
    }

    /// Unpaired rows span both columns, centred. An empty label unpairs any kind, so e.g. a
    /// cycle can carry its own numbering in its value ("1. Dingo Canyon").
    fn paired(&self) -> bool {
        !self.inline && !self.label.is_empty() && !matches!(self.kind, Kind::Button | Kind::Grid(_))
    }
}

/// The window's size in pixels, for the Video page's resolution.
fn window(windows: &Query<&Window, With<bevy::window::PrimaryWindow>>) -> Option<UVec2> {
    windows.single().ok().map(|w| w.physical_size())
}

pub(crate) fn entry(item: Item, label: impl Into<String>) -> Entry {
    Entry::new(item, label, Kind::Button)
}

/// The rows of `items` that apply `now`.
fn offered(mut items: Vec<Entry>, now: Situation) -> Vec<Entry> {
    items.retain(|e| e.item.applies(now));
    items
}

/// The title of the menu and what it offers now.
fn items(
    now: Situation,
    lobby: &Lobby,
    race_on: &RaceOn,
    menu: &PauseMenu,
    public: &PublicLobbies,
    config: &Config,
    window: Option<UVec2>,
) -> (String, Vec<Entry>) {
    match menu.view {
        View::PlaySolo => {
            let items = vec![
                entry(Item::Solo(race::solo::Kind::Relic), "Relic race")
                    .help("Rules:\n- Time crates stop the clock\n- Collect all to get a -10 second bonus\n\nNOTE: you can submit your best times to the online leaderboards!"),
                entry(Item::Solo(race::solo::Kind::TimeTrial), "Time trial")
                    .help("Rules:\n- Drive the fastest possible 3-lap time\n\nNOTE: you can submit your best times to the online leaderboards!"),
                entry(Item::Leaderboards, "Leaderboards").starts_section(),
                Entry::new(
                    Item::ServerRecords,
                    SERVER_RECORDS,
                    Kind::Cycle(ON_OFF[config.server_records as usize].into()),
                )
                .inline()
                .help("Downloads the server record run so you can race its ghost."),
                entry(Item::Back, "Back").starts_section(),
            ];
            return ("Play solo".into(), items);
        }
        View::Leaderboards => {
            let items = vec![
                entry(Item::Leaderboard(race::solo::Kind::Relic), "Relic race")
                    .help("Top relic race times on this track."),
                entry(Item::Leaderboard(race::solo::Kind::TimeTrial), "Time trial")
                    .help("Top time trial times on this track."),
                entry(Item::Back, "Back").starts_section(),
            ];
            return ("Leaderboards".into(), items);
        }
        View::Multiplayer => {
            let mut items = vec![
                entry(Item::QuickPlay, "Quick play").help(
                    "Join a 3-lap race on a random track with other players. You can keep \
                     driving while it searches.",
                ),
                entry(Item::Rejoin, "Rejoin match").help(
                    "Return to your last quick play match if it's still running. Otherwise, \
                     starts a new search.",
                ),
                entry(Item::PublicLobbies, "Public lobbies").help(if config.nickname.is_empty() {
                    "Browse and join open lobbies. Set your nickname with /config set nick <name>."
                } else {
                    "Browse and join open lobbies."
                }),
                Entry::new(
                    Item::NewLobby,
                    NEW_LOBBY,
                    Kind::Cycle(LOBBY_PRIVACY[menu.private_lobby as usize].into()),
                )
                .inline()
                .help(if menu.private_lobby {
                    "Private: hidden from the list. Share the lobby address so friends can join."
                } else {
                    "Public: anyone can find and join it under Public lobbies."
                }),
            ];
            let layout = split_layout_values(now.players)[config.split_layout as usize];
            items.extend([
                Entry::new(
                    Item::SplitScreen,
                    SPLIT_SCREEN,
                    Kind::Cycle(split_screen_value(now.players)),
                )
                .inline()
                .starts_section(),
                Entry::new(Item::SplitLayout, SPLIT_LAYOUT, Kind::Cycle(layout.into()))
                    .inline()
                    .help("How the screen is divided between the players."),
            ]);
            items.push(entry(Item::Back, "Back"));
            return ("Multiplayer".into(), offered(items, now));
        }
        View::Browser => return ("Public lobbies".into(), browser_items(public)),
        View::NameLobby => {
            let name = Kind::Field {
                text: menu.lobby_name.clone(),
                editing: false,
            };
            let items = vec![
                Entry::new(Item::LobbyName, "Name", name),
                entry(Item::CreateLobby, "Create"),
                entry(Item::Back, "Back"),
            ];
            return ("Public lobby".into(), typed_into(items, menu));
        }
        View::Options => return ("Options".into(), options_items()),
        View::Controls => return ("Controls".into(), controls_items(config, menu.capturing)),
        View::Video => return ("Video".into(), video_menu::items(config, window)),
        View::About => return ("About".into(), vec![entry(Item::Back, "Back")]),
        View::LobbyOptions => {
            let items = vec![
                entry(Item::CupWizard, "Cup wizard"),
                entry(Item::BotsMenu, "Bots"),
                entry(Item::WeaponsMenu, "Weapons")
                    .help("Which weapons the crates give in races you host, and how often."),
                Entry::new(
                    Item::LobbySlots,
                    "Lobby slots",
                    Kind::Cycle(lobby.slots_now().get().to_string()),
                )
                .inline()
                .help("How many karts can race, players and bots together. 8 by default, up to 16. Bots only get the slots players leave free."),
                entry(Item::Back, "Back").starts_section(),
            ];
            return ("Lobby options".into(), offered(items, now));
        }
        View::CupWizard => {
            let items = cup_wizard::items(&menu.cup, lobby, race_on, config);
            return ("Cup wizard".into(), typed_into(items, menu));
        }
        View::Weapons | View::CupWeapons => {
            return ("Weapons".into(), weapons_menu::items(config));
        }
        View::Bots => return ("Bots".into(), bots_menu::items(lobby)),
        View::BotPool => {
            return (
                "Character pool".into(),
                bots_menu::pool_items(menu.bot_pool),
            );
        }
        View::Tracks => return ("Track select".into(), track_items()),
        View::ConfirmCloseLobby => {
            let items = vec![
                entry(Item::LeaveLobby, "Close"),
                entry(Item::Back, "Cancel"),
            ];
            return ("Close the lobby for everyone?".into(), items);
        }
        View::ConfirmQuit => {
            let items = vec![entry(Item::QuitNow, "Quit"), entry(Item::Back, "Cancel")];
            return ("Quit the game?".into(), items);
        }
        View::Main => {}
    }
    let leave = if now.place == Place::Searching {
        "Cancel search"
    } else {
        "Leave lobby"
    };
    let mut items = vec![
        entry(Item::QuickReady, "Ready").help(
            "The next race starts early once everyone is ready. Use Leave lobby to quit \
             the match.",
        ),
        entry(Item::QuickUnready, "Not ready"),
        entry(Item::Resume, "Resume"),
        entry(Item::Restart, "Restart"),
        entry(Item::EndRace, "End race").help("Return to free drive."),
        entry(Item::TrackSelect, "Track select"),
        entry(Item::CharSelect, "Character select"),
        entry(Item::PlaySolo, "Play solo"),
        entry(Item::ReassignControllers, "Reassign controllers")
            .help("Each player presses a button to join again, starting with player 1."),
        entry(Item::LobbyOptions, "Lobby options"),
        entry(Item::LeaveLobby, leave),
        entry(Item::CloseLobby, "Close lobby"),
        entry(Item::Multiplayer, "Multiplayer"),
        entry(Item::Options, "Options"),
        entry(Item::Help, "Help"),
        entry(Item::About, "About"),
        entry(Item::CopyCrashLog, "Copy crash log")
            .help("The game crashed last time. Copy the details and send them to the developer."),
        entry(Item::Quit, "Quit"),
    ];
    // (Outside a lobby it is on the Multiplayer page, which a lobby has not.)
    if now.place != Place::Out
        && let Some(at) = items.iter().position(|e| e.item == Item::PlaySolo)
    {
        let value = Kind::Cycle(split_screen_value(now.players));
        let row = Entry::new(Item::SplitScreen, SPLIT_SCREEN, value).inline();
        items.insert(at, row.help("How many players share this screen. Each takes a lobby slot."));
    }
    // A lobby's race goes on.
    let title = if now.race != Race::Shared { "Paused" } else { "Menu" };
    (title.into(), offered(items, now))
}

/// Item builders don't know about typing; the live text is overlaid here so they stay pure.
fn typed_into(mut items: Vec<Entry>, menu: &PauseMenu) -> Vec<Entry> {
    if let Some((typing, field)) = &menu.typing
        && let Some(entry) = items.iter_mut().find(|e| e.item == *typing)
        && let Kind::Field { .. } = entry.kind
    {
        entry.kind = Kind::Field {
            text: field.text.clone(),
            editing: true,
        };
    }
    items
}

fn track_items() -> Vec<Entry> {
    maps::cycle()
        .into_iter()
        .map(|id| Entry::new(Item::Track(id), maps::name(id), Kind::TrackPicture(id)).large())
        .collect()
}

/// The volumes, as retail has them (`Options_StringIDs_Audio`), and the pages past them.
fn options_items() -> Vec<Entry> {
    let volume = |slider, label| Entry::new(Item::Volume(slider), label, Kind::Slider(slider));
    vec![
        volume(Slider::Fx, "FX"),
        volume(Slider::Music, "Music"),
        volume(Slider::Voice, "Voice"),
        entry(Item::VideoMenu, "Video").starts_section(),
        entry(Item::Controls, "Controls"),
        entry(Item::Back, "Back"),
    ]
}

/// The driving keys, and "Press a key" at the one `capturing`.
fn controls_items(config: &Config, capturing: Option<Control>) -> Vec<Entry> {
    let mut items: Vec<Entry> = Control::ALL
        .iter()
        .map(|&control| {
            let value = if capturing == Some(control) {
                "Press a key".into()
            } else {
                config.controls.describe(control)
            };
            Entry::new(Item::Control(control), control.label(), Kind::Value(value))
        })
        .collect();
    items.push(entry(Item::ResetControls, "Reset"));
    items.push(entry(Item::Back, "Back"));
    items
}

/// The realm's lobbies, one to a row: the name, the players, and if it is not simply a lobby we
/// can join, why not.
fn browser_items(public: &PublicLobbies) -> Vec<Entry> {
    let mut items = Vec::new();
    match &public.status {
        Status::Idle | Status::Loading => items.push(entry(Item::Info, "Looking...")),
        Status::Outdated => {
            items.push(entry(Item::Info, "Please update"));
            items.push(entry(Item::Info, "to see public lobbies"));
        }
        Status::Failed => {
            items.push(entry(Item::Info, "Could not reach the realm"));
            items.push(entry(Item::Refresh, "Try again"));
        }
        Status::Loaded(lobbies) => {
            let (shown, more) = public.shown();
            if lobbies.is_empty() {
                items.push(entry(Item::Info, "No public lobbies"));
            }
            for (i, lobby) in shown.iter().enumerate() {
                let name: String = lobby.name.chars().take(NAME_SHOWN).collect();
                let note = if !lobby.compatible {
                    "  other version"
                } else if lobby.racing {
                    "  racing"
                } else {
                    ""
                };
                let label = format!("{name}  {}/{}{note}", lobby.players, lobby.max_players);
                items.push(entry(Item::Join(i), label));
            }
            if more > 0 {
                items.push(entry(Item::Info, format!("and {more} more")));
            }
            items.push(entry(Item::Refresh, "Refresh"));
        }
    }
    items.push(entry(Item::Back, "Back"));
    items
}

/// The most chars of a lobby's name a row shows: the font is wide, and the screen is not.
pub(crate) const NAME_SHOWN: usize = 20;

/// A volume's wedge, in texels across and down, as long as retail's when its labels are as wide
/// as these (`380 - 30` less the widest), and its knob: a white bar in a black one a texel bigger
/// all round.
const TRACK: usize = 160;
const TRACK_HEIGHT: usize = 10;
const KNOB: usize = 5;
const KNOB_HEIGHT: usize = 12;
/// `Options_VolumeSlider_Colors`: the wedge's colour at its point, and at its end.
const WEDGE_FROM: [u8; 3] = [0, 0, 0x20];
const WEDGE_TO: [u8; 3] = [0x80, 0x80, 0xff];
/// How fast a held key slides a volume, in percent a second: retail's 4 of 255 a frame, at 30
/// frames a second.
const SLIDE_PER_SECOND: f32 = 4.0 / 255.0 * 100.0 * 30.0;

/// How far the left stick is pushed to count as the D-pad: past 0x20 or 0xe0 of retail's 0 to
/// 0xff, 0x80 being the middle (`GAMEPAD_ProcessHold`'s analog buttons).
const STICK_PUSHED: f32 = 0x60 as f32 / 127.0;

/// The about page's lines shown at once, and their height in texels of the 2D art.
const ABOUT_LINES: usize = 22;
const ABOUT_TEXELS: f32 = 5.0;
/// Between the panel and its footer, in texels.
const FOOTER_GAP: usize = 3;
pub(crate) const FOOTER_TEXELS: f32 = 6.0;
/// The least width of a page with a footer, out to the panel's border, in texels: a narrow
/// page's help would wrap every few words. The panel widens to it, not the footer past the
/// panel.
const FOOTER_MIN_WIDTH: usize = 280;
/// [`spawn_panel`]'s, across, in texels.
const PANEL_PADDING_X: usize = 12;
const PANEL_BORDER: usize = 1;
/// [`PANEL`] nearly opaque: the race behind washed the text out.
const FOOTER_BACKGROUND: Color = Color::srgba(0.04, 0.04, 0.06, 0.92);
/// White against the items' orange: the help box's paragraphs (`help.rs`) are too.
pub(crate) const FOOTER_TEXT: Color = Color::WHITE;

/// The most the items take down, in texels of the 2D art (of its 240): taller, they scroll.
const LIST_TEXELS: usize = 180;
/// An item's height: a line of the middle font and its padding.
const ROW_TEXELS: usize = Font::Middle.line_height() + 4;
const ROW_PADDING: usize = 2;
const SECTION_GAP: usize = 10;
/// Between an inline row's label and its value.
const INLINE_GAP: usize = 8;

/// The panel behind the items, the line around it, and its shadow.
pub(crate) const PANEL: Color = Color::srgba(0.04, 0.04, 0.06, 0.75);
pub(crate) const BORDER: Color = Color::srgb(0.5, 0.85, 0.85);
const SHADOW: Color = Color::srgba(0.0, 0.0, 0.0, 0.5);

/// The menu on screen, and what it was built for.
#[derive(Component)]
struct Shown {
    items: Vec<Entry>,
    title: String,
    /// Under the title, as the lobby's countdown has the track under it: Play solo's track.
    subtitle: Option<String>,
}

/// The items, which scroll when they do not fit.
#[derive(Component)]
struct List;

/// The picked row's [`Entry::help`] and [`Entry::prompt`], in a box under the panel. Only there
/// when some row of the view has either.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Footer {
    Box,
    Help,
    Prompt,
}

/// The help text's source, with its tint markup: what its `Text` and spans were built from.
#[derive(Component)]
struct Markup(String);

/// A cell of an item, and the item's place in the menu.
#[derive(Component)]
struct Row(usize);

/// The knob of a volume.
#[derive(Component)]
struct Knob(Slider);

/// The picture of a volume's wedge.
#[derive(Resource)]
struct Wedge(Handle<Image>);

/// Item index, for re-tinting with the row's pick.
#[derive(Component)]
struct Arrow(usize);

/// A track row's bordered block of name and badges (item index), which has
/// [`rect_menu::bar`](crate::rect_menu::bar) behind it when picked, as F3's rows do.
#[derive(Component)]
struct TrackBlock(usize);

/// White so that `ImageNode::color` can tint them like the row's text.
#[derive(Resource)]
struct Arrows {
    left: Handle<Image>,
    right: Handle<Image>,
}

#[derive(SystemParam)]
struct Art<'w> {
    wedge: Res<'w, Wedge>,
    arrows: Res<'w, Arrows>,
    sheets: ResMut<'w, icon_grid::Sheets>,
    textures: Res<'w, crate::Textures>,
    images: ResMut<'w, Assets<Image>>,
    pictures: ResMut<'w, TrackPictures>,
    badges: Option<Res<'w, crate::track_badges::TrackBadges>>,
}

const ARROW: usize = 4;

const NEW_LOBBY: &str = "Create lobby";
const SPLIT_SCREEN: &str = "Split screen";
const SERVER_RECORDS: &str = "Server record ghost";
/// Indexed by `Config::server_records`.
const ON_OFF: [&str; 2] = ["Off", "On"];

fn split_screen_value(players: usize) -> String {
    match players {
        1 => "Off".into(),
        n => format!("{n} players"),
    }
}

const SPLIT_LAYOUT: &str = "Layout";

/// `Item::SplitLayout`'s options for `players`, by `SplitLayout::ALL`.
fn split_layout_values(players: usize) -> [&'static str; 2] {
    match players {
        2 => ["Stacked", "Side by side"],
        7 | 8 => ["3x3", "4x2"],
        _ => ["Wide", "Tall"],
    }
}
/// `Item::NewLobby`'s options, by `PauseMenu::private_lobby`.
const LOBBY_PRIVACY: [&str; 2] = ["Public", "Private"];
const ARROW_HEIGHT: usize = 7;
const ARROW_GAP: usize = 4;

const CARET: usize = 2;

/// A track's picture is fitted into this, in texels: the disc's pictures (169x71) at half, four
/// rows to the page. Maps' pictures (captures, minimaps) have other shapes.
const TRACK_PICTURE: UVec2 = UVec2::new(85, 36);
/// The picture's box and the row's padding; taller than the large font's line.
const TRACK_ROW_TEXELS: usize = TRACK_PICTURE.y as usize + 2 * ROW_PADDING;

pub struct PausePlugin;

impl Plugin for PausePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PauseMenu>()
            .init_resource::<PublicLobbies>()
            .init_resource::<icon_grid::Sheets>()
            .add_systems(Startup, (make_wedge, make_arrows))
            .add_message::<HoldSound>()
            .add_systems(Update, public_lobbies::poll.run_if(crate::drive::driving))
            .add_systems(
                PreUpdate,
                input
                    .after(InputSystems)
                    .after(crate::command::capture)
                    .run_if(crate::drive::driving),
            )
            .add_systems(PostUpdate, hold_sounds)
            .add_systems(Update, show.run_if(crate::drive::driving))
            .add_systems(OnExit(crate::Mode::Drive), close_on_leave);
    }
}

/// The menu's `input` and `show` run only in `Mode::Drive`: one left open into another mode could
/// not be closed there, and would hold the clock (`Hold::on`) the whole time, the podium's too.
fn close_on_leave(mut commands: Commands, mut menu: ResMut<PauseMenu>, shown: Query<Entity, With<Shown>>) {
    if menu.open {
        menu.open = false;
        go_to(&mut menu, View::Main);
    }
    for entity in &shown {
        commands.entity(entity).despawn();
    }
}

/// Opens and closes the menu, moves the pick and takes an item, with the menu's sounds
/// (`MainFreeze_IfPressStart`). What it opens and closes is the pause's: [`Hold`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn input(
    mut menu: ResMut<PauseMenu>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut key_events: MessageReader<KeyboardInput>,
    mut focus_lost: MessageReader<KeyboardFocusLost>,
    mut wheel: MessageReader<MouseWheel>,
    size: Res<TexelSize>,
    mut pads: crate::drive::Pads,
    lobby: Res<Lobby>,
    (here, race_on, level, players, windows): (
        Here,
        Res<RaceOn>,
        Res<LevelNumber>,
        Res<crate::drive::LocalPlayers>,
        Query<&Window, With<bevy::window::PrimaryWindow>>,
    ),
    mut public: ResMut<PublicLobbies>,
    mut config: ResMut<Config>,
    time: Res<Time<Real>>,
    (sounds, mut hold_sound): (Option<Res<Sounds>>, MessageWriter<HoldSound>),
    mut actions: MessageWriter<Action>,
    mut toasts: MessageWriter<Toast>,
    mut exit: MessageWriter<AppExit>,
) {
    // (The menu resets the keys every frame, so they no longer tell which are held.)
    let mut first_press = None;
    // With the repeats, for the about page.
    let mut list_keys = 0i32;
    let key_events: Vec<KeyboardInput> = key_events.read().cloned().collect();
    for event in &key_events {
        if event.state == ButtonState::Pressed && !event.repeat {
            first_press = first_press.or(Some(event.key_code));
        }
        if event.state == ButtonState::Pressed {
            list_keys = list_keys.saturating_add(accordion::key_lines(event.key_code, ABOUT_LINES));
        }
        let way = match event.key_code {
            KeyCode::ArrowLeft | KeyCode::KeyA => -1,
            KeyCode::ArrowRight | KeyCode::KeyD => 1,
            _ => continue,
        };
        match event.state {
            ButtonState::Pressed => menu.slide_keys = way,
            ButtonState::Released if menu.slide_keys == way => menu.slide_keys = 0,
            ButtonState::Released => {}
        }
    }
    if focus_lost.read().count() > 0 {
        menu.slide_keys = 0;
    }
    let wheel: Vec<MouseWheel> = wheel.read().cloned().collect();
    let font_size = size.0.y * ABOUT_TEXELS;
    let wheeled: f32 = wheel
        .iter()
        .map(|event| accordion::wheel_lines(event, font_size))
        .sum();
    // The items' list scrolls by rows.
    let row = size.0.y * PageLayout::of(menu.view).row as f32;
    let wheeled_px: f32 = wheel
        .iter()
        .map(|event| accordion::wheel_lines(event, row) * row)
        .sum();
    let view = menu.view;
    let was_open = menu.open;
    let offline = !race_on.shared();
    let sound = |id| {
        if let Some(sounds) = &sounds {
            sounds.menu(id);
        }
    };
    // The ready check (`match_found.rs`) goes under the menu: a match found takes the menu down,
    // once, so that it can be opened again over the box.
    if let Some(Queue::Found {
        at,
        accepted: false,
        ..
    }) = &lobby.queue
        && menu.ready_check != Some(*at)
    {
        menu.ready_check = Some(*at);
        if menu.open {
            menu.open = false;
            go_to(&mut menu, View::Main);
            return finish(was_open, &menu, &mut keys, &mut pads);
        }
    }
    // What the view was opened for is gone. (What it has to send goes all the same.)
    let now = here.situation();
    if menu.open && !menu.view.applies(now) {
        leave(&menu, &lobby, &mut actions, &mut toasts);
        go_to(&mut menu, View::Main);
    }
    let key = |codes: &[KeyCode]| codes.iter().any(|&k| keys.just_pressed(k));
    let pad = |button: GamepadButton| pads.iter().any(|p| p.just_pressed(button));
    // The left stick of the first pad that has it pushed, as the D-pad: tapped as it is pushed
    // past the line, and held as long as it is.
    let stick = pads
        .iter()
        .map(|p| p.left_stick())
        .find(|s| *s != Vec2::ZERO)
        .unwrap_or(Vec2::ZERO);
    let way = |v: f32| (v > STICK_PUSHED) as i32 - (v < -STICK_PUSHED) as i32;
    let pushed = IVec2::new(way(stick.x), way(stick.y));
    let stick_tap = |y: i32| pushed.y == y && menu.stick.y != y;
    let (stick_up, stick_down) = (stick_tap(1), stick_tap(-1));
    let stick_tap_x = |x: i32| pushed.x == x && menu.stick.x != x;
    let (stick_left, stick_right) = (stick_tap_x(-1), stick_tap_x(1));
    menu.stick = pushed;
    if let Some(control) = menu.capturing.filter(|_| menu.open) {
        menu.clicked = None;
        if first_press == Some(KeyCode::Escape)
            || pad(GamepadButton::North)
            || pad(GamepadButton::Start)
        {
            menu.capturing = None;
            sound(MENU_BACK_SFX);
        } else if let Some(key) = first_press {
            let refuse = |why: String| Toast::error(why, 3000);
            if let Some(what) = controls::taken(key) {
                toasts.write(refuse(format!("{} {what}", controls::label(key))));
            } else if !controls::bindable(key) {
                toasts.write(refuse("That key cannot be bound".into()));
            } else {
                config.controls.bind(control, key);
                menu.capturing = None;
                menu.unsaved = true;
                sound(MENU_TAKE_SFX);
            }
        }
        save(&mut menu, &config, &mut toasts);
        return finish(was_open, &menu, &mut keys, &mut pads);
    }
    if let Some((item, mut field)) = menu.typing.take().filter(|_| menu.open) {
        menu.clicked = None;
        let mut typed = key_events
            .iter()
            .map(|event| field.key(event))
            .find(|typed| *typed != Typed::Typing);
        if pad(GamepadButton::North) || pad(GamepadButton::Start) {
            typed = Some(Typed::Cancelled(String::new()));
        }
        let pad_way = (pad(GamepadButton::DPadDown) || stick_down) as i32
            - (pad(GamepadButton::DPadUp) || stick_up) as i32;
        if typed.is_none() && pad_way != 0 {
            typed = Some(Typed::Moved(field.text.clone(), pad_way));
        }
        match typed {
            None | Some(Typed::Typing) => menu.typing = Some((item, field)),
            Some(Typed::Done(text)) => {
                commit(item, text, true, &mut menu, &config, &mut actions);
                sound(MENU_TAKE_SFX);
            }
            Some(Typed::Moved(text, way)) => {
                commit(item, text, false, &mut menu, &config, &mut actions);
                let (_, items) = items(now, &lobby, &race_on, &menu, &public, &config, window(&windows));
                navigate(&mut menu, &items, IVec2::new(0, way));
                menu.follow = true;
                sound(MENU_MOVE_SFX);
            }
            Some(Typed::Cancelled(_)) => {
                cancel(item, &mut menu);
                sound(MENU_BACK_SFX);
            }
        }
        return finish(was_open, &menu, &mut keys, &mut pads);
    }
    // In a submenu Escape is Back (below); P and Start still close the menu from anywhere.
    let in_submenu = menu.open && menu.view != View::Main;
    if (key(&[KeyCode::Escape]) && !in_submenu)
        || key(&[KeyCode::KeyP])
        || pad(GamepadButton::Start)
    {
        if menu.open && !leave(&menu, &lobby, &mut actions, &mut toasts) {
            sound(MENU_BACK_SFX);
            return finish(was_open, &menu, &mut keys, &mut pads);
        }
        menu.open = !menu.open;
        menu.view = View::Main;
        menu.selected = 0;
        menu.scroll = 0.0;
        menu.clicked = None;
        menu.capturing = None;
        menu.typing = None;
        menu.grid_cursor = 0;
        test_sound(&menu, &race_on, &config, &time, sounds.as_deref());
        hold_sound.write(HoldSound(MENU_TAKE_SFX));
        save(&mut menu, &config, &mut toasts);
        return finish(was_open, &menu, &mut keys, &mut pads);
    } else if menu.open {
        let (_, items) = items(now, &lobby, &race_on, &menu, &public, &config, window(&windows));
        let enter = key(&[KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space])
            || pad(GamepadButton::South);
        let about = menu.view == View::About;
        if let Some(list) = menu.about.as_mut().filter(|_| about) {
            let held = |button| pads.iter().any(|p| p.pressed(button)) as i32;
            let taps = (pad(GamepadButton::DPadDown) || stick_down) as i32
                - (pad(GamepadButton::DPadUp) || stick_up) as i32;
            let pages =
                pad(GamepadButton::RightTrigger) as i32 - pad(GamepadButton::LeftTrigger) as i32;
            let steer = Steer {
                lines: list_keys.saturating_add(taps + pages * ABOUT_LINES as i32),
                held: held(GamepadButton::DPadDown) - held(GamepadButton::DPadUp) - pushed.y,
                wheel: wheeled,
                take: enter,
            };
            if list.steer(steer, time.delta_secs()) {
                sound(MENU_TAKE_SFX);
            }
        } else {
            let up =
                key(&[KeyCode::ArrowUp, KeyCode::KeyW]) || pad(GamepadButton::DPadUp) || stick_up;
            let down = key(&[KeyCode::ArrowDown, KeyCode::KeyS])
                || pad(GamepadButton::DPadDown)
                || stick_down;
            let left = key(&[KeyCode::ArrowLeft, KeyCode::KeyA])
                || pad(GamepadButton::DPadLeft)
                || stick_left;
            let right = key(&[KeyCode::ArrowRight, KeyCode::KeyD])
                || pad(GamepadButton::DPadRight)
                || stick_right;
            let way = IVec2::new(right as i32 - left as i32, down as i32 - up as i32);
            if way != IVec2::ZERO && navigate(&mut menu, &items, way) {
                menu.follow = true;
                sound(MENU_MOVE_SFX);
            }
            let cycle = matches!(
                items.get(menu.selected),
                Some(Entry {
                    kind: Kind::Cycle(_),
                    ..
                })
            );
            if way.x != 0 && cycle && menu.stepped.is_none() {
                menu.stepped = Some((menu.selected, way.x));
            }
            // (`show` keeps it within the list.)
            menu.scroll += wheeled_px;
        }
        if let Some((i, way)) = menu.stepped.take()
            && let Some(entry) = items.get(i).filter(|e| !e.disabled)
            && step(
                entry.item,
                way,
                &mut menu,
                &mut config,
                (&lobby, players.0, window(&windows)),
                &mut actions,
            )
        {
            sound(MENU_MOVE_SFX);
        }
        if (key(&[REMOVE_KEY]) || pad(REMOVE_BUTTON))
            && let Some(entry) = items.get(menu.selected)
            && remove(entry.item, &mut menu, &config)
        {
            sound(MENU_BACK_SFX);
        }
        if let Some((grid, icon)) = menu.icon_taken.take()
            && let Some(entry) = items.get(grid)
            && take_icon(entry.item, icon, &mut menu, &config, &mut actions)
        {
            sound(MENU_TAKE_SFX);
        }
        // (On the about page taking is for the list, and Back is clicked.)
        let taken = if enter && menu.view != View::About {
            Some(menu.selected)
        } else {
            menu.clicked.take()
        };
        let taken_entry = taken.and_then(|i| items.get(i)).filter(|e| !e.disabled);
        let taken_item = match taken_entry {
            // The one cycle that taking doesn't step: it's the action, the cycle its option.
            Some(Entry {
                item: Item::NewLobby,
                ..
            }) => {
                sound(MENU_TAKE_SFX);
                Some(Item::NewLobby)
            }
            Some(Entry {
                item,
                kind: Kind::Cycle(_),
                ..
            }) => {
                if step(
                    *item,
                    1,
                    &mut menu,
                    &mut config,
                    (&lobby, players.0, window(&windows)),
                    &mut actions,
                ) {
                    sound(MENU_MOVE_SFX);
                }
                None
            }
            Some(Entry {
                item,
                kind: Kind::Field { .. },
                ..
            }) => {
                menu.typing = field(*item, &mut menu, &config).map(|field| (*item, field));
                sound(MENU_TAKE_SFX);
                None
            }
            Some(Entry {
                item,
                kind: Kind::Grid(_),
                ..
            }) => {
                let icon = menu.grid_cursor;
                if take_icon(*item, icon, &mut menu, &config, &mut actions) {
                    sound(MENU_TAKE_SFX);
                }
                None
            }
            Some(Entry {
                kind: Kind::Slider(_),
                ..
            }) => None,
            Some(entry) => {
                sound(MENU_TAKE_SFX);
                Some(entry.item)
            }
            None => None,
        };
        if let Some(&Entry {
            kind: Kind::Slider(slider),
            ..
        }) = items.get(menu.selected)
        {
            let pad_way = |button| pads.iter().any(|p| p.pressed(button)) as i32;
            let way = menu.slide_keys + pad_way(GamepadButton::DPadRight)
                - pad_way(GamepadButton::DPadLeft)
                + pushed.x;
            slide(
                &mut menu,
                &mut config,
                slider,
                way.signum(),
                time.delta_secs(),
            );
        } else {
            // Only a key pressed on a slider slides it: macOS can swallow the release of the key that
            // toggled fullscreen, which would slide the first volume come back to.
            menu.slide_keys = 0;
        }
        if key(&[KeyCode::Backspace, KeyCode::Escape]) || pad(GamepadButton::North) {
            sound(MENU_BACK_SFX);
            if menu.view != View::Main {
                if leave(&menu, &lobby, &mut actions, &mut toasts) {
                    menu.view = menu.view.parent();
                    menu.selected = 0;
                }
            } else {
                menu.open = false;
            }
        }
        match taken_item {
            Some(Item::Resume) => menu.open = false,
            // A race alone starts over as a race, with its lights (the lobby's).
            Some(Item::Restart) => {
                menu.open = false;
                actions.write(Action::RestartRace);
            }
            // (Its pick or its leaving sounds the pause's end.)
            Some(Item::CharSelect) => {
                menu.open = false;
                actions.write(Action::RacerMenu);
            }
            // (Closed, as the presses that join are the menu's while it is open.)
            Some(Item::ReassignControllers) => {
                menu.open = false;
                actions.write(Action::ReassignControllers);
            }
            Some(Item::EndRace) => {
                menu.open = false;
                actions.write(Action::StopRace);
            }
            Some(Item::Solo(kind)) => {
                menu.open = false;
                actions.write(Action::StartSolo(kind));
            }
            Some(Item::ServerRecords) => toggle_server_records(&mut menu, &mut config),
            Some(Item::SplitLayout) => toggle_split_layout(&config, &mut actions),
            // Closed, as the menu hides the table.
            Some(Item::Leaderboard(kind)) => {
                menu.open = false;
                actions.write(Action::ScoreTop { kind, track: None });
            }
            Some(Item::LeaveLobby) => {
                menu.open = false;
                actions.write(Action::CloseLobby);
            }
            Some(Item::PlaySolo) => {
                menu.view = View::PlaySolo;
                menu.selected = 0;
            }
            Some(Item::Leaderboards) => {
                menu.view = View::Leaderboards;
                menu.selected = 0;
            }
            Some(Item::Multiplayer) => {
                menu.view = View::Multiplayer;
                menu.selected = 0;
            }
            Some(Item::QuickPlay) => {
                menu.open = false;
                actions.write(Action::QuickPlay { rejoin: false });
            }
            Some(Item::Rejoin) => {
                menu.open = false;
                actions.write(Action::QuickPlay { rejoin: true });
            }
            Some(Item::QuickReady) => {
                menu.open = false;
                actions.write(Action::QuickReady);
            }
            Some(Item::QuickUnready) => {
                menu.open = false;
                actions.write(Action::QuickUnready);
            }
            Some(Item::NewLobby) if menu.private_lobby => {
                menu.open = false;
                actions.write(Action::CreateLobby { public: None });
            }
            Some(Item::NewLobby) => {
                // (A browser's std hasher has fixed keys: the time is what differs there.)
                let seed = RandomState::new().hash_one(time.elapsed().as_nanos());
                menu.lobby_name = suggest::lobby_name_at(seed % suggest::LOBBY_NAME_COUNT);
                menu.view = View::NameLobby;
                menu.selected = 0;
                menu.typing =
                    field(Item::LobbyName, &mut menu, &config).map(|f| (Item::LobbyName, f));
            }
            Some(Item::CreateLobby) => create_public(&mut menu, &mut actions),
            Some(Item::PublicLobbies) => {
                menu.view = View::Browser;
                menu.selected = 0;
                public.refresh();
            }
            Some(Item::Options) => {
                menu.view = View::Options;
                menu.selected = 0;
            }
            Some(Item::Help) => {
                menu.open = false;
                actions.write(Action::Help(None));
            }
            Some(Item::About) => {
                menu.view = View::About;
                menu.selected = 0;
                menu.about.get_or_insert_with(|| about::list(ABOUT_LINES));
            }
            Some(Item::CopyCrashLog) => {
                actions.write(Action::CopyCrashLog);
            }
            Some(Item::Refresh) => public.refresh(),
            Some(Item::Back) => {
                if leave(&menu, &lobby, &mut actions, &mut toasts) {
                    menu.view = menu.view.parent();
                    menu.selected = 0;
                }
            }
            Some(Item::Controls) => {
                menu.view = View::Controls;
                menu.selected = 0;
            }
            Some(Item::VideoMenu) => {
                menu.view = View::Video;
                menu.selected = 0;
            }
            Some(Item::Control(control)) => menu.capturing = Some(control),
            Some(Item::ResetControls) => {
                actions.write(Action::ResetControls);
            }
            Some(Item::Join(i)) => {
                if let Some(found) = public.shown().0.get(i) {
                    actions.write(Action::JoinLobby(net::Ticket {
                        id: found.id,
                        relay: None,
                    }));
                    menu.open = false;
                }
            }
            Some(Item::LobbyOptions) => {
                menu.view = View::LobbyOptions;
                menu.selected = 0;
            }
            Some(Item::CupWizard) => {
                menu.view = View::CupWizard;
                menu.selected = 0;
            }
            Some(Item::Cup(item)) => {
                let menu = &mut *menu;
                let go = cup_wizard::take(
                    item,
                    cup_wizard::Take {
                        slot: &mut menu.cup,
                        config: &config,
                        actions: &mut actions,
                        now: time.elapsed_secs(),
                    },
                );
                match go {
                    Go::Stay => {}
                    Go::To(view) => {
                        menu.view = view;
                        menu.selected = 0;
                    }
                    Go::Close => menu.open = false,
                }
            }
            Some(Item::BotsMenu) => {
                menu.view = View::Bots;
                menu.selected = 0;
            }
            Some(Item::Bots(item)) => {
                if let Some(view) = bots_menu::take(item, lobby.bots, &mut menu.bot_pool) {
                    menu.view = view;
                    menu.selected = 0;
                }
            }
            Some(Item::WeaponsMenu) => {
                menu.view = View::Weapons;
                menu.selected = 0;
            }
            Some(Item::Weapons(item)) => {
                write(&mut actions, weapons_menu::take(item));
            }
            Some(Item::TrackSelect) => {
                menu.view = View::Tracks;
                menu.selected = track_items()
                    .iter()
                    .position(|e| e.item == Item::Track(level.0))
                    .unwrap_or(0);
                menu.follow = true;
            }
            Some(Item::Track(id)) => {
                menu.open = false;
                actions.write(Action::Track(id));
            }
            Some(
                Item::Info
                | Item::Volume(_)
                | Item::LobbyName
                | Item::SplitScreen
                | Item::LobbySlots
                | Item::Video(_),
            )
            | None => {}
            Some(Item::CloseLobby) => {
                menu.view = View::ConfirmCloseLobby;
                // (On Cancel, as Quit's.)
                menu.selected = 1;
            }
            Some(Item::Quit) => {
                menu.view = View::ConfirmQuit;
                // (On Cancel: taking Quit twice by habit must not quit.)
                menu.selected = 1;
            }
            Some(Item::QuitNow) => {
                exit.write(AppExit::Success);
            }
        }
        // Another view starts at its top.
        if menu.view != view {
            menu.scroll = 0.0;
            menu.grid_cursor = 0;
        }
        test_sound(&menu, &race_on, &config, &time, sounds.as_deref());
        // Leaving the pause cuts the sound of what left it, but a leaderboard's (it goes up over
        // the race, and taking it is not a way out of the pause) and a solo run's (it starts one).
        let heard = matches!(taken_item, Some(Item::Leaderboard(_) | Item::Solo(_)));
        if offline && !menu.open && heard {
            hold_sound.write(HoldSound(MENU_TAKE_SFX));
        }
    }
    save(&mut menu, &config, &mut toasts);
    finish(was_open, &menu, &mut keys, &mut pads);
}

/// `way` is screen order (+y down). A grid gets first claim on the move; only `Steered::Off`
/// moves the selection out of it. Across moves on non-grid rows return false: cycles step
/// separately, via `stepped`.
fn navigate(menu: &mut PauseMenu, items: &[Entry], way: IVec2) -> bool {
    let grid = |entry: Option<&Entry>| match entry {
        Some(Entry {
            kind: Kind::Grid(icons),
            ..
        }) => Some((icons.cells.len(), icons.columns)),
        _ => None,
    };
    if let Some((len, columns)) = grid(items.get(menu.selected)) {
        match icon_grid::steer(&mut menu.grid_cursor, len, columns, way) {
            Steered::Moved => return true,
            Steered::Stayed => return false,
            Steered::Off(_) => {}
        }
    }
    if way.y == 0 || items.is_empty() {
        return false;
    }
    let count = items.len() as i32;
    menu.selected = (menu.selected as i32 + way.y.signum()).rem_euclid(count) as usize;
    if let Some((len, columns)) = grid(items.get(menu.selected)) {
        menu.grid_cursor = icon_grid::entered(len, columns, way.y.signum());
    }
    true
}

/// Returns whether anything changed, for the sound. `actions`: for rows whose state isn't the
/// menu's or the config's (the bots, in `Lobby`), which change once the action has run.
fn step(
    item: Item,
    way: i32,
    menu: &mut PauseMenu,
    config: &mut Config,
    (lobby, players, window): (&Lobby, usize, Option<UVec2>),
    actions: &mut MessageWriter<Action>,
) -> bool {
    match item {
        Item::SplitScreen => {
            let n = (players as i32 - 1 + way).rem_euclid(crate::drive::MAX_PLAYERS as i32) + 1;
            actions.write(Action::Players(Some(n as u8)));
            true
        }
        Item::Cup(item) => cup_wizard::step(item, way, &mut menu.cup, config),
        Item::Weapons(item) => write(actions, weapons_menu::step(item, config)),
        Item::Bots(item) => write(actions, bots_menu::step(item, way, lobby.bots, lobby.slots_now())),
        Item::LobbySlots => {
            let raised = lobby.slots_now().get() == net::MAX_SLOTS;
            let to = if raised { net::MAX_PLAYERS } else { net::MAX_SLOTS };
            actions.write(Action::LobbySlots(Some(net::Slots::new(to as u8))));
            true
        }
        Item::Video(item) => write(actions, video_menu::step(item, way, config, window)),
        Item::NewLobby => {
            menu.private_lobby ^= true;
            true
        }
        Item::ServerRecords => {
            toggle_server_records(menu, config);
            true
        }
        Item::SplitLayout => {
            toggle_split_layout(config, actions);
            true
        }
        _ => false,
    }
}

fn toggle_server_records(menu: &mut PauseMenu, config: &mut Config) {
    config.server_records ^= true;
    menu.unsaved = true;
}

fn toggle_split_layout(config: &Config, actions: &mut MessageWriter<Action>) {
    use crate::drive::SplitLayout;
    actions.write(Action::SplitLayout(Some(match config.split_layout {
        SplitLayout::Wide => SplitLayout::Tall,
        SplitLayout::Tall => SplitLayout::Wide,
    })));
}

/// Whether the view may be left (Back, Backspace, or closing the menu), with what leaving it
/// sends. Every way out of a view must ask: a view's draft is only sent from here.
fn leave(
    menu: &PauseMenu,
    lobby: &Lobby,
    actions: &mut MessageWriter<Action>,
    toasts: &mut MessageWriter<Toast>,
) -> bool {
    let left = match menu.view {
        View::BotPool => bots_menu::leave_pool(menu.bot_pool, lobby.bots),
        _ => Ok(None),
    };
    match left {
        Ok(action) => {
            write(actions, action);
            true
        }
        Err(why) => {
            toasts.write(Toast::error(why, 2000));
            false
        }
    }
}

/// Shows `view` from its top, with nothing of the one before going on.
fn go_to(menu: &mut PauseMenu, view: View) {
    menu.view = view;
    menu.selected = 0;
    menu.scroll = 0.0;
    menu.clicked = None;
    menu.capturing = None;
    menu.typing = None;
    menu.grid_cursor = 0;
}

fn write(actions: &mut MessageWriter<Action>, action: Option<Action>) -> bool {
    action.map(|action| actions.write(action)).is_some()
}

fn remove(item: Item, menu: &mut PauseMenu, config: &Config) -> bool {
    match item {
        Item::Cup(item) => cup_wizard::remove(item, &mut menu.cup, config),
        _ => false,
    }
}

fn field(item: Item, menu: &mut PauseMenu, config: &Config) -> Option<TextField> {
    match item {
        Item::Cup(item) => cup_wizard::field(item, &mut menu.cup, config),
        Item::LobbyName => Some(TextField::new(
            menu.lobby_name.clone(),
            net::MAX_LOBBY_NAME,
            net::is_lobby_name_char,
        )),
        _ => None,
    }
}

/// `submit`: Enter, rather than moving off the field.
fn commit(
    item: Item,
    text: String,
    submit: bool,
    menu: &mut PauseMenu,
    config: &Config,
    actions: &mut MessageWriter<Action>,
) {
    match item {
        Item::Cup(item) => cup_wizard::commit(item, text, &mut menu.cup, config),
        Item::LobbyName => {
            menu.lobby_name = text;
            if submit {
                create_public(menu, actions);
            }
        }
        _ => {}
    }
}

/// Escape on a field. The field is the name dialog's whole point, so there it backs out of the
/// dialog; elsewhere it only gives the text back (which `commit` never saw).
fn cancel(item: Item, menu: &mut PauseMenu) {
    if item == Item::LobbyName {
        menu.view = menu.view.parent();
        menu.selected = 0;
        menu.scroll = 0.0;
        menu.grid_cursor = 0;
    }
}

/// Can't fail: the field only admits `net::is_lobby_name_char`s up to `MAX_LOBBY_NAME`, which is
/// all `net::lobby_name` checks; it still collapses the spaces. An empty name is the realm's
/// default (`Lobby::host`).
fn create_public(menu: &mut PauseMenu, actions: &mut MessageWriter<Action>) {
    let Ok(name) = net::lobby_name(&menu.lobby_name) else {
        return;
    };
    menu.open = false;
    actions.write(Action::CreateLobby { public: Some(name) });
}

/// Returns whether anything changed, for the sound.
fn take_icon(
    item: Item,
    icon: usize,
    menu: &mut PauseMenu,
    config: &Config,
    actions: &mut MessageWriter<Action>,
) -> bool {
    match item {
        Item::Weapons(item) => write(actions, weapons_menu::take_icon(item, icon, config)),
        Item::Bots(item) => bots_menu::take_icon(item, icon, &mut menu.bot_pool),
        _ => false,
    }
}

/// Moves volume `slider` the `way` a key is held (-1, 0 or 1) for `seconds`, in whole percents.
fn slide(menu: &mut PauseMenu, config: &mut Config, slider: Slider, way: i32, seconds: f32) {
    if way == 0 {
        menu.slid = 0.0;
        return;
    }
    menu.slid += way as f32 * SLIDE_PER_SECOND * seconds;
    let whole = menu.slid.trunc();
    menu.slid -= whole;
    if whole != 0.0 {
        let to = (volume(config, slider) as f32 + whole).clamp(0.0, 100.0) as u8;
        set_volume(config, menu, slider, to);
    }
}

/// The config's volume `slider`, 0 to 100.
fn volume(config: &Config, slider: Slider) -> u8 {
    match slider {
        Slider::Fx => config.volume_fx,
        Slider::Music => config.volume_music,
        Slider::Voice => config.volume_voice,
    }
}

/// Sets the config's volume `slider` to `percent`, if it is another.
fn set_volume(config: &mut Config, menu: &mut PauseMenu, slider: Slider, percent: u8) {
    if volume(config, slider) != percent {
        *volume_mut(config, slider) = percent;
        menu.unsaved = true;
    }
}

fn volume_mut(config: &mut Config, slider: Slider) -> &mut u8 {
    match slider {
        Slider::Fx => &mut config.volume_fx,
        Slider::Music => &mut config.volume_music,
        Slider::Voice => &mut config.volume_voice,
    }
}

/// The sound of the volume picked plays, and none once none is (`OptionsMenu_TestSound`). Online
/// the race's song plays on, and is the music's.
fn test_sound(
    menu: &PauseMenu,
    race_on: &RaceOn,
    config: &Config,
    time: &Time<Real>,
    sounds: Option<&Sounds>,
) {
    let Some(sounds) = sounds else {
        return;
    };
    let picked = (menu.open && menu.view == View::Options)
        .then(options_items)
        .and_then(|items| match items.get(menu.selected)?.item {
            Item::Volume(Slider::Music) if race_on.shared() => None,
            Item::Volume(slider) => Some(slider),
            _ => None,
        });
    // The game's frames, 30 a second.
    let frame = (time.elapsed_secs_f64() * 30.0) as u32;
    let character = config.character.unwrap_or(0) as u8;
    sounds.test_sound(picked, character, frame);
}

/// Keeps the volumes once the options are left, and the keys at once.
fn save(menu: &mut PauseMenu, config: &Config, toasts: &mut MessageWriter<Toast>) {
    if menu.unsaved && !(menu.open && menu.view == View::Options) {
        menu.unsaved = false;
        if let Err(why) = config.save() {
            toasts.write(Toast::error(why, 3000));
        }
    }
}

/// The keys and buttons that opened, worked or closed the menu are not for anything else.
fn finish(
    was_open: bool,
    menu: &PauseMenu,
    keys: &mut ButtonInput<KeyCode>,
    pads: &mut crate::drive::Pads,
) {
    if was_open || menu.open {
        keys.reset_all();
        pads.consume();
    }
}

/// Builds the menu when it opens (and again when what it offers or the texel size changes), takes
/// it down when it closes, and shows the pick in white.
#[allow(clippy::too_many_arguments)]
fn show(
    mut commands: Commands,
    mut menu: ResMut<PauseMenu>,
    (here, lobby, race_on): (Here, Res<Lobby>, Res<RaceOn>),
    public: Res<PublicLobbies>,
    (config, last, windows): (
        Res<Config>,
        Res<crate::last_input::LastInput>,
        Query<&Window, With<bevy::window::PrimaryWindow>>,
    ),
    (size, fonts, level): (Res<TexelSize>, Res<Fonts>, Res<LevelNumber>),
    mut art: Art,
    shown: Query<(Entity, &Shown)>,
    rows: Query<(&Row, &Children, &ComputedNode, &UiGlobalTransform)>,
    mut list: Query<(&ComputedNode, &UiGlobalTransform, &mut ScrollPosition), With<List>>,
    mut texts: Query<&mut CtrText, (Without<icon_grid::GridCaption<PauseMenu>>, Without<Footer>)>,
    (mut knobs, mut footer): (
        Query<(&Knob, &mut Node), Without<Footer>>,
        Query<
            (
                Entity,
                &Footer,
                &mut Node,
                Option<(&mut Markup, &TextFont)>,
                Option<&mut CtrText>,
            ),
            (
                Without<accordion::AccordionLine<PauseMenu>>,
                Without<icon_grid::GridCaption<PauseMenu>>,
            ),
        >,
    ),
    (mut arrows, mut track_blocks, time): (
        Query<(&Arrow, &mut ImageNode)>,
        Query<(&TrackBlock, &mut BackgroundColor), Without<accordion::AccordionLine<PauseMenu>>>,
        Res<Time<Real>>,
    ),
    mut about_lines: accordion::Lines<PauseMenu>,
    mut frames: icon_grid::Frames<PauseMenu>,
    mut captions: icon_grid::Captions<PauseMenu>,
) {
    let wanted = menu.open.then(|| {
        let now = here.situation();
        let (title, items) = items(now, &lobby, &race_on, &menu, &public, &config, window(&windows));
        let subtitle = matches!(menu.view, View::PlaySolo | View::Leaderboards)
            .then(|| crate::maps::name(level.0).to_uppercase());
        Shown {
            items,
            title,
            subtitle,
        }
    });
    let current = shown.single().ok();
    let stale = match (&wanted, current) {
        (Some(wanted), Some((_, current))) => {
            size.is_changed()
                || wanted.items != current.items
                || wanted.title != current.title
                || wanted.subtitle != current.subtitle
        }
        (None, None) => false,
        _ => true,
    };
    if stale {
        if let Some((entity, _)) = current {
            commands.entity(entity).despawn();
        }
        if let Some(wanted) = wanted {
            menu.selected = menu.selected.min(wanted.items.len() - 1);
            let about = menu.about.as_ref().filter(|_| menu.view == View::About);
            let scroll = menu.scroll;
            let mut layout = PageLayout::of(menu.view);
            // As wide as its widest option, so the centred panel holds still while it toggles.
            if menu.view == View::Multiplayer {
                let privacy = LOBBY_PRIVACY
                    .iter()
                    .map(|value| inline_cycle_width(&fonts, Font::Middle, NEW_LOBBY, value));
                let players = (1..=crate::drive::MAX_PLAYERS).map(|n| {
                    let value = split_screen_value(n);
                    inline_cycle_width(&fonts, Font::Middle, SPLIT_SCREEN, &value)
                });
                let layouts = (1..=crate::drive::MAX_PLAYERS)
                    .map(split_layout_values)
                    .flatten()
                    .map(|value| inline_cycle_width(&fonts, Font::Middle, SPLIT_LAYOUT, value));
                layout.min_width = privacy.chain(players).chain(layouts).max().unwrap_or(0);
            }
            if menu.view == View::PlaySolo {
                let widest = ON_OFF
                    .iter()
                    .map(|value| inline_cycle_width(&fonts, Font::Middle, SERVER_RECORDS, value));
                layout.min_width = widest.chain([layout.min_width]).max().unwrap_or(0);
            }
            spawn(
                &mut commands,
                wanted,
                menu.selected,
                scroll,
                about,
                layout,
                &size,
                &mut art,
                *last,
            );
        }
        return;
    }
    // Once laid out: scrolled to show the pick if it was moved to, and no further than the end.
    if let Ok((node, at, mut scroll)) = list.single_mut()
        && node.size.y > 0.0
    {
        let logical = node.inverse_scale_factor;
        let shown = node.size.y * logical;
        if menu.follow {
            let picked = rows.iter().find(|(row, ..)| row.0 == menu.selected);
            if let Some((_, _, row, row_at)) = picked {
                // The row's top and bottom down the whole list, as it was scrolled when laid out.
                let top = (row_at.translation.y - row.size.y / 2.0)
                    - (at.translation.y - node.size.y / 2.0)
                    + node.scroll_position.y;
                let top = top * logical;
                let bottom = top + row.size.y * logical;
                menu.scroll = menu.scroll.max(bottom - shown).min(top);
            }
            menu.follow = false;
        }
        let end = (node.content_size.y * logical - shown).max(0.0);
        menu.scroll = menu.scroll.clamp(0.0, end);
        if scroll.y != menu.scroll {
            scroll.y = menu.scroll;
        }
    }
    if let Some(list) = &menu.about {
        accordion::update(list, &mut about_lines);
    }
    for (knob, mut node) in &mut knobs {
        let at = size.x(volume(&config, knob.0) as usize * (TRACK - KNOB) / 100);
        if node.left != at {
            node.left = at;
        }
    }
    if let Ok((_, shown)) = shown.single() {
        let picked = shown.items.get(menu.selected);
        let help = picked.and_then(|item| item.help.as_deref());
        let prompt = picked
            .and_then(|item| item.prompt)
            .map(|p| p.text(last.pad()));
        for (entity, part, mut node, markup, ctr) in &mut footer {
            let shows = match part {
                Footer::Box => help.is_some() || prompt.is_some(),
                Footer::Help => help.is_some(),
                Footer::Prompt => prompt.is_some(),
            };
            let display = if shows { Display::Flex } else { Display::None };
            if node.display != display {
                node.display = display;
            }
            if let Some((mut markup, font)) = markup
                && markup.0 != help.unwrap_or_default()
            {
                markup.0 = help.unwrap_or_default().into();
                let runs = crate::tint::Tinter::default().runs(&markup.0);
                commands.entity(entity).despawn_related::<Children>();
                crate::tint::insert_text(&mut commands, entity, &runs, font, FOOTER_TEXT);
            }
            if let Some(mut ctr) = ctr
                && let Some(prompt) = &prompt
                && ctr.text != *prompt
            {
                ctr.text = prompt.clone();
            }
        }
    }
    let shown_items = shown
        .single()
        .ok()
        .map(|(_, shown)| &shown.items[..])
        .unwrap_or(&[]);
    let look = |i: usize| {
        let disabled = shown_items.get(i).is_some_and(|e| e.disabled);
        gradient(i == menu.selected, disabled)
    };
    for (row, children, ..) in &rows {
        let gradient = look(row.0);
        for &child in children {
            if let Ok(mut text) = texts.get_mut(child)
                && text.gradient != gradient
            {
                text.gradient = gradient;
            }
        }
    }
    for (arrow, mut image) in &mut arrows {
        let tint = tint(look(arrow.0));
        if image.color != tint {
            image.color = tint;
        }
    }
    let bar = crate::rect_menu::bar(time.elapsed_secs());
    for (block, mut background) in &mut track_blocks {
        let wanted = if block.0 == menu.selected {
            bar
        } else {
            Color::NONE
        };
        if background.0 != wanted {
            background.0 = wanted;
        }
    }
    let on_grid = shown.single().ok().and_then(|(_, shown)| {
        let entry = shown.items.get(menu.selected)?;
        matches!(entry.kind, Kind::Grid(_)).then_some((menu.selected, menu.grid_cursor))
    });
    icon_grid::update(
        |grid| on_grid.filter(|&(g, _)| g == grid).map(|(_, icon)| icon),
        &mut frames,
        &mut captions,
    );
}

/// Per-page geometry, in texels.
#[derive(Clone, Copy)]
struct PageLayout {
    /// The cup wizard's rows change width as tracks are stepped through, and the panel is
    /// centred, so without a minimum it jumps around.
    min_width: usize,
    /// Left padding in both columns of paired rows, on top of the panel's own.
    indent: usize,
    /// The list's most height: a whole number of `row`s, so no row shows cut off. Every row is
    /// at least `row` tall (Back too), so scrolling stays on whole rows; the wheel steps by it.
    list: usize,
    row: usize,
}

impl PageLayout {
    fn of(view: View) -> PageLayout {
        match view {
            View::CupWizard | View::Weapons | View::CupWeapons => PageLayout {
                // Fits a typical `cup::MAX_NAME` name without the panel growing (and, centred,
                // shifting) as it is typed. All-W names still overflow it.
                min_width: 280,
                // No paired rows on these pages (all inline or full-width).
                indent: 0,
                list: LIST_TEXELS,
                row: ROW_TEXELS,
            },
            View::Tracks => PageLayout {
                min_width: 0,
                indent: 8,
                list: 4 * TRACK_ROW_TEXELS,
                row: TRACK_ROW_TEXELS,
            },
            _ => PageLayout {
                min_width: 0,
                indent: 8,
                list: LIST_TEXELS,
                row: ROW_TEXELS,
            },
        }
    }
}

/// A plain colour of `gradient`, for what has no gradient (arrows, frames).
fn tint(gradient: Gradient) -> Color {
    let [r, g, b] = gradient.top;
    Color::srgb_u8(r, g, b)
}

/// The picked item is white, the others orange; a disabled one grey, lighter when picked.
fn gradient(picked: bool, disabled: bool) -> Gradient {
    match (picked, disabled) {
        (true, false) => Gradient::WHITE,
        (false, false) => Gradient::ORANGE,
        (true, true) => DISABLED_PICKED,
        (false, true) => DISABLED,
    }
}

const DISABLED: Gradient = Gradient {
    top: [0x80, 0x80, 0x80],
    bottom: [0x50, 0x50, 0x50],
};
const DISABLED_PICKED: Gradient = Gradient::GREY;

/// A box over the game: the menu's panel, or the racer menu's (`drive/chooser.rs`). What the HUD
/// keeps out of the way of goes by it (`key_hints.rs`).
#[derive(Component)]
pub(crate) struct Panel;

/// The menu's panel, with `title` at its top, in `parent`; what goes in it after is centred under
/// the title. Every box of the kind is this one (`rect_menu`'s too).
pub(crate) fn spawn_panel(
    commands: &mut Commands,
    parent: Entity,
    size: &TexelSize,
    title: &str,
) -> Entity {
    let panel = commands
        .spawn((
            ChildOf(parent),
            Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::axes(size.x(PANEL_PADDING_X), size.y(6)),
                border: UiRect::axes(size.x(PANEL_BORDER), size.y(PANEL_BORDER)),
                ..default()
            },
            Panel,
            BackgroundColor(PANEL),
            BorderColor::all(BORDER),
            BoxShadow::new(SHADOW, size.x(4), size.y(4), Val::ZERO, Val::ZERO),
        ))
        .id();
    commands.spawn((
        ChildOf(panel),
        CtrText::new(title, Font::Large, Gradient::ORANGE),
        Node {
            margin: UiRect::bottom(size.y(TITLE_GAP)),
            ..default()
        },
    ));
    panel
}

/// Under the panel's title.
const TITLE_GAP: usize = 10;
/// Up into the title's gap: the subtitle reads as part of the title.
const SUBTITLE_PULL: usize = 7;
/// Neither an item's orange nor the pick's white, so it doesn't read as a row: pale gold.
const SUBTITLE: Gradient = Gradient {
    top: [0xff, 0xf0, 0xb0],
    bottom: [0xc8, 0xa0, 0x50],
};

/// The menu, and the about page's list if it shows it.
#[allow(clippy::too_many_arguments)]
fn spawn(
    commands: &mut Commands,
    shown: Shown,
    selected: usize,
    scroll: f32,
    about: Option<&Accordion>,
    layout: PageLayout,
    size: &TexelSize,
    art: &mut Art,
    last: crate::last_input::LastInput,
) {
    let items = shown.items.clone();
    let title = shown.title.clone();
    let subtitle = shown.subtitle.clone();
    // The whole window, to put the panel in its middle. Over the console.
    let root = commands
        .spawn((
            shown,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            GlobalZIndex(i32::MAX),
        ))
        .id();
    let panel = spawn_panel(commands, root, size, &title);
    if let Some(subtitle) = &subtitle {
        commands.spawn((
            ChildOf(panel),
            CtrText::new(subtitle, Font::Middle, SUBTITLE),
            Node {
                margin: UiRect {
                    top: Val::Px(-size.0.y * SUBTITLE_PULL as f32),
                    bottom: size.y(TITLE_GAP),
                    ..default()
                },
                ..default()
            },
        ));
    }
    if let Some(list) = about {
        spawn_about(commands, panel, list, size);
    }
    // Absolute, so the panel is no wider for it (the text wraps to the panel's width instead)
    // and does not change height as the pick moves between rows with and without help. The
    // holder is out to the panel's border, and the box as wide as it: the list's `min_width`
    // keeps that at least [`FOOTER_MIN_WIDTH`].
    let footed = items
        .iter()
        .any(|item| item.help.is_some() || item.prompt.is_some());
    if footed {
        let help = items.get(selected).and_then(|item| item.help.as_deref());
        let prompt = items
            .get(selected)
            .and_then(|item| item.prompt)
            .map(|p| p.text(last.pad()));
        let display = |shows: bool| if shows { Display::Flex } else { Display::None };
        let holder = commands
            .spawn((
                ChildOf(panel),
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Percent(100.0),
                    left: Val::Px(-size.0.x),
                    right: Val::Px(-size.0.x),
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .id();
        let footer = commands
            .spawn((
                ChildOf(holder),
                Footer::Box,
                Node {
                    display: display(help.is_some() || prompt.is_some()),
                    width: Val::Percent(100.0),
                    flex_shrink: 0.0,
                    margin: UiRect::top(size.y(FOOTER_GAP)),
                    padding: UiRect::axes(size.x(6), size.y(3)),
                    border: UiRect::axes(size.x(1), size.y(1)),
                    flex_direction: FlexDirection::Column,
                    row_gap: size.y(3),
                    ..default()
                },
                BackgroundColor(FOOTER_BACKGROUND),
                BorderColor::all(BORDER),
                Pickable::IGNORE,
            ))
            .id();
        let help = help.unwrap_or_default();
        let help_text = commands
            .spawn((
                ChildOf(footer),
                Footer::Help,
                Markup(help.into()),
                Node {
                    display: display(!help.is_empty()),
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .id();
        let runs = crate::tint::Tinter::default().runs(help);
        let font = TextFont::from_font_size(size.0.y * FOOTER_TEXELS);
        crate::tint::insert_text(commands, help_text, &runs, &font, FOOTER_TEXT);
        commands.spawn((
            ChildOf(footer),
            Footer::Prompt,
            CtrText::new(
                prompt.clone().unwrap_or_default(),
                Font::Middle,
                Gradient::ORANGE,
            ),
            Node {
                display: display(prompt.is_some()),
                ..default()
            },
            Pickable::IGNORE,
        ));
    }
    let min_width = if footed {
        let inside = FOOTER_MIN_WIDTH - 2 * (PANEL_PADDING_X + PANEL_BORDER);
        layout.min_width.max(inside)
    } else {
        layout.min_width
    };
    // Second column left-aligned (user's choice; centre and right were tried). Centred, typed
    // text shifted left with every char.
    let list = commands
        .spawn((
            ChildOf(panel),
            List,
            Node {
                display: Display::Grid,
                grid_template_columns: RepeatedGridTrack::auto(2),
                align_self: AlignSelf::Stretch,
                max_height: size.y(layout.list),
                min_width: size.x(min_width),
                overflow: Overflow::scroll_y(),
                ..default()
            },
            ScrollPosition(Vec2::new(0.0, scroll)),
        ))
        .id();
    for (i, item) in items.into_iter().enumerate() {
        let look = gradient(i == selected, item.disabled);
        // Padding, not margin: a margin would be a dead strip for pointer picking.
        let top = size.y(ROW_PADDING + if item.section { SECTION_GAP } else { 0 });
        let font = item.font;
        let text = |text: String| CtrText::new(text, font, look);
        let value_cell = if item.paired() {
            // (The label's padding is the gap, so that pointing between the two still picks.)
            // A track's block and picture meet, and the picture is as far from the panel's right
            // as the block from its left.
            let track = matches!(item.kind, Kind::TrackPicture(_));
            let label = cell(commands, list, i, size, true, |node| {
                node.padding.left = size.x(layout.indent);
                node.padding.right = size.x(if track { 0 } else { 16 });
                node.padding.top = top;
                node.min_height = size.y(layout.row);
            });
            if let Kind::TrackPicture(id) = item.kind {
                spawn_track_block(commands, label, i, id, item.label, font, size, art);
            } else {
                commands.spawn((ChildOf(label), text(item.label)));
            }
            cell(commands, list, i, size, true, |node| {
                if track {
                    node.padding.right = size.x(layout.indent);
                } else {
                    node.padding.left = size.x(layout.indent);
                }
                node.padding.top = top;
                node.min_height = size.y(layout.row);
            })
        } else {
            // A grid's cell doesn't take: a click in the gaps between icons would take the icon
            // at the keyboard cursor.
            let takes = !matches!(item.kind, Kind::Grid(_));
            let only = cell(commands, list, i, size, takes, |node| {
                node.grid_column = GridPlacement::span(2);
                node.justify_content = JustifyContent::Center;
                node.padding.top = top;
                node.min_height = size.y(layout.row);
            });
            if !item.label.is_empty() {
                let gap = if item.kind == Kind::Button {
                    0
                } else {
                    INLINE_GAP
                };
                commands.spawn((
                    ChildOf(only),
                    text(item.label),
                    Node {
                        margin: UiRect::right(size.x(gap)),
                        ..default()
                    },
                ));
            }
            only
        };
        match item.kind {
            Kind::Value(value) => {
                commands.spawn((ChildOf(value_cell), text(value)));
            }
            Kind::Cycle(value) => {
                spawn_arrow(commands, value_cell, i, -1, look, size, &art.arrows);
                commands.spawn((
                    ChildOf(value_cell),
                    text(value),
                    Node {
                        margin: UiRect::horizontal(size.x(ARROW_GAP)),
                        ..default()
                    },
                ));
                spawn_arrow(commands, value_cell, i, 1, look, size, &art.arrows);
            }
            Kind::Field {
                text: typed,
                editing,
            } => {
                commands.spawn((ChildOf(value_cell), text(typed)));
                if editing {
                    commands.spawn((
                        ChildOf(value_cell),
                        Node {
                            width: size.x(CARET),
                            height: size.y(font.line_height()),
                            margin: UiRect::left(size.x(1)),
                            ..default()
                        },
                        BackgroundColor(Color::WHITE),
                        Pickable::IGNORE,
                    ));
                }
            }
            Kind::Slider(slider) => spawn_track(commands, value_cell, slider, size, &art.wedge),
            Kind::Preview(icons) => {
                let sheet = art
                    .sheets
                    .get(icons.sheet, &art.textures.vram, &mut art.images);
                icon_grid::spawn::<PauseMenu>(commands, value_cell, i, &icons, sheet, size, false);
            }
            Kind::Grid(icons) => {
                let sheet = art
                    .sheets
                    .get(icons.sheet, &art.textures.vram, &mut art.images);
                icon_grid::spawn::<PauseMenu>(commands, value_cell, i, &icons, sheet, size, true);
            }
            Kind::TrackPicture(id) => {
                spawn_track_picture(commands, value_cell, id, size, art);
            }
            Kind::Button => {}
        }
    }
}

/// An inline [`Kind::Cycle`] row's width in texels with `value` showing, as `spawn` lays it out.
fn inline_cycle_width(fonts: &Fonts, font: Font, label: &str, value: &str) -> usize {
    let width = |text| fonts.atlas(font).layout(text).width;
    width(label) + INLINE_GAP + 2 * (ARROW + ARROW_GAP) + width(value)
}

/// A track row's [`TrackBlock`]: as wide as the column, so the blocks line up, and as tall as
/// the picture's box, which it meets; the name at its left, the badges at its right, so they
/// line up too. Its name stays orange, as F3's rows do under the bar.
#[allow(clippy::too_many_arguments)]
fn spawn_track_block(
    commands: &mut Commands,
    parent: Entity,
    i: usize,
    id: u32,
    name: String,
    font: Font,
    size: &TexelSize,
    art: &Art,
) {
    let block = commands
        .spawn((
            ChildOf(parent),
            TrackBlock(i),
            Node {
                flex_grow: 1.0,
                height: size.y(TRACK_PICTURE.y as usize),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: size.x(TRACK_BLOCK_GAP),
                padding: UiRect::axes(size.x(TRACK_BLOCK_PADDING_X), size.y(TRACK_BLOCK_PADDING_Y)),
                ..default()
            },
            BackgroundColor(Color::NONE),
            Pickable::IGNORE,
        ))
        .id();
    commands.spawn((
        ChildOf(block),
        CtrText::new(name, font, crate::rect_menu::TEXT),
        Pickable::IGNORE,
    ));
    crate::track_badges::spawn(commands, block, id, size, art.badges.as_deref());
}

/// Inside a [`TrackBlock`], and the least between its name and badges.
const TRACK_BLOCK_PADDING_X: usize = 12;
const TRACK_BLOCK_PADDING_Y: usize = 2;
const TRACK_BLOCK_GAP: usize = 12;

/// At the left of a [`TRACK_PICTURE`] box whatever its shape, against its row's block, and
/// centred down it; the box stays empty if the track has no picture.
fn spawn_track_picture(
    commands: &mut Commands,
    parent: Entity,
    id: u32,
    size: &TexelSize,
    art: &mut Art,
) {
    let holder = commands
        .spawn((
            ChildOf(parent),
            Node {
                width: size.x(TRACK_PICTURE.x as usize),
                height: size.y(TRACK_PICTURE.y as usize),
                justify_content: JustifyContent::FlexStart,
                align_items: AlignItems::Center,
                ..default()
            },
        ))
        .id();
    let Some(picture) = art.pictures.of(id, &mut art.images) else {
        return;
    };
    let box_size = TRACK_PICTURE.as_vec2();
    let fitted = picture.rect.size() * (box_size / picture.rect.size()).min_element();
    let mut image = ImageNode::new(picture.image).with_mode(NodeImageMode::Stretch);
    image.rect = Some(picture.rect);
    commands.spawn((
        ChildOf(holder),
        image,
        Node {
            width: Val::Px(fitted.x * size.0.x),
            height: Val::Px(fitted.y * size.0.y),
            ..default()
        },
        Pickable::IGNORE,
    ));
}

/// `way`: -1 left, 1 right.
fn spawn_arrow(
    commands: &mut Commands,
    parent: Entity,
    i: usize,
    way: i32,
    look: Gradient,
    size: &TexelSize,
    arrows: &Arrows,
) {
    let image = if way < 0 { &arrows.left } else { &arrows.right };
    let step = move |menu: &mut PauseMenu| {
        menu.selected = i;
        menu.stepped = Some((i, way));
    };
    commands
        .spawn((
            ChildOf(parent),
            Arrow(i),
            ImageNode::new(image.clone())
                .with_color(tint(look))
                .with_mode(NodeImageMode::Stretch),
            Node {
                width: size.x(ARROW),
                height: size.y(ARROW_HEIGHT),
                ..default()
            },
        ))
        // Stop propagation: the row cell takes a click on a cycle as a step +1, which would
        // step twice.
        .observe(
            move |mut click: On<PointerClick>, mut menu: ResMut<PauseMenu>| {
                click.propagate(false);
                if click.button == PointerButton::Primary {
                    step(&mut menu);
                }
            },
        )
        .observe(
            move |mut release: On<PointerRelease>, mut menu: ResMut<PauseMenu>| {
                if matches!(release.pointer.id, PointerId::Touch(_)) {
                    release.propagate(false);
                    step(&mut menu);
                }
            },
        );
}

/// A cell of item `i` in `list`, laid out as `style` changes it: pointing at it picks the item,
/// and clicking or tapping it takes it if it `takes`.
fn cell(
    commands: &mut Commands,
    list: Entity,
    i: usize,
    size: &TexelSize,
    takes: bool,
    style: impl FnOnce(&mut Node),
) -> Entity {
    let mut node = Node {
        align_items: AlignItems::Center,
        padding: UiRect::vertical(size.y(ROW_PADDING)),
        ..default()
    };
    style(&mut node);
    commands
        .spawn((ChildOf(list), Row(i), node))
        // Not PointerOver: the menu respawns on every change, centred, so rows land under a
        // still mouse, fire Over, and steal the pick.
        .observe(move |_: On<PointerMove>, mut menu: ResMut<PauseMenu>| {
            if menu.selected != i {
                menu.selected = i;
            }
        })
        .observe(
            move |click: On<PointerClick>, mut menu: ResMut<PauseMenu>| {
                if takes && click.button == PointerButton::Primary {
                    menu.clicked = Some(i);
                }
            },
        )
        // A touch's pointer is new in the frame it presses, when it is over nothing yet: Bevy has
        // no press on the cell, and so no click.
        .observe(
            move |release: On<PointerRelease>, mut menu: ResMut<PauseMenu>| {
                if takes && matches!(release.pointer.id, PointerId::Touch(_)) {
                    menu.clicked = Some(i);
                }
            },
        )
        .id()
}

/// The about page in `panel`: the version, and the list.
fn spawn_about(commands: &mut Commands, panel: Entity, list: &Accordion, size: &TexelSize) {
    let font_size = size.0.y * ABOUT_TEXELS;
    commands.spawn((
        ChildOf(panel),
        Text::new(format!(
            "ctr-rs {VERSION}\nFree software under the GNU GPL 3. Source: https://github.com/elipp/ctr-rs"
        )),
        TextFont::from_font_size(font_size),
        TextColor(accordion::TEXT),
        Node {
            margin: UiRect::bottom(size.y(4)),
            ..default()
        },
    ));
    let holder = commands
        .spawn((
            ChildOf(panel),
            Node {
                margin: UiRect::bottom(size.y(4)),
                ..default()
            },
        ))
        .id();
    accordion::spawn::<PauseMenu>(commands, holder, list, font_size);
}

/// Volume `slider`'s wedge and knob, in `row`. Pressing the wedge, or dragging over it, puts the
/// knob there.
fn spawn_track(
    commands: &mut Commands,
    row: Entity,
    slider: Slider,
    size: &TexelSize,
    wedge: &Wedge,
) {
    let track = commands
        .spawn((
            ChildOf(row),
            Node {
                width: size.x(TRACK),
                height: size.y(TRACK_HEIGHT),
                ..default()
            },
            ImageNode::new(wedge.0.clone()).with_mode(NodeImageMode::Stretch),
        ))
        .observe(
            move |press: On<PointerPress>,
                  mut config: ResMut<Config>,
                  mut menu: ResMut<PauseMenu>| {
                if press.button == PointerButton::Primary {
                    put_knob(&mut config, &mut menu, slider, press.hit.position);
                }
            },
        )
        .observe(
            move |moved: On<PointerMove>,
                  mouse: Res<ButtonInput<MouseButton>>,
                  mut config: ResMut<Config>,
                  mut menu: ResMut<PauseMenu>| {
                if mouse.pressed(MouseButton::Left)
                    || matches!(moved.pointer.id, PointerId::Touch(_))
                {
                    put_knob(&mut config, &mut menu, slider, moved.hit.position);
                }
            },
        )
        // (A touch has no press on it, as on a row.)
        .observe(
            move |release: On<PointerRelease>,
                  mut config: ResMut<Config>,
                  mut menu: ResMut<PauseMenu>| {
                if matches!(release.pointer.id, PointerId::Touch(_)) {
                    put_knob(&mut config, &mut menu, slider, release.hit.position);
                }
            },
        )
        .id();
    // The knob's black, a texel over the wedge, and its white inside.
    commands.spawn((
        ChildOf(track),
        Knob(slider),
        Node {
            position_type: PositionType::Absolute,
            top: -size.y((KNOB_HEIGHT - TRACK_HEIGHT) / 2),
            width: size.x(KNOB),
            height: size.y(KNOB_HEIGHT),
            border: UiRect::axes(size.x(1), size.y(1)),
            ..default()
        },
        BackgroundColor(Color::WHITE),
        BorderColor::all(Color::BLACK),
        Pickable::IGNORE,
    ));
}

/// Volume `slider` where the pointer is on its wedge (`at`: -0.5 at its left, 0.5 at its right),
/// the knob's middle under the pointer.
fn put_knob(config: &mut Config, menu: &mut PauseMenu, slider: Slider, at: Option<Vec3>) {
    let Some(at) = at else {
        return;
    };
    let middle = (at.x + 0.5) * TRACK as f32 - KNOB as f32 / 2.0;
    let percent = (middle / (TRACK - KNOB) as f32 * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    set_volume(config, menu, slider, percent);
}

/// The picture of a volume's wedge (`RECTMENU_DrawRwdTriangle`): a texel high at its left and
/// [`TRACK_HEIGHT`] at its right, its colour shading from [`WEDGE_FROM`] to [`WEDGE_TO`] across.
fn make_wedge(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let mut rgba = vec![0; TRACK * TRACK_HEIGHT * 4];
    for x in 0..TRACK {
        let t = x as f32 / (TRACK - 1) as f32;
        let height = 1 + ((TRACK_HEIGHT - 1) as f32 * t).round() as usize;
        let mut colour = [0xff; 4];
        for (c, (from, to)) in colour.iter_mut().zip(WEDGE_FROM.iter().zip(WEDGE_TO)) {
            *c = (*from as f32 + (to as f32 - *from as f32) * t).round() as u8;
        }
        for y in TRACK_HEIGHT - height..TRACK_HEIGHT {
            rgba[(y * TRACK + x) * 4..][..4].copy_from_slice(&colour);
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: TRACK as u32,
            height: TRACK_HEIGHT as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::nearest();
    commands.insert_resource(Wedge(images.add(image)));
}

fn make_arrows(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let mut arrow = |left: bool| {
        let mut rgba = vec![0; ARROW * ARROW_HEIGHT * 4];
        let middle = ARROW_HEIGHT / 2;
        for y in 0..ARROW_HEIGHT {
            let wide = ARROW - (y.abs_diff(middle) * ARROW).div_ceil(middle + 1);
            for x in 0..wide {
                let x = if left { ARROW - 1 - x } else { x };
                rgba[(y * ARROW + x) * 4..][..4].fill(0xff);
            }
        }
        let mut image = Image::new(
            Extent3d {
                width: ARROW as u32,
                height: ARROW_HEIGHT as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            rgba,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.sampler = ImageSampler::nearest();
        images.add(image)
    };
    let arrows = Arrows {
        left: arrow(true),
        right: arrow(false),
    };
    commands.insert_resource(arrows);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(place: Place, race: Race) -> Situation {
        Situation {
            race,
            place,
            ready: None,
            starting: false,
            racers_locked: false,
            last_match: false,
            players: 1,
        }
    }

    #[test]
    fn a_race_takes_the_hosts_rows_and_their_views_away() {
        let (waiting, racing) = (at(Place::Host, Race::None), at(Place::Host, Race::Shared));
        for item in [Item::LobbyOptions, Item::CupWizard, Item::BotsMenu, Item::WeaponsMenu] {
            assert!(item.applies(waiting) && !item.applies(racing), "{item:?}");
        }
        for view in [
            View::LobbyOptions,
            View::CupWizard,
            View::CupWeapons,
            View::Weapons,
            View::Bots,
            View::BotPool,
        ] {
            assert!(view.applies(waiting) && !view.applies(racing), "{view:?}");
        }
        for place in [Place::Out, Place::Searching, Place::Match, Place::Guest] {
            assert!(!Item::BotsMenu.applies(at(place, Race::None)), "{place:?}");
        }
        // Not the views that a race has nothing to do with.
        assert!(View::Video.applies(racing) && View::ConfirmCloseLobby.applies(racing));
    }

    #[test]
    fn a_race_or_a_cup_takes_the_split_screen_row_away() {
        for place in [Place::Out, Place::Searching, Place::Match, Place::Guest, Place::Host] {
            assert!(Item::SplitScreen.applies(at(place, Race::None)), "{place:?}");
            assert!(!Item::SplitScreen.applies(at(place, Race::Shared)), "{place:?}");
        }
        // Between a cup's races too.
        let cup = Situation { racers_locked: true, ..at(Place::Guest, Race::None) };
        assert!(!Item::SplitScreen.applies(cup) && !Item::CharSelect.applies(cup));
        // A pad may still be swapped for another.
        assert!(Item::ReassignControllers.applies(Situation { players: 2, ..cup }));
        assert!(!Item::ReassignControllers.applies(cup));
    }

    #[test]
    fn there_is_one_way_out_of_a_lobby() {
        for place in [Place::Searching, Place::Match, Place::Guest, Place::Host] {
            for race in [Race::None, Race::Shared] {
                let now = at(place, race);
                assert!(Item::LeaveLobby.applies(now) != Item::CloseLobby.applies(now));
                assert!(!Item::Multiplayer.applies(now) && !Item::EndRace.applies(now));
            }
        }
    }
}
