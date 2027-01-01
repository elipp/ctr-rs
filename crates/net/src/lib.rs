//! Peer-to-peer connections between ctr-rust clients, negotiated with `iroh`.
//!
//! One client [`host`]s a lobby and prints its [`Ticket`]; the others [`join`] with it. A
//! session runs on a thread of its own (in a browser, a task of the page), so the game never
//! waits on the network: it polls [`Session::events`] once per frame.
//!
//! The host only coordinates: it takes the joins, starts the race, and says when tick 0 is. The
//! race itself is a mesh. When it starts, every player connects to every other, and each sends
//! its pads straight to each of the others ([`Event::Pads`] brings the ones that came in). There
//! is no relay and no delay: a player plays its own pad at once, and the others' as they arrive
//! (the game predicts them until then, see `race::rollback`).

mod conn;
mod dotless;
mod limit;
mod matchmake;
mod names;
mod peers;
mod pending;
mod realm;
pub mod score;
mod session;
mod ticket;
mod transfers;
pub mod wire;

pub use iroh::{EndpointId, SecretKey};
pub use limit::{CHAT_BURST, CHAT_PER_SECOND, RateLimit};
pub use matchmake::{Found, quick_play};
/// The clock of [`RateLimit`], as the session's: tokio's natively, the browser's in a browser
/// (where std's panics).
pub use n0_future::time::Instant;
pub use pending::{Pending, Stopped};
pub use names::{CHAT_MAX, NICK_COOLDOWN, NICK_MAX, clean_chat, clean_nick, display_names, nick_char};
pub use realm::{
    Browse, BrowseError, DEFAULT_LOBBY_NAME, DEFAULT_REALM, MAX_LOBBY_NAME, Public, PublicLobby,
    browse, default_realm, greet, lobby_name,
};
pub use realm_proto::is_name_char as is_lobby_name_char;
pub use ticket::Ticket;
pub use wire::{Countdown, LobbyBots, Pad, RetailBots, Rules, Score, Standings, Tick};

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, LazyLock, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::thread::JoinHandle;
use std::time::Duration;

use iroh::address_lookup::{PkarrPublisher, PkarrResolver};
use iroh::{Endpoint, RelayConfig, RelayMap, RelayMode, RelayUrl};
use iroh::endpoint::{Builder, Connection, presets};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;

use crate::dotless::Dotless;
use crate::peers::Role;
use crate::session::run;

static RELAY_ONLY: AtomicBool = AtomicBool::new(false);

/// Whether the sessions and fetches that start from now on go through the relay only (`true`), or
/// find the shortest way to the others, a direct one when there is one (the default). With the
/// relay only, no packet leaves our address for another player's (nor for the realm's): they do
/// not learn it, at the price of the relay's extra round trip. A session that is up keeps the
/// way it started with.
pub fn set_relay_only(relay_only: bool) {
    RELAY_ONLY.store(relay_only, Ordering::Relaxed);
}

static RELAYS: Mutex<Vec<RelayUrl>> = Mutex::new(Vec::new());

/// A relay's URL, as `https://host`, in the form that is kept. The scheme may be left out: it is
/// `https` then.
pub fn parse_relay(text: &str) -> Result<String, String> {
    relay_url(text).map(|url| url.to_string())
}

fn relay_url(text: &str) -> Result<RelayUrl, String> {
    let text = text.trim();
    let url = if text.contains("://") {
        text.parse()
    } else {
        format!("https://{text}").parse()
    };
    url.map_err(|e| format!("Not a relay URL: {e}"))
}

/// The relays to use besides iroh's public ones (and those in `CTR_RELAYS`), once each, for the sessions and
/// fetches that start from now on. The ones that are not URLs are left out.
pub fn set_relays(urls: &[String]) {
    let mut relays: Vec<RelayUrl> = Vec::new();
    for url in urls.iter().filter_map(|url| url.parse().ok()) {
        if !relays.contains(&url) {
            relays.push(url);
        }
    }
    *RELAYS.lock().unwrap() = relays;
}

/// The relays the realm recommends ([`realm::greet`]).
static RECOMMENDED: Mutex<Vec<RelayUrl>> = Mutex::new(Vec::new());

fn public_relays() -> RelayMap {
    iroh::defaults::prod::default_relay_map()
        .relays::<Vec<_>>()
        .into_iter()
        .map(|relay| {
            let mut relay = (*relay).clone();
            relay.url = dotless::without_dot(&relay.url);
            relay
        })
        .collect()
}

/// The relays besides iroh's public ones, each once: those set with [`set_relays`], then the URLs
/// in `CTR_RELAYS` (separated by commas or spaces), then the realm's recommended ones.
pub fn extra_relays() -> Vec<RelayUrl> {
    let from_env = std::env::var("CTR_RELAYS").unwrap_or_default();
    let from_env = from_env.split([',', ' ']).filter(|url| !url.is_empty()).filter_map(|url| {
        relay_url(url)
            .inspect_err(|e| eprintln!("CTR_RELAYS: {url}: {e}"))
            .ok()
    });
    let mut all: Vec<RelayUrl> = Vec::new();
    let recommended = RECOMMENDED.lock().unwrap().clone();
    for url in RELAYS.lock().unwrap().iter().cloned().chain(from_env).chain(recommended) {
        if !all.contains(&url) {
            all.push(url);
        }
    }
    all
}

/// The relays an endpoint may use: iroh's public ones and [`extra_relays`]. An endpoint takes the
/// nearest as its home relay.
fn relay_mode() -> RelayMode {
    let map = public_relays();
    for url in extra_relays() {
        // (The QUIC address discovery is on the default port, as in relay/relay.toml.)
        map.insert(url.clone(), RelayConfig::new(url, Some(Default::default())).into());
    }
    RelayMode::Custom(map)
}

/// The endpoint of a session or a fetch, as [`set_relay_only`] says.
fn endpoint_builder() -> Builder {
    dialer_builder().address_lookup(PkarrPublisher::n0_dns())
}

/// [`endpoint_builder`] for an endpoint that only dials out: nobody looks its throwaway key up,
/// so its address isn't published.
fn dialer_builder() -> Builder {
    // The preset's lookups, its resolvers wrapped.
    let builder = Endpoint::builder(presets::N0)
        .clear_address_lookup()
        .address_lookup(Dotless(PkarrResolver::n0_dns()));
    #[cfg(not(target_arch = "wasm32"))]
    let builder = builder.address_lookup(Dotless(iroh::address_lookup::DnsAddressLookup::n0_dns()));
    let builder = builder.relay_mode(relay_mode());
    // (A browser has no sockets of its own: there the relay is the only way already.)
    #[cfg(not(target_arch = "wasm32"))]
    if RELAY_ONLY.load(Ordering::Relaxed) {
        // No sockets of our own: the relay is the one way left.
        return builder.clear_ip_transports();
    }
    builder
}

/// How long a session's connection may hear nothing before it is taken for dead (iroh's default
/// is 30 s). A crash sends no close: a lobby only learns that its host is gone (and its heir takes
/// over, `session.rs` `Heard::Closed`) once this is up.
const IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// What keeps an idle connection alive within [`IDLE_TIMEOUT`] (iroh's default is 5 s). A
/// background browser tab's timers fire once a second at worst, until Chrome's 5-minute heavy
/// throttling, which drops it from its lobby anyway.
const KEEP_ALIVE: Duration = Duration::from_secs(2);

/// iroh's QUIC defaults (tuned for its hole punching, `QuicTransportConfig`), with a dead peer
/// found sooner.
fn session_transport() -> iroh::endpoint::QuicTransportConfig {
    let idle = iroh::endpoint::IdleTimeout::try_from(IDLE_TIMEOUT).expect("fits a VarInt");
    iroh::endpoint::QuicTransportConfig::builder()
        .max_idle_timeout(Some(idle))
        .keep_alive_interval(KEEP_ALIVE)
        .build()
}

/// What a player is told of a request that cannot be taken at this moment (the lobby is in a
/// race, a promotion is under way, ...), when the reason is plain to see.
pub const NOT_NOW: &str = "You can't do that right now";

/// What the clients speak, exchanged in the connection handshake. It has the maps' version: the
/// game's own tracks are made from each player's disc and told apart by `Map::hash`, which changes
/// with it, so builds of two versions can never start a race together. Nor can clients whose
/// `vehicle::crate_rows` differ: that name is another for being short (`realm_proto::MAX_VERSION`).
pub static ALPN: LazyLock<Vec<u8>> =
    LazyLock::new(|| {
        const LOBBY: u32 = 25;
        match vehicle::crate_rows::asked() {
            None => format!("ctr-rust/lobby/{LOBBY}/map/{}", map::VERSION),
            Some(rows) => format!("ctr-crates/{rows}/{LOBBY}/{}", map::VERSION),
        }
        .into_bytes()
    });

/// What the connections between the players of a race speak. They carry the pads and nothing
/// else; the lobby's own connection (to the host) carries the rest. Every pair of players has
/// one, the host's pair with each guest included, so the host is no different from the others
/// to the network.
pub const MESH_ALPN: &[u8] = b"ctr-rust/mesh/4";

/// The most karts a race has, unless the host raised it ([`Slots`]): its bots fill it up to this
/// (see [`Session::set_bots`]). A match's always has this many.
pub const MAX_PLAYERS: usize = 8;

/// The most karts a host can make room for in its lobby's races ([`Session::set_slots`]).
pub const MAX_SLOTS: usize = 16;

/// How many karts the races of a lobby take: [`MAX_PLAYERS`], unless its host made it more. The
/// players, those of a split screen included, come before the bots, and one there is no room for is
/// turned away. (Not in a match, whose places are the matchmaker's: there the extras that do not
/// fit are left out of the race.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slots(u8);

impl Slots {
    /// Kept between [`MAX_PLAYERS`] and [`MAX_SLOTS`]: it may be a peer's word.
    pub fn new(slots: u8) -> Slots {
        Slots(slots.clamp(MAX_PLAYERS as u8, MAX_SLOTS as u8))
    }

    pub fn get(self) -> usize {
        self.0.into()
    }
}

impl Default for Slots {
    fn default() -> Slots {
        Slots(MAX_PLAYERS as u8)
    }
}

/// The same for a host nobody has joined, whose race is sent to no one (`race::CAPACITY`). Not in a
/// match, whose places are for the queue.
pub const MAX_KARTS_ALONE: usize = 255;

/// The characters there are (`GAME_CHARACTER_IDS`); a peer's character past them is the first.
pub const CHARACTERS: u8 = 16;

/// The most a custom track may weigh, as the bytes it is sent in. A stream that carries more is
/// not read.
pub const MAX_BLOB: usize = 32 << 20;

/// How many seconds the host waits for a new pad of a player in a race before it removes them,
/// unless [`set_kick_after`] says otherwise. The others wait for the player from 2 seconds on (the
/// game's `MAX_LEAD`), so it is up to 6 seconds of that.
pub const KICK_AFTER_DEFAULT: u32 = 8;

/// What [`set_kick_after`] takes, besides 0. Less than the least would remove players for the lag
/// that `MAX_LEAD` is there to ride out.
pub const KICK_AFTER_RANGE: std::ops::RangeInclusive<u32> = 3..=60;

static KICK_AFTER: AtomicU32 = AtomicU32::new(KICK_AFTER_DEFAULT);

/// Sets how many seconds a player's pads may stay away in the races we host before we remove the
/// player, 0 for however long. It holds at once, in a race too, but not in a match's lobby
/// (quick play), whose host is nobody's choice: that keeps [`KICK_AFTER_DEFAULT`].
///
/// A connection that hears nothing at all closes after [`IDLE_TIMEOUT`] whatever this is: a longer
/// wait is only for a game that hangs while its network thread goes on.
pub fn set_kick_after(seconds: u32) {
    let seconds = match seconds {
        0 => 0,
        // (A config written by hand can say anything.)
        s => s.clamp(*KICK_AFTER_RANGE.start(), *KICK_AFTER_RANGE.end()),
    };
    KICK_AFTER.store(seconds, Ordering::Relaxed);
}

/// What [`set_kick_after`] set, `None` for never.
fn kick_after() -> Option<Duration> {
    match KICK_AFTER.load(Ordering::Relaxed) {
        0 => None,
        s => Some(Duration::from_secs(s.into())),
    }
}

/// The code that the host closes the connection of a player it removes with.
const KICKED: u32 = 1;

type Error = Box<dyn std::error::Error + Send + Sync>;

#[derive(Debug)]
pub enum Event {
    /// The lobby is up: this is what the others join with.
    Open(Ticket),
    /// Someone joined the lobby we host.
    PeerJoined(EndpointId),
    /// Who is in the lobby and the character each drives (`GAME_CHARACTER_IDS` order), the host
    /// first. It comes to everyone whenever someone joins, leaves or changes character; a guest
    /// is in it once it has said what it drives. `you` is our own place in the list, if we are in
    /// it yet.
    Lobby {
        players: Vec<Player>,
        /// The guests that only watch (their `character` is 0), in the order they joined.
        spectators: Vec<Player>,
        you: Option<usize>,
        /// The host has fixed what everyone drives (a cup is on, see
        /// [`Session::lock_characters`]): a change of character is not taken.
        locked: bool,
        /// How many bots the host's races are filled with, as many as the grid has room for
        /// ([`Session::show_bots`]).
        bots: LobbyBots,
        /// The karts the next race has room for ([`Session::set_slots`]).
        slots: Slots,
    },
    /// The lobby has no room for what we asked: more players at our machine, or to drive after
    /// watching. It has this many `free` slots ([`no_room`] says so), and we are in it as before:
    /// watching, if `spectator`.
    NoRoom { free: usize, spectator: bool },
    /// We joined the lobby of this host. (Also when the host left and the lobby went on with
    /// another one: we joined that one.)
    Joined(EndpointId),
    /// The host left and we are the host now: the lobby goes on with us. Its address is ours,
    /// so the old ticket does not work any more; `ticket` is what the others join with. The
    /// guests that follow us are [`Event::PeerJoined`] and in the next [`Event::Lobby`]. If the
    /// lobby was public, it is listed again under our id (`public`).
    Promoted {
        ticket: Ticket,
        public: Option<Public>,
    },
    /// A peer is gone.
    PeerLeft(EndpointId),
    /// A race is about to start. `slot` is ours among the players, and `characters` is the
    /// character each slot drives (so its length is the number of players), and `players` is the
    /// endpoint of each slot (the host is 0). The race is on the
    /// level `track` (a `LevelId`), which the game has to be showing. A custom track comes with
    /// the `hash` of its contents (0 for the game's own); a game that lacks it asks for it with
    /// [`Session::fetch`] first. Once the level is up, and the game has built the race,
    /// [`Session::ready`] says so; [`Event::Go`] then starts it, by the host's `rules`.
    /// The last `bots` of the players are the host's bots (their endpoint is the host's): the
    /// host makes their pads ([`Session::bot_input`]), and everyone else gets them as
    /// [`Event::Pads`] of their slots. The `retail` bots come after the players (a race has one
    /// kind of bot or the other): every client adds them to its race and drives them itself.
    Started {
        slot: usize,
        /// Our slots: `slot` first, then the ones of our extra players (split screen), in the
        /// order of their [`Session::extra_input`] pads. (Not the host's bots.) A spectator has
        /// none.
        locals: Vec<usize>,
        characters: Vec<u8>,
        players: Vec<EndpointId>,
        track: u32,
        hash: u64,
        rules: Rules,
        bots: usize,
        retail: RetailBots,
    },
    /// The host sent the custom track asked for with [`Session::fetch`], as the bytes it
    /// [provided](Session::provide) it as. They are not checked: that the contents hash to `hash`
    /// is the game's to tell.
    Blob {
        track: u32,
        hash: u64,
        bytes: Vec<u8>,
    },
    /// The host has no custom track `track` with that `hash` to send.
    BlobMissing { track: u32, hash: u64 },
    /// This is tick 0: the game plays it, and sends its pad for it with [`Session::input`].
    Go,
    /// Pads of the player `slot`, for the ticks from `first` on. They come in order, each once,
    /// and may come before [`Event::Go`] (the others started first).
    Pads {
        slot: usize,
        first: Tick,
        pads: Vec<Pad>,
    },
    /// How far ahead of player `slot` our clock is, in ticks (negative when behind): half the
    /// difference between how far each of us is past the other's last pad. It comes with every
    /// packet of theirs, so it is noisy; the game smooths it.
    Lead { slot: usize, ahead: f32 },
    /// A message the host broadcast (see [`Session::announce`]) for the players to read.
    Announce(String),
    /// Where the cup stands after one of its races, as the host broadcast it (see
    /// [`Session::standings`]).
    Standings(Standings),
    /// The host counts down to a race (see [`Session::count_down`]), or called it off.
    Countdown(Option<Countdown>),
    /// `from` said `text` to the lobby (see [`Session::say`]): us too, when we did, in the same
    /// order as everyone reads it. It is cleaned already.
    Chat { from: EndpointId, text: String },
    /// The hash player `slot` made of the sim before `tick` (see [`Session::checksum`]).
    Checksum { slot: usize, tick: Tick, hash: u64 },
    /// A hash from `from` that was not taken in, and why: it is of another race (`sent` is not
    /// our `epoch`), or we know of no such player in the race (`planned`) or have no link to it.
    ChecksumDropped {
        from: EndpointId,
        tick: Tick,
        sent: u32,
        epoch: u32,
        planned: bool,
        linked: bool,
    },
    /// The host stopped the race (see [`Session::stop`]).
    Stopped,
    /// The host paused the race at that tick, or resumed it (`None`): see [`Session::pause`].
    /// The host gets its own as well.
    Paused(Option<Tick>),
    /// The player in `slot` left the race. The game answers with [`Session::have`] once it has
    /// taken the pads that came in so far, and takes no more pads of that player.
    Gone { slot: usize },
    /// The pads of the player in `slot`, which left, end with these (`pads` are the ticks from
    /// `first`; the game has some of them already, and may lack some before them). Everyone gets
    /// the same: `race::rollback::Rollback::leave` follows once they are confirmed.
    Left {
        slot: usize,
        first: Tick,
        pads: Vec<Pad>,
    },
    /// The round trip to a player, from the latest ping (see [`Message::Ping`]): one for each
    /// ping answered, every [`wire::PING_SECONDS`].
    Rtt {
        id: EndpointId,
        rtt: Duration,
        /// Whether our data to it goes through a relay (none while there is no path).
        relay: Option<bool>,
    },
    /// The answer to [`Session::net_info`]: how each peer is reached.
    NetInfo(Vec<PeerInfo>),
    /// The lobby is in the realm's list (see [`Session::set_public`]), or it is not and why: the
    /// realm cannot be reached, or turns the listing down. The session keeps trying, so `Ok`
    /// can follow an `Err`.
    Listed(Result<(), String>),
    /// The session could not go on.
    Failed(String),
    /// Quick play: queued with `players` in all (us included), for `waited`.
    Searching { players: u16, waited: Duration },
    /// Quick play: a group is formed; [`Session::answer`] it.
    Found(Found),
    /// Quick play: someone else declined the match found, and we are back in the queue.
    Requeued,
    /// Quick play, between races: the next race starts in `left`, on `track`, which are the
    /// `votes` so far (track and count, the most first) decided; the players `ready` said they
    /// are. Comes again on each change.
    Next {
        track: u32,
        left: Duration,
        votes: Vec<(u32, u8)>,
        ready: Vec<EndpointId>,
    },
}

/// A player in the lobby.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Player {
    pub id: EndpointId,
    /// What it drives (`GAME_CHARACTER_IDS` order).
    pub character: u8,
    /// What the other players at its machine drive (split screen), each in a slot of its own.
    pub extras: Vec<u8>,
    /// What it wants to be called, empty for none (see [`display_names`]).
    pub nick: String,
}

/// How we are connected to one peer.
#[derive(Debug)]
pub struct PeerInfo {
    pub id: EndpointId,
    /// The open network paths of the connection, the one in use or not.
    pub paths: Vec<PathInfo>,
    /// The round trip of our last ping to it and back (see [`Message::Ping`]), if one has come
    /// back yet. Unlike the paths' figures, this is the game's own message through the whole
    /// stack.
    pub ping: Option<Duration>,
    /// Packets sent and lost over all paths.
    pub sent_packets: u64,
    pub lost_packets: u64,
}

/// A network path to a peer: straight to it, or through a relay server.
#[derive(Debug)]
pub struct PathInfo {
    pub relay: bool,
    /// The remote address (the relay's URL for a relay path).
    pub addr: String,
    /// Whether our data goes this way.
    pub selected: bool,
    pub rtt: std::time::Duration,
}

impl PeerInfo {
    fn of(connection: &Connection, ping: Option<Duration>) -> PeerInfo {
        let stats = connection.stats();
        PeerInfo {
            id: connection.remote_id(),
            ping,
            paths: connection
                .paths()
                .iter()
                .map(|path| PathInfo {
                    relay: path.is_relay(),
                    addr: path.remote_addr().to_string(),
                    selected: path.is_selected(),
                    rtt: path.rtt(),
                })
                .collect(),
            sent_packets: stats.sent_packets,
            lost_packets: stats.lost_packets,
        }
    }
}

enum Command {
    Extras(Vec<u8>),
    Start {
        track: u32,
        hash: u64,
        rules: Rules,
        retail: RetailBots,
    },
    Provide {
        track: u32,
        hash: u64,
        bytes: Arc<Vec<u8>>,
    },
    Fetch {
        track: u32,
        hash: u64,
    },
    Announce(String),
    Standings(Standings),
    Countdown(Option<Countdown>),
    Say(String),
    Character(u8),
    Lock(bool),
    ShowBots(LobbyBots),
    Slots(Slots),
    Spectate(bool),
    Nickname(String),
    RaceOver,
    Ready,
    Have {
        slot: usize,
        first: Tick,
        pads: Vec<Pad>,
    },
    Input(Pad),
    ExtraInput(Vec<Pad>),
    BotInput(Vec<Pad>),
    Bots(Vec<u8>),
    Checksum {
        tick: Tick,
        hash: u64,
    },
    NetInfo,
    Stop,
    Pause(Option<Tick>),
    Public(Option<Public>),
    Promote(EndpointId),
    /// Quick play's answer to the match found.
    Answer(bool),
    /// Quick play, between races: ready for the next one (or not after all), or a vote for its
    /// track.
    Again,
    Unready,
    Vote(u32),
}

/// A lobby being hosted, or joined. Dropping it closes the connections.
pub struct Session {
    events: Mutex<Receiver<Event>>,
    commands: UnboundedSender<Command>,
    stop: Option<oneshot::Sender<()>>,
    #[cfg(not(target_arch = "wasm32"))]
    thread: Option<JoinHandle<()>>,
}

impl Session {
    /// Quick play: accepts the match of the last [`Event::Found`], or declines it (which keeps
    /// us out of the queue for a while).
    pub fn answer(&self, accept: bool) {
        let _ = self.commands.send(Command::Answer(accept));
    }

    /// Quick play, after a race: we are ready for the next one, which everyone in the lobby
    /// races anyway; when all are, it starts sooner ([`Event::Next`]).
    pub fn again(&self) {
        let _ = self.commands.send(Command::Again);
    }

    /// Quick play, after a race: not ready after all, until the next race's countdown begins.
    /// If everyone was, the next race is back to its wait.
    pub fn unready(&self) {
        let _ = self.commands.send(Command::Unready);
    }

    /// Quick play, after a race: our vote for the next race's track (a disc track's `LevelId`;
    /// a later vote replaces it). The most voted wins when the countdown begins.
    pub fn vote(&self, track: u32) {
        let _ = self.commands.send(Command::Vote(track));
    }

    /// What happened since the last call.
    pub fn poll(&self) -> Vec<Event> {
        self.events.lock().unwrap().try_iter().collect()
    }

    /// The first of what happened since the last call (or [`poll`](Self::poll)), if anything did.
    pub fn next_event(&self) -> Option<Event> {
        self.events.lock().unwrap().try_recv().ok()
    }

    /// Starts the race on level `track`, if we host the lobby. Everyone then gets
    /// [`Event::Started`]. `hash` is that of a custom track's contents (0 for the game's own),
    /// which has to be [provided](Self::provide) for the players who lack it. The race goes by
    /// `rules`, and has the `retail` bots after the players (the brain bots are
    /// [`set_bots`](Self::set_bots)').
    pub fn start(&self, track: u32, hash: u64, rules: Rules, retail: RetailBots) {
        let _ = self.commands.send(Command::Start {
            track,
            hash,
            rules,
            retail,
        });
    }

    /// Makes the custom track `track` (whose contents hash to `hash`) available to the players
    /// who ask for it, as `bytes`: what they get in [`Event::Blob`]. Larger than [`MAX_BLOB`] and
    /// it is not sent.
    pub fn provide(&self, track: u32, hash: u64, bytes: Arc<Vec<u8>>) {
        let _ = self.commands.send(Command::Provide { track, hash, bytes });
    }

    /// Asks the host for the custom track `track` that hashes to `hash`: [`Event::Blob`] brings
    /// it, or [`Event::BlobMissing`] says it cannot.
    pub fn fetch(&self, track: u32, hash: u64) {
        let _ = self.commands.send(Command::Fetch { track, hash });
    }

    /// Broadcasts `text` to everyone in the lobby, us included ([`Event::Announce`]), if we host
    /// it.
    pub fn announce(&self, text: impl Into<String>) {
        let _ = self.commands.send(Command::Announce(text.into()));
    }

    /// Broadcasts the countdown to a race to everyone in the lobby, us included
    /// ([`Event::Countdown`]), if we host it; `None` calls it off.
    pub fn count_down(&self, countdown: Option<Countdown>) {
        let _ = self.commands.send(Command::Countdown(countdown));
    }

    /// Broadcasts where the cup stands to everyone in the lobby, us included
    /// ([`Event::Standings`]), if we host it.
    pub fn standings(&self, standings: Standings) {
        let _ = self.commands.send(Command::Standings(standings));
    }

    /// Says `text` to everyone in the lobby, us included ([`Event::Chat`]): a guest's goes by the
    /// host. Cleaned with [`clean_chat`]; nothing is sent if that leaves nothing.
    pub fn say(&self, text: &str) {
        let _ = self.commands.send(Command::Say(clean_chat(text)));
    }

    /// Changes the character we drive, for the race that has not started yet. (Pass the one
    /// given to [`host`] or [`join`] again and nothing changes.)
    pub fn set_character(&self, character: u8) {
        let _ = self.commands.send(Command::Character(character));
    }

    /// Changes the characters of the other players at our machine, for the race that has not
    /// started yet, as `set_character` does ours, and how many they are. Like it, nothing changes
    /// while the host has characters fixed. More than there is room for are not
    /// taken ([`Event::NoRoom`]). If we only watch, they come in when we drive.
    pub fn set_extras(&self, extras: &[u8]) {
        let _ = self.commands.send(Command::Extras(clean_extras(extras)));
    }

    /// Fixes what everyone drives (`locked`), or frees it again, if we host the lobby: while it
    /// is fixed, no change of character is taken, ours or a guest's (a guest that joins keeps the
    /// one it joined with). Everyone is told in [`Event::Lobby`].
    pub fn lock_characters(&self, locked: bool) {
        let _ = self.commands.send(Command::Lock(locked));
    }

    /// Tells everyone in the lobby, in [`Event::Lobby`], what bots our races are filled with, if
    /// we host it.
    pub fn show_bots(&self, bots: LobbyBots) {
        let _ = self.commands.send(Command::ShowBots(bots));
    }

    /// How many karts our races take, from the next one started, if we host the lobby (not a
    /// match's). Everyone is told in [`Event::Lobby`], and whoever hosts after us keeps it. Not
    /// taken if there are more players than that.
    pub fn set_slots(&self, slots: Slots) {
        let _ = self.commands.send(Command::Slots(slots));
    }

    /// Changes whether we only watch, for the race that has not started yet (a guest's to do;
    /// the host always plays). The lobby's [`Event::Lobby`] follows.
    pub fn set_spectator(&self, spectator: bool) {
        let _ = self.commands.send(Command::Spectate(spectator));
    }

    /// Changes what we are called, at any time (in a race too): everyone in the lobby is told,
    /// and gets [`Event::Lobby`]. Cleaned with [`clean_nick`]. Holding to [`NICK_COOLDOWN`]
    /// between changes is the game's to do.
    pub fn set_nickname(&self, nick: &str) {
        let _ = self.commands.send(Command::Nickname(clean_nick(nick)));
    }

    /// The game is ready to play tick 0 (the level is up and the race built), after
    /// [`Event::Started`]. Once every player is, [`Event::Go`] comes.
    pub fn ready(&self) {
        let _ = self.commands.send(Command::Ready);
    }

    /// The answer to [`Event::Gone`]: the latest pads of that player we hold, from tick `first`
    /// (see `race::rollback::Rollback::recent`). We take no more of its pads after this.
    pub fn have(&self, slot: usize, first: Tick, pads: Vec<Pad>) {
        let _ = self.commands.send(Command::Have { slot, first, pads });
    }

    /// Our pad for the tick being played, which goes to the others at once. One per tick
    /// played, from [`Event::Go`] on.
    pub fn input(&self, pad: Pad) {
        let _ = self.commands.send(Command::Input(pad));
    }

    /// The pads of our extra players (split screen) for the tick being played, one for each in
    /// the order of their slots (`locals` of [`Event::Started`], after the first). They go out
    /// with our own pad of the tick, so they come before its [`input`](Self::input).
    pub fn extra_input(&self, pads: Vec<Pad>) {
        let _ = self.commands.send(Command::ExtraInput(pads));
    }

    /// The host's: the pads of its bots for the tick being played, one for each in the order of
    /// their slots (see [`Event::Started`]). They go out with our own pad of the tick, so they
    /// come before its [`input`](Self::input) (and after the [`extra_input`](Self::extra_input)).
    pub fn bot_input(&self, pads: Vec<Pad>) {
        let _ = self.commands.send(Command::BotInput(pads));
    }

    /// The host's: the races started from now on have bots after the players, up to
    /// the lobby's [`Slots`] (alone, [`MAX_KARTS_ALONE`]), of these characters (as many of the first of
    /// them as it takes). None, to race without.
    pub fn set_bots(&self, characters: Vec<u8>) {
        let _ = self.commands.send(Command::Bots(characters));
    }

    /// Tells the session that the race is over, which the game decides (a win, a stop): players
    /// who join from now on are not told that a race is in progress. (The host's to say.)
    pub fn over(&self) {
        let _ = self.commands.send(Command::RaceOver);
    }

    /// Ends the race in progress for everyone, if we host the lobby: they get [`Event::Stopped`]
    /// (we do not; we know). The lobby stays, and [`Session::start`] starts another race.
    pub fn stop(&self) {
        let _ = self.commands.send(Command::Stop);
    }

    /// Pauses the race in progress for everyone at tick `at`, if we host the lobby. Everyone gets
    /// [`Event::Paused`], we too. Nobody is removed for being silent while it is paused.
    pub fn pause(&self, at: Tick) {
        let _ = self.commands.send(Command::Pause(Some(at)));
    }

    /// Resumes the race that [`Session::pause`] paused.
    pub fn resume(&self) {
        let _ = self.commands.send(Command::Pause(None));
    }

    /// Hands the lobby over to the guest `to`, if we host it and no race is on: it hosts from
    /// then on, and the rest of us (we too) join it, as they would if the host had left. The
    /// public listing, if any, goes with it. Why it cannot be done, or that the guest did not
    /// answer, comes as an [`Event::Announce`]; on success the others get [`Event::Announce`] and
    /// [`Event::Joined`] of the new host, and `to` gets [`Event::Promoted`].
    pub fn promote(&self, to: EndpointId) {
        let _ = self.commands.send(Command::Promote(to));
    }

    /// Lists the lobby in a realm, for anyone to find and join, or takes it off the list
    /// (`None`), if we host it. [`Event::Listed`] says whether it worked. The players and the
    /// state of the lobby in the list follow the lobby; the name and the track are as given
    /// here, so call it again when the track changes.
    pub fn set_public(&self, public: Option<Public>) {
        let _ = self.commands.send(Command::Public(public));
    }

    /// Asks how each peer is reached; [`Event::NetInfo`] answers.
    pub fn net_info(&self) {
        let _ = self.commands.send(Command::NetInfo);
    }

    /// Tells the others the hash of our sim before `tick`, for them to compare with theirs.
    /// (The hashes are taken at the same ticks by all, see `race::rollback::Rollback`.)
    pub fn checksum(&self, tick: Tick, hash: u64) {
        let _ = self.commands.send(Command::Checksum { tick, hash });
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // The thread says goodbye to the peers (which can take a while) on its own: the game
        // does not wait for it.
        self.stop.take();
        #[cfg(not(target_arch = "wasm32"))]
        self.thread.take();
    }
}

/// What the network thread has of the game.
struct Io {
    events: mpsc::Sender<Event>,
    commands: UnboundedReceiver<Command>,
    stop: oneshot::Receiver<()>,
}

impl Io {
    fn event(&self, event: Event) {
        let _ = self.events.send(event);
    }
}

/// Opens a lobby, driving `character` and called `nick` (empty for none, see [`clean_nick`]).
/// `extras` are the characters of the other players at our machine (split screen); at most
/// [`MAX_PLAYERS`] with the first.
/// [`Event::Open`] comes once it can be reached.
///
/// `build` is the version of the sim (`race::SIM_VERSION`): a guest with another is turned away.
pub fn host(character: u8, extras: &[u8], nick: &str, build: u32) -> Session {
    let nick = clean_nick(nick);
    let extras = clean_extras(extras);
    spawn(move |endpoint, io| {
        Box::pin(run(endpoint, io, Role::Host, character, extras, nick, build, false, None))
    })
}

/// Joins the lobby of `ticket`, driving `character` and called `nick`, with `extras` as in
/// [`host`].
///
/// `build` is the version of the sim (`race::SIM_VERSION`): the host turns us away if its own is
/// another.
pub fn join(ticket: Ticket, character: u8, extras: &[u8], nick: &str, build: u32) -> Session {
    enter(ticket, character, clean_extras(extras), nick, build, false)
}

/// Joins the lobby of `ticket` to watch: we are not one of the players of its races and make no
/// pads, but get everyone's, so the game can play the race along with them. We are in the roster
/// after the last player ([`Event::Started`]'s `slot` is past its `characters`), and in no
/// [`Event::Lobby`]. `build` is as in [`join`].
pub fn spectate(ticket: Ticket, nick: &str, build: u32) -> Session {
    enter(ticket, 0, Vec::new(), nick, build, true)
}

fn enter(ticket: Ticket, character: u8, extras: Vec<u8>, nick: &str, build: u32, spectator: bool) -> Session {
    let nick = clean_nick(nick);
    spawn(move |endpoint, io| {
        Box::pin(run(
            endpoint,
            io,
            Role::Join(ticket),
            character,
            extras,
            nick,
            build,
            spectator,
            None,
        ))
    })
}

/// What a player is told when the lobby has only `free` slots, fewer than it needs.
pub fn no_room(free: usize) -> String {
    match free {
        0 => "The lobby is full".into(),
        1 => "Not enough room in the lobby: 1 slot left".into(),
        n => format!("Not enough room in the lobby: {n} slots left"),
    }
}

/// The extra players a machine can have: no more than the race has room for besides the first.
fn clean_extras(extras: &[u8]) -> Vec<u8> {
    extras.iter().copied().take(MAX_PLAYERS - 1).collect()
}

type Task = std::pin::Pin<Box<dyn Future<Output = Result<(), Error>>>>;

fn spawn(run: impl FnOnce(Endpoint, Io) -> Task + Send + 'static) -> Session {
    let (events_tx, events) = mpsc::channel();
    let (commands, commands_rx) = unbounded_channel();
    let (stop, stop_rx) = oneshot::channel();
    // Made where it runs: the session is not `Send`.
    let session = move || async move {
        let result: Result<(), Error> = async {
            let endpoint = endpoint_builder()
                .alpns(vec![ALPN.to_vec(), MESH_ALPN.to_vec()])
                .transport_config(session_transport())
                .bind()
                .await?;
            let io = Io {
                events: events_tx.clone(),
                commands: commands_rx,
                stop: stop_rx,
            };
            let result = run(endpoint.clone(), io).await;
            endpoint.close().await;
            result
        }
        .await;
        if let Err(e) = result {
            let _ = events_tx.send(Event::Failed(e.to_string()));
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    let thread = std::thread::Builder::new()
        .name("net".into())
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("the network runtime")
                .block_on(session())
        })
        .expect("the network thread");
    // A browser has no threads: there the session is a task of the page's event loop, which
    // runs between the frames.
    #[cfg(target_arch = "wasm32")]
    n0_future::task::spawn(session());
    Session {
        events: Mutex::new(events),
        commands,
        stop: Some(stop),
        #[cfg(not(target_arch = "wasm32"))]
        thread: Some(thread),
    }
}

#[cfg(test)]
mod relay_url_tests {
    use super::parse_relay;

    #[test]
    fn the_scheme_is_https_unless_given() {
        assert_eq!(parse_relay("relay.example.com").unwrap(), parse_relay("https://relay.example.com").unwrap());
        assert!(parse_relay("http://relay.example.com").unwrap().starts_with("http://"));
        assert!(parse_relay("relay.example.com:8443").unwrap().contains(":8443"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_stay_between_a_retail_grid_and_the_most() {
        assert_eq!(Slots::default().get(), MAX_PLAYERS);
        assert_eq!([0, 8, 12, 16, 255].map(|n| Slots::new(n).get()), [8, 8, 12, 16, 16]);
    }

    #[test]
    fn public_relays_have_no_trailing_dot() {
        let urls: Vec<RelayUrl> = public_relays().urls();
        assert_eq!(urls.len(), iroh::defaults::prod::default_relay_map().len());
        for url in urls {
            assert!(!url.host_str().unwrap().ends_with('.'), "{url}");
        }
    }
}
