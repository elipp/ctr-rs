//! The loop of a session: one task that takes the commands of the game, the messages of every
//! connection and the clock, and answers with events.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use iroh::endpoint::Connection;
use iroh::{Endpoint, EndpointAddr, EndpointId};
use n0_future::time::{Instant, Interval, MissedTickBehavior, interval, sleep, timeout};
use tokio::sync::mpsc::unbounded_channel;

use crate::matchmake::{COUNTDOWN_SECONDS, Matchmade, Registration, listed, register};
use crate::conn::{
    Heard, RACE_IN_PROGRESS, listen, one_per_peer, send_datagram, send_delivered, send_reliably,
    stamp,
};
use crate::peers::{
    Departure, Guest, Handoff, Heirs, HostState, Link, Plan, Role, dial_links, room_for, stalled,
    start_over,
};
use crate::realm::Publisher;
use crate::transfers::{Transfer, Verdict};
use crate::wire::{Countdown, Message, PING_SECONDS};
use crate::{
    ALPN, Command, RetailBots, Error, NOT_NOW, Event, Io, KICK_AFTER_DEFAULT, KICKED, MAX_BLOB, MAX_KARTS_ALONE, MAX_PLAYERS, MESH_ALPN, PeerInfo, Player,
    Public, RateLimit, Tick, Ticket, clean_chat, clean_nick, kick_after,
};

/// What a lobby of a match says to whatever only a host could otherwise do.
const MATCHMADE: &str = "Not in a quick play lobby";

/// How long a guest tries to reach the player that would host the lobby in the place of a host
/// that left, before it goes on to the next one.
const HEIR_DIAL_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a guest has to answer that it takes the lobby over, before the host gives up.
const HANDOFF_ANSWER: Duration = Duration::from_secs(5);

/// How long the host waits for the realm to take the listing over, before it hands the lobby
/// over anyway (the new host then lists it afresh).
const HANDOFF_REALM: Duration = Duration::from_secs(3);

/// Why the lobby cannot be handed over to `to` now, if it cannot.
fn handoff_problem(host: &HostState, me: EndpointId, to: EndpointId) -> Option<&'static str> {
    if to == me {
        return Some("You are the host already");
    }
    if host.handoff.is_some() {
        return Some(NOT_NOW);
    }
    if host.racing {
        return Some(NOT_NOW);
    }
    if host.start_wanted.is_some() || !host.transfers.idle() {
        return Some(NOT_NOW);
    }
    match host
        .guests
        .iter()
        .find(|g| g.id == to && !host.gone.contains(&g.id))
    {
        None => Some("There is no such player in the lobby"),
        Some(g) if g.spectator || g.hello.is_none() => {
            Some("A player who only watches cannot host")
        }
        Some(g) if g.hard => {
            Some("That player is behind a NAT that others cannot reach, and cannot host")
        }
        Some(_) => None,
    }
}

/// What a player is called in what the lobby says: its nick, or its short key.
fn name_of(id: EndpointId, nick: &str) -> String {
    if nick.is_empty() {
        id.fmt_short().to_string()
    } else {
        nick.to_string()
    }
}

/// Offers the lobby to `to` (checked by [`handoff_problem`]): it hosts once it says it is ready.
async fn offer_handoff(host: &mut HostState, to: EndpointId, io: &Io) {
    let guest = host.guests.iter().find(|g| g.id == to).expect("checked");
    let offer = Message::Handoff { to: *to.as_bytes() };
    if send_reliably(&guest.connection, &offer).await.is_ok() {
        host.handoff = Some(Handoff { to, until: Instant::now() + HANDOFF_ANSWER });
    } else {
        io.event(Event::Announce("The player could not be reached".into()));
    }
}

/// Us and the guests in the lobby that said what they drive and did not leave.
fn present(host: &HostState, me: EndpointId) -> Vec<EndpointId> {
    let here = host.guests.iter().filter(|g| g.hello.is_some() && !host.gone.contains(&g.id));
    std::iter::once(me).chain(here.map(|g| g.id)).collect()
}

/// Tells everyone in a match's lobby, and us, when its next race starts and on which track, by
/// the votes of the players `present` so far, and which of them are ready. (Nothing outside a
/// wait for one.)
async fn tell_next(host: &HostState, m: &mut Matchmade, present: &[EndpointId], io: &Io) {
    let Some(next) = m.next else {
        return;
    };
    let votes = m.pick(present);
    let left = next.saturating_duration_since(Instant::now());
    let ready: Vec<EndpointId> = present.iter().copied().filter(|id| m.ready.contains(id)).collect();
    let message = Message::Next {
        track: m.track,
        rolled: m.rolled,
        seed: m.rules.seed,
        ms: left.as_millis().min(u128::from(u32::MAX)) as u32,
        votes: votes.clone(),
        ready: ready.iter().map(|id| *id.as_bytes()).collect(),
    };
    for guest in &host.guests {
        let _ = send_reliably(&guest.connection, &message).await;
    }
    io.event(Event::Next { track: m.track, left, votes, ready });
}

/// Tells everyone in the lobby, and us, of the countdown to a race (or that it is off).
async fn count_down(host: &HostState, io: &Io, countdown: Option<Countdown>) {
    let message = Message::Countdown(countdown);
    for guest in &host.guests {
        let _ = send_reliably(&guest.connection, &message).await;
    }
    io.event(Event::Countdown(countdown));
}

/// Tells everyone in the lobby, and us.
async fn announce(host: &HostState, io: &Io, text: String) {
    let message = Message::Announce { text: text.clone() };
    for guest in &host.guests {
        let _ = send_reliably(&guest.connection, &message).await;
    }
    io.event(Event::Announce(text));
}

/// A match's lobby keeps its guests in the match's order, which the slots and the heirs
/// (`Message::Lobby`'s order) follow; everyone else's in the order they joined.
fn in_match_order(host: &mut HostState, matchmade: &Option<Matchmade>) {
    if let Some(m) = matchmade {
        host.guests.sort_by_key(|g| m.rank(g.id));
    }
}

/// How often the packets go out, once per game tick. They are sent whether or not there is
/// news: when a packet is lost and the game then waits for it, the resend is what gets it going.
pub(crate) fn send_interval() -> Interval {
    let mut interval = interval(Duration::from_millis(1000 / 30));
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    interval
}

/// A message on a stream of its own, which iroh delivers whole and in order.
/// The host tells everyone, itself included, who is in the lobby: itself, then the guests that
/// have said what they drive, in the order they joined. Whoever left (`gone`) during the race
/// that is on, or just ended, is not in it, though the race still holds their place in `guests`.
pub(crate) async fn tell_lobby(
    me: EndpointId,
    character: u8,
    nick: &str,
    host: &HostState,
    io: &Io,
) {
    let guests: Vec<&Guest> = host
        .guests
        .iter()
        .filter(|g| !host.gone.contains(&g.id))
        .collect();
    let players: Vec<Player> = std::iter::once(Player {
        id: me,
        character,
        nick: nick.to_string(),
        extras: host.extras.clone(),
    })
    .chain(guests.iter().filter(|g| !g.spectator).filter_map(|g| {
        g.hello.map(|(_, character)| Player {
            id: g.id,
            character,
            nick: g.nick.1.clone(),
            extras: g.extras.clone(),
        })
    }))
    .collect();
    let spectators: Vec<Player> = guests
        .iter()
        .filter(|g| g.spectator && g.hello.is_some())
        .map(|g| Player {
            id: g.id,
            character: 0,
            nick: g.nick.1.clone(),
            extras: Vec::new(),
        })
        .collect();
    let message = Message::Lobby {
        players: players
            .iter()
            .map(|p| (*p.id.as_bytes(), p.character, p.nick.clone(), p.extras.clone()))
            .collect(),
        watching: spectators
            .iter()
            .map(|p| (*p.id.as_bytes(), p.nick.clone()))
            .collect(),
        public: host
            .public
            .as_ref()
            .map(|p| (*p.realm.as_bytes(), p.name.clone(), p.track.clone())),
        locked: host.locked,
        bots: host.shown_bots,
        slots: host.slots.get() as u8,
    };
    for guest in &guests {
        let _ = send_reliably(&guest.connection, &message).await;
    }
    io.event(Event::Lobby {
        players,
        spectators,
        you: Some(0),
        locked: host.locked,
        bots: host.shown_bots,
        slots: host.slots,
    });
}

/// Tells the realm how the lobby stands now (it sends only what changed).
fn refresh_listing(host: &HostState, build: u32) {
    if let Some(publisher) = &host.publisher {
        publisher.refresh(
            host.taken().min(u8::MAX as usize) as u8,
            host.slots.get() as u8,
            host.racing,
            build,
        );
    }
}

/// The session of a lobby host or of a player who joined one. They differ in the lobby (the
/// host takes the joins and starts the race) and in the barrier before tick 0 (the host collects
/// the [`Message::Ready`]s and sends the [`Message::Go`]); the race is the same for both.
/// Whether our NAT gives another public address for each peer we talk to, as far as iroh has
/// found out (not, until it has). A player behind one can only be reached by dialing.
pub(crate) fn hard_nat(endpoint: &Endpoint) -> bool {
    use iroh::Watcher;
    endpoint
        .net_report()
        .get()
        .and_then(|report| report.mapping_varies_by_dest())
        .unwrap_or(false)
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run(
    endpoint: Endpoint,
    mut io: Io,
    role: Role,
    mut character: u8,
    mut extras: Vec<u8>,
    mut nick: String,
    build: u32,
    mut spectator: bool,
    mut matchmade: Option<Matchmade>,
) -> Result<(), Error> {
    let me = endpoint.id();
    let (heard_tx, mut heard) = unbounded_channel::<(EndpointId, Heard)>();
    let (dialed_tx, mut dialed) = unbounded_channel::<Connection>();

    // The lobby. The host has the guests (in `host`); a guest has the host.
    let mut host: Option<HostState> = None;
    let mut host_connection: Option<Connection> = None;
    let mut hellos = 0;
    // The custom tracks we can send, and the ones we asked the host for.
    let mut provided: HashMap<(u32, u64), Arc<Vec<u8>>> = HashMap::new();
    let mut fetching: HashSet<(u32, u64)> = HashSet::new();
    // The host: the sends of maps that ended.
    let (sent_tx, mut sent) = unbounded_channel::<Transfer>();

    // A guest: what it would carry the lobby on with if the host left, and whether a race is on
    // (which it cannot yet: see `Heard::Closed`). A match has its heirs before any lobby does.
    // We are ready for the match's next race (`Command::Again`) and vote for its track
    // (`Command::Vote`): every host we come to is told.
    let mut want_again = false;
    let mut my_vote: Option<u32> = None;
    // Hosting a match's lobby: its registration at the matchmaker, and what it was last told.
    let mut registration: Option<Registration> = None;
    let mut told_open: Option<(u8, Vec<(EndpointId, String)>)> = None;
    let mut heirs = Heirs {
        order: matchmade.as_ref().map(|m| m.players.clone()).unwrap_or_default(),
        ..Heirs::default()
    };
    let mut race_on = false;

    match &role {
        Role::Host => {
            tokio::select! {
                _ = &mut io.stop => return Ok(()),
                _ = endpoint.online() => {}
            }
            // (Nobody joins a match's lobby by ticket: its players have the coordinator's.)
            if matchmade.is_none() {
                io.event(Event::Open(Ticket::of(&endpoint.addr())));
            }
            // The lobby has us in it from the start.
            let state = HostState {
                extras: extras.clone(),
                shown_bots: matchmade.as_ref().map(Matchmade::shown_bots).unwrap_or_default(),
                ..HostState::default()
            };
            tell_lobby(me, character, &nick, &state, &io).await;
            host = Some(state);
        }
        Role::Join(ticket) => {
            let connected = tokio::select! {
                _ = &mut io.stop => return Ok(()),
                connection = endpoint.connect(ticket.addr(), &ALPN) => connection,
            };
            match connected {
                Ok(connection) => {
                    io.event(Event::Joined(ticket.id));
                    let hello = Message::Hello {
                        character,
                        extras: extras.clone(),
                        seq: 0,
                        build,
                        nick: nick.clone(),
                        spectator,
                    };
                    send_reliably(&connection, &hello).await?;
                    send_reliably(&connection, &Message::Nat { hard: hard_nat(&endpoint) }).await?;
                    hellos = 1;
                    listen(connection.clone(), ticket.id, heard_tx.clone());
                    host_connection = Some(connection);
                }
                // The next of the match's order hosts in its coordinator's place: the loop below
                // finds it, as when a host leaves.
                Err(_) if matchmade.is_some() => {
                    heirs.dead.insert(ticket.id);
                    heirs.searching = true;
                }
                Err(e) if crate::realm::is_alpn_mismatch(&e) => {
                    return Err("the host is on a different version of the game".into());
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
    let mut host_id = match &role {
        Role::Host => me,
        Role::Join(ticket) => ticket.id,
    };

    let (reached_tx, mut reached) = unbounded_channel::<(EndpointId, Option<Connection>)>();

    // The race.
    let mut plan: Option<Plan> = None;
    let mut links: HashMap<EndpointId, Link> = HashMap::new();
    // Connections from players that are not in the roster (yet): the start may not have come.
    let mut unclaimed: Vec<Connection> = Vec::new();
    let mut game_ready = false;
    let mut ready_sent = false;
    let mut running = false;
    // The host paused the race (`Command::Pause`): nobody is removed for being silent meanwhile.
    let mut paused = false;
    // The players that left the race on the way (everyone learns of it from the host).
    let mut departed: HashSet<EndpointId> = HashSet::new();
    // Which race this is, counted from 0.
    let mut epoch: u32 = 0;
    let mut timer = send_interval();
    // The last round trip to each player, from the pings.
    let mut pings: HashMap<EndpointId, Duration> = HashMap::new();
    let mut ping_timer = interval(Duration::from_secs(PING_SECONDS));
    ping_timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // The host: how often the listing of the lobby in the realm is checked for news (the guests
    // come and go in many places).
    let mut list_timer = interval(Duration::from_secs(1));
    list_timer.set_missed_tick_behavior(MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = &mut io.stop => {
                let lobby = host.iter().flat_map(|h| &h.guests).map(|g| &g.connection).chain(host_connection.as_ref());
                for connection in lobby.chain(links.values().map(|l| &l.connection)) {
                    connection.close(0u32.into(), b"bye");
                }
                return Ok(());
            }
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else { return Ok(()) };
                let Ok(accepting) = incoming.accept() else { continue };
                let Ok(connection) = accepting.await else { continue };
                let id = connection.remote_id();
                // (The endpoint ids are the match's word for who is in it, and QUIC's proof.)
                if matchmade.as_ref().is_some_and(|m| m.rank(id).is_none()) {
                    connection.close(0u32.into(), b"not in the match");
                    continue;
                }
                // A link of the race, from a player of the roster (or one that is early).
                if connection.alpn() == MESH_ALPN {
                    listen(connection.clone(), id, heard_tx.clone());
                    unclaimed.push(connection);
                    continue;
                }
                match &mut host {
                    // A player who joins in a race waits for the next one.
                    Some(host) => {
                        // A player who comes back to the lobby (it was removed from the race, or
                        // its connection is dead and we have not seen it yet) is a new guest:
                        // the race it was in is lost to it, but the lobby is not.
                        if let Some(old) = host.guests.iter().find(|g| g.id == id) {
                            old.connection.close(0u32.into(), b"rejoined");
                        }
                        host.guests.retain(|g| g.id != id);
                        host.gone.remove(&id);
                        let guest = Guest { id, connection: connection.clone(), hello: None, extras: Vec::new(), nick: (0, String::new()), spectator: false, hard: false };
                        io.event(Event::PeerJoined(id));
                        if host.racing {
                            let wait = Message::Announce { text: RACE_IN_PROGRESS.into() };
                            let _ = send_reliably(&connection, &wait).await;
                        }
                        listen(connection, id, heard_tx.clone());
                        host.guests.push(guest);
                        in_match_order(host, &matchmade);
                    }
                    // A player that takes us for the host (we are about to be).
                    None => {
                        listen(connection.clone(), id, heard_tx.clone());
                        unclaimed.push(connection);
                    }
                }
            }
            Some(message) = async {
                match &mut registration {
                    Some(r) => r.heard.recv().await,
                    None => std::future::pending().await,
                }
            } => if let score::matching::ToClient::Admit { id, players } = message
                && let Some(m) = &mut matchmade
                && let Some(r) = &registration
            {
                // They are counted in for the next race: they came to race.
                for player in &players {
                    if let Ok(id) = EndpointId::from_bytes(&player.endpoint) {
                        m.admit(id);
                        m.ready(id);
                    }
                }
                let _ = r.tell.send(score::matching::ToServer::Admitted { id });
            },
            // (Wakes the loop for the start below.)
            _ = sleep(matchmade.as_ref().and_then(|m| m.wake(Instant::now())).map_or(Duration::ZERO, |w| w.saturating_duration_since(Instant::now()))),
                if host.is_some() && matchmade.as_ref().and_then(|m| m.wake(Instant::now())).is_some_and(|w| Instant::now() < w) => {}
            _ = sleep(host.as_ref().and_then(|h| h.handoff.as_ref()).map_or(Duration::ZERO, |h| h.until.saturating_duration_since(Instant::now()))),
                if host.as_ref().is_some_and(|h| h.handoff.is_some()) =>
            {
                if let Some(host) = &mut host {
                    host.handoff = None;
                }
                io.event(Event::Announce("The player did not accept the promotion: you are still the host".into()));
            }
            Some(transfer) = sent.recv() => if let Some(host) = &mut host {
                host.transfers.finish(&transfer);
            },
            _ = list_timer.tick(), if host.as_ref().is_some_and(|h| h.publisher.is_some()) => {
                if let Some(host) = &host {
                    refresh_listing(host, build);
                }
            }
            Some((candidate, connection)) = reached.recv() => {
                // The heir we dialed is the host now (as far as we know), or could not be reached.
                if heirs.dialing == Some(candidate) {
                    heirs.dialing = None;
                    match connection {
                        Some(connection) => {
                            listen(connection.clone(), candidate, heard_tx.clone());
                            host_id = candidate;
                            host_connection = Some(connection.clone());
                            io.event(Event::Joined(candidate));
                            // As if we joined it: the host takes the latest Hello it has.
                            let hello = Message::Hello { character, extras: extras.clone(), seq: hellos, build, nick: nick.clone(), spectator };
                            let _ = send_reliably(&connection, &hello).await;
                            let _ = send_reliably(&connection, &Message::Nat { hard: hard_nat(&endpoint) }).await;
                            if want_again {
                                let _ = send_reliably(&connection, &Message::Again).await;
                            }
                            if let Some(track) = my_vote {
                                let _ = send_reliably(&connection, &Message::Vote { track }).await;
                            }
                            hellos += 1;
                        }
                        None => {
                            heirs.dead.insert(candidate);
                            heirs.searching = true;
                        }
                    }
                }
            }
            Some(connection) = dialed.recv() => {
                listen(connection.clone(), connection.remote_id(), heard_tx.clone());
                unclaimed.push(connection);
            }
            Some(command) = io.commands.recv() => match command {
                // A match's lobby has the matchmaker's rules, track and order, and a host that is
                // one of the players: nothing of it is anyone's to change.
                Command::Start { .. }
                | Command::Promote(_)
                | Command::Public(_)
                | Command::Pause(_)
                | Command::Stop
                | Command::Spectate(_)
                    if matchmade.is_some() =>
                {
                    io.event(Event::Announce(MATCHMADE.into()));
                }
                Command::Lock(_) | Command::ShowBots(_) | Command::Slots(_) | Command::Bots(_) if matchmade.is_some() => {}
                // Goes ahead below, once every guest has said what it drives.
                Command::Start { track, hash, rules, retail } => if let Some(host) = &mut host
                    && host.handoff.is_none()
                {
                    host.start_wanted = Some((track, hash, rules, retail));
                },
                Command::Promote(to) => if let Some(host) = &mut host {
                    match handoff_problem(host, me, to) {
                        Some(problem) => io.event(Event::Announce(problem.into())),
                        // The guest says it is ready (below) before anything else is done.
                        None => offer_handoff(host, to, &io).await,
                    }
                },
                Command::Provide { track, hash, bytes } => {
                    provided.insert((track, hash), bytes);
                }
                // Once: the host does not answer a second ask for a map that is on its way.
                Command::Fetch { track, hash } => if let Some(connection) = &host_connection
                    && fetching.insert((track, hash))
                {
                    send_reliably(connection, &Message::Want { track, hash }).await?;
                },
                Command::Pause(at) => if let Some(host) = &host
                    && host.racing
                {
                    paused = at.is_some();
                    // The pause does not count as silence.
                    if !paused {
                        for link in links.values_mut() {
                            link.advanced = Instant::now();
                        }
                    }
                    for guest in &host.guests {
                        let _ = send_reliably(&guest.connection, &Message::Pause { epoch, at }).await;
                    }
                    io.event(Event::Paused(at));
                },
                Command::Stop => if let Some(host) = &host {
                    for guest in &host.guests {
                        let _ = send_reliably(&guest.connection, &Message::Stop { epoch }).await;
                    }
                },
                Command::Announce(text) => if let Some(host) = &host {
                    announce(host, &io, text).await;
                },
                Command::Countdown(countdown) => if let Some(host) = &host {
                    count_down(host, &io, countdown).await;
                },
                Command::Standings(standings) => if let Some(host) = &host {
                    let message = Message::Standings(standings.clone());
                    for guest in &host.guests {
                        let _ = send_reliably(&guest.connection, &message).await;
                    }
                    io.event(Event::Standings(standings));
                },
                Command::Say(text) => if !text.is_empty() {
                    if let Some(host) = &host {
                        let chat = Message::Chat { from: *me.as_bytes(), text: text.clone() };
                        for guest in &host.guests {
                            let _ = send_reliably(&guest.connection, &chat).await;
                        }
                        io.event(Event::Chat { from: me, text });
                    } else if let Some(connection) = &host_connection {
                        let _ = send_reliably(connection, &Message::Say { text }).await;
                    }
                },
                Command::Character(c) => if !host.as_ref().is_some_and(|h| h.racing || h.locked) {
                    character = c;
                    if let Some(host) = &host {
                        tell_lobby(me, character, &nick, host, &io).await;
                    }
                    if let Some(connection) = &host_connection {
                        // The host takes the latest Hello it has, so one that is sent again overrides.
                        let hello = Message::Hello { character, extras: extras.clone(), seq: hellos, build, nick: nick.clone(), spectator };
                        send_reliably(connection, &hello).await?;
                        hellos += 1;
                    }
                },
                // (A guest's are for its host to take, or not: `Message::NoRoom`.)
                Command::Extras(new) => if new != extras && !host.as_ref().is_some_and(|h| h.racing || h.locked) {
                    if let Some(host) = &host
                        && matchmade.is_none()
                        && let had = 1 + host.extras.len()
                        && let Err(free) = room_for(host.slots, host.taken() - had, had, 1 + new.len())
                    {
                        io.event(Event::NoRoom { free, spectator: false });
                        continue;
                    }
                    extras = new;
                    if let Some(host) = &mut host {
                        host.extras = extras.clone();
                        tell_lobby(me, character, &nick, host, &io).await;
                    }
                    if let Some(connection) = &host_connection {
                        let hello = Message::Hello { character, extras: extras.clone(), seq: hellos, build, nick: nick.clone(), spectator };
                        send_reliably(connection, &hello).await?;
                        hellos += 1;
                    }
                },
                Command::Lock(locked) => if let Some(host) = &mut host
                    && host.locked != locked
                {
                    host.locked = locked;
                    tell_lobby(me, character, &nick, host, &io).await;
                },
                Command::ShowBots(bots) => if let Some(host) = &mut host
                    && host.shown_bots != bots
                {
                    host.shown_bots = bots;
                    tell_lobby(me, character, &nick, host, &io).await;
                },
                Command::Slots(slots) => if let Some(host) = &mut host
                    && host.slots != slots
                {
                    if host.taken() > slots.get() {
                        io.event(Event::Announce(format!("There are {} players in the lobby", host.taken())));
                        continue;
                    }
                    host.slots = slots;
                    refresh_listing(host, build);
                    tell_lobby(me, character, &nick, host, &io).await;
                },
                Command::Spectate(watch) => if watch != spectator && let Some(connection) = &host_connection {
                    spectator = watch;
                    let hello = Message::Hello { character, extras: extras.clone(), seq: hellos, build, nick: nick.clone(), spectator };
                    send_reliably(connection, &hello).await?;
                    hellos += 1;
                },
                // Unlike the character, a nickname can change in a race: the host tells everyone.
                Command::Nickname(new) => if new != nick {
                    nick = new;
                    if let Some(host) = &host {
                        tell_lobby(me, character, &nick, host, &io).await;
                    }
                    if let Some(connection) = &host_connection {
                        let message = Message::Nick { seq: hellos, nick: nick.clone() };
                        send_reliably(connection, &message).await?;
                        hellos += 1;
                    }
                },
                Command::Have { slot, first, pads } => match &host_connection {
                    Some(connection) => {
                        let have = Message::Have { epoch, slot: slot as u8, first, pads };
                        send_reliably(connection, &have).await?;
                    }
                    None => if let Some(host) = &mut host
                        && let Some(d) = host.departures.get_mut(&slot)
                    {
                        d.heard(0, first, pads);
                    },
                },
                Command::Ready => game_ready = true,
                Command::RaceOver => {
                    race_on = false;
                    paused = false;
                    if let Some(host) = &mut host {
                        host.racing = false;
                        // Whoever left during the race is out of the lobby now that it is over.
                        if !host.gone.is_empty() {
                            tell_lobby(me, character, &nick, host, &io).await;
                        }
                    }
                }
                Command::Public(public) => if let Some(host) = &mut host {
                    host.public = public.clone();
                    match public {
                        Some(public) => {
                            if host.publisher.as_ref().is_none_or(|p| p.realm != public.realm) {
                                host.publisher = Some(Publisher::start(&endpoint, public.realm, io.events.clone()));
                            }
                            if let Some(publisher) = &mut host.publisher {
                                publisher.set(Some(public));
                            }
                        }
                        None => if let Some(publisher) = &mut host.publisher {
                            publisher.set(None);
                        },
                    }
                    refresh_listing(host, build);
                    // The guests keep how it is listed, for one of them to carry on with.
                    tell_lobby(me, character, &nick, host, &io).await;
                },
                Command::NetInfo => {
                    let peers = one_per_peer(
                        links.values().map(|l| &l.connection),
                        host.iter()
                            .flat_map(|h| &h.guests)
                            .map(|g| &g.connection)
                            .chain(&host_connection)
                            .chain(&unclaimed),
                    )
                    .into_iter()
                    .map(|c| PeerInfo::of(c, pings.get(&c.remote_id()).copied()))
                    .collect();
                    io.event(Event::NetInfo(peers));
                }
                Command::Input(pad) => if running {
                    for link in links.values_mut() {
                        link.sender.push(pad);
                        link.send();
                    }
                },
                // (They go with our own pad, which follows.) The streams are our extra players' first,
                // then (the host's) the bots'.
                Command::ExtraInput(pads) => if running {
                    for link in links.values_mut() {
                        for ((sender, _), &pad) in link.extra_senders.iter_mut().zip(&pads) {
                            sender.push(pad);
                        }
                    }
                },
                Command::BotInput(pads) => if running && let Some(plan) = &plan {
                    let own = plan.locals_of(me).len().saturating_sub(1);
                    for link in links.values_mut() {
                        for ((sender, _), &pad) in link.extra_senders.iter_mut().skip(own).zip(&pads) {
                            sender.push(pad);
                        }
                    }
                },
                Command::Bots(characters) => if let Some(host) = &mut host {
                    host.bots = characters;
                },
                // (Quick play's, of the queue before the lobby.)
                Command::Answer(_) => {}
                Command::Again => match &mut matchmade {
                    Some(m) => {
                        want_again = true;
                        if let Some(host) = &host {
                            if m.ready(me) {
                                tell_next(host, m, &present(host, me), &io).await;
                            }
                        } else if let Some(connection) = &host_connection {
                            send_reliably(connection, &Message::Again).await?;
                        }
                    }
                    _ => io.event(Event::Announce(NOT_NOW.into())),
                },
                // (Once the countdown is on, its track and its start are told.)
                Command::Unready => match &mut matchmade {
                    Some(m) if m.countdown.is_none() => {
                        want_again = false;
                        if let Some(host) = &host {
                            if m.unready(me) {
                                tell_next(host, m, &present(host, me), &io).await;
                            }
                        } else if let Some(connection) = &host_connection {
                            send_reliably(connection, &Message::Unready).await?;
                        }
                    }
                    _ => io.event(Event::Announce(NOT_NOW.into())),
                },
                Command::Vote(track) => match &mut matchmade {
                    Some(m) if m.countdown.is_none() && track < race::RACING_TRACKS => {
                        my_vote = Some(track);
                        if let Some(host) = &host {
                            if m.vote(me, track) {
                                tell_next(host, m, &present(host, me), &io).await;
                            }
                        } else if let Some(connection) = &host_connection {
                            send_reliably(connection, &Message::Vote { track }).await?;
                        }
                    }
                    _ => io.event(Event::Announce(NOT_NOW.into())),
                },
                Command::Checksum { tick, hash } => if running {
                    let message = Message::Checksum { epoch, tick, hash };
                    for link in links.values() {
                        // On a stream of its own, which the loop does not wait for.
                        let connection = link.connection.clone();
                        let message = message.clone();
                        n0_future::task::spawn(async move {
                            let _ = send_reliably(&connection, &message).await;
                        });
                    }
                },
            },
            Some((from, heard)) = heard.recv() => match heard {
                Heard::Message(message) => match message {
                    // A player that took us for the host: it was right, or will be (we may not
                    // have found out that the host left yet). Kept for then. (Not the host's own:
                        // it is no player of ours, unless it handed the lobby over, and joins the
                        // one it handed it to.)
                    message @ (Message::Hello { .. } | Message::Nick { .. } | Message::Nat { .. } | Message::Again | Message::Unready | Message::Vote { .. }) if host.is_none() => {
                        if (from != host_id || heirs.handed_over) && heirs.heard.len() < 64 {
                            heirs.heard.push((from, message));
                        }
                    }
                    Message::Hello { build: theirs_build, .. } if theirs_build != build => {
                        if let Some(host) = &mut host
                            && let Some(guest) = host.guests.iter().find(|g| g.id == from)
                        {
                            let reject = Message::Reject { host: build, yours: theirs_build };
                            let _ = send_reliably(&guest.connection, &reject).await;
                            host.guests.retain(|g| g.id != from);
                            let text = format!(
                                "{} was turned away: it plays sim version {theirs_build}, ours is {build}",
                                from.fmt_short()
                            );
                            io.event(Event::Announce(text));
                        }
                    }
                    Message::Reject { host: theirs, yours } if from == host_id => {
                        return Err(format!(
                            "the host plays another version of the sim ({theirs}, yours is {yours}): you both need the same build"
                        ).into());
                    }
                    // (An answer to a Hello before the latest is of no use any more.)
                    Message::NoRoom { seq, free, stays } => if from == host_id && host.is_none() {
                        match stays {
                            None => return Err(crate::no_room(free.into()).into()),
                            Some((watching, had)) => if seq + 1 == hellos {
                                (spectator, extras) = (watching, had);
                                io.event(Event::NoRoom { free: free.into(), spectator });
                            },
                        }
                    }
                    Message::Hello { character: theirs, extras: theirs_extras, seq, nick: theirs_nick, spectator: watches, .. } => {
                        let others = host.as_ref().map_or(0, |h| h.taken_but(Some(from)));
                        if let Some(host) = &mut host
                            && let Some(guest) = host.guests.iter_mut().find(|g| g.id == from)
                            && guest.hello.is_none_or(|(have, _)| seq > have)
                        {
                            let mut watches = watches;
                            let mut theirs_extras: Vec<u8> = theirs_extras
                                .into_iter()
                                .take(MAX_PLAYERS - 1)
                                .map(|c| if c < crate::CHARACTERS { c } else { 0 })
                                .collect();
                            // While characters are fixed, a guest drives on with the one it has,
                            // and its extras stay as they were, as many too. (The first Hello
                            // sets them, and the one that ends its watching.)
                            let fixed = host.locked && guest.hello.is_some();
                            if fixed && !guest.spectator {
                                theirs_extras = guest.extras.clone();
                            }
                            let (had, wants) = (guest.takes(), if watches { 0 } else { 1 + theirs_extras.len() });
                            if matchmade.is_none() && let Err(free) = room_for(host.slots, others, had, wants) {
                                let free = free as u8;
                                if guest.hello.is_none() {
                                    let turned = Message::NoRoom { seq, free, stays: None };
                                    let _ = send_reliably(&guest.connection, &turned).await;
                                    host.guests.retain(|g| g.id != from);
                                    let who = name_of(from, &clean_nick(&theirs_nick));
                                    io.event(Event::Announce(format!("{who} was turned away: not enough free slots")));
                                    continue;
                                }
                                // (A spectator's extras wait with it.)
                                watches = guest.spectator;
                                if !watches {
                                    theirs_extras = guest.extras.clone();
                                }
                                let stays = Message::NoRoom { seq, free, stays: Some((watches, theirs_extras.clone())) };
                                let _ = send_reliably(&guest.connection, &stays).await;
                            }
                            let theirs = match guest.hello {
                                Some((_, had)) if fixed => had,
                                _ => theirs,
                            };
                            let theirs = if theirs < crate::CHARACTERS { theirs } else { 0 };
                            guest.hello = Some((seq, theirs));
                            // (A match's players drive: a spectator would leave a place empty.)
                            let watches = watches && matchmade.is_none();
                            guest.spectator = watches;
                            // (A spectator has no extras.)
                            guest.extras = if watches { Vec::new() } else { theirs_extras };
                            if seq >= guest.nick.0 {
                                guest.nick = (seq, clean_nick(&theirs_nick));
                            }
                            tell_lobby(me, character, &nick, host, &io).await;
                            // (Someone let in between races learns when the next is; the votes may
                            // count one more now.)
                            if let Some(m) = &mut matchmade {
                                tell_next(host, m, &present(host, me), &io).await;
                            }
                        }
                    }
                    // (One who toggles too fast is not heard.)
                    Message::Again => if let Some(host) = &mut host
                        && let Some(m) = &mut matchmade
                        && host.guests.iter().any(|g| g.id == from)
                        && host.readiers
                            .entry(from)
                            .or_insert_with(|| RateLimit::ready_for_host(Instant::now()))
                            .allow(Instant::now())
                        && m.ready(from)
                    {
                        tell_next(host, m, &present(host, me), &io).await;
                    },
                    Message::Unready => if let Some(host) = &mut host
                        && let Some(m) = &mut matchmade
                        && m.countdown.is_none()
                        && host.guests.iter().any(|g| g.id == from)
                        && host.readiers
                            .entry(from)
                            .or_insert_with(|| RateLimit::ready_for_host(Instant::now()))
                            .allow(Instant::now())
                        && m.unready(from)
                    {
                        tell_next(host, m, &present(host, me), &io).await;
                    },
                    // (One during a race counts for the wait after it.)
                    Message::Vote { track } => if let Some(host) = &host
                        && let Some(m) = &mut matchmade
                        && m.countdown.is_none()
                        && host.guests.iter().any(|g| g.id == from)
                        && m.vote(from, track)
                    {
                        tell_next(host, m, &present(host, me), &io).await;
                    },
                    Message::Next { track, rolled, seed, ms, votes, ready } => if from == host_id
                        && host.is_none()
                        && let Some(m) = &mut matchmade
                    {
                        let left = Duration::from_millis(u64::from(ms));
                        (m.track, m.rolled, m.rules.seed) = (track, rolled, seed);
                        m.next = Some(Instant::now() + left);
                        let ready = ready.iter().filter_map(|id| EndpointId::from_bytes(id).ok()).collect();
                        io.event(Event::Next { track, left, votes, ready });
                    },
                    Message::Nat { hard } => if let Some(host) = &mut host
                        && let Some(guest) = host.guests.iter_mut().find(|g| g.id == from)
                    {
                        guest.hard = hard;
                    },
                    // (It may beat the Hello: the guest is in the lobby once that comes.)
                    Message::Nick { seq, nick: theirs } => if let Some(host) = &mut host
                        && let Some(guest) = host.guests.iter_mut().find(|g| g.id == from)
                        && seq > guest.nick.0
                    {
                        guest.nick = (seq, clean_nick(&theirs));
                        tell_lobby(me, character, &nick, host, &io).await;
                    },
                    // The host hands the lobby over: the player it names hosts when the host
                    // closes (see `Heirs`).
                    Message::Handoff { to } if from == host_id && host.is_none() => {
                        if let Ok(to) = EndpointId::from_bytes(&to) {
                            heirs.order.retain(|id| *id != to);
                            heirs.order.insert(0, to);
                            heirs.handed_over = true;
                            if to == me && let Some(connection) = &host_connection {
                                let _ = send_reliably(connection, &Message::HandoffAck).await;
                            }
                        }
                    }
                    // The guest is ready: the listing goes to it, the others are told, and we
                    // become a guest of it as everyone else.
                    Message::HandoffAck if host.as_ref().and_then(|h| h.handoff.as_ref()).is_some_and(|h| h.to == from) => {
                        let mut old = host.take().expect("checked");
                        let name = old.guests.iter().find(|g| g.id == from).map(|g| g.nick.1.clone())
                            .filter(|n| !n.is_empty())
                            .unwrap_or_else(|| from.fmt_short().to_string());
                        if let Some(publisher) = old.publisher.take() {
                            // (If it does not work, the listing goes with the publisher, and the
                            // new host lists the lobby afresh.)
                            let _ = timeout(HANDOFF_REALM, publisher.transfer(from)).await;
                        }
                        let still_here = |g: &&Guest| !old.gone.contains(&g.id);
                        let others = old.guests.iter().filter(still_here).filter(|g| g.id != from);
                        for guest in others.clone() {
                            let _ = send_delivered(&guest.connection, &Message::Handoff { to: *from.as_bytes() }).await;
                        }
                        heirs.order = std::iter::once(from)
                            .chain(others.filter(|g| !g.spectator && g.hello.is_some()).map(|g| g.id))
                            .chain(std::iter::once(me))
                            .collect();
                        for guest in &old.guests {
                            guest.connection.close(0u32.into(), b"handed over");
                        }
                        heirs.public = old.public.take();
                        heirs.dead.clear();
                        heirs.heard.clear();
                        heirs.handed_over = true;
                        heirs.searching = true;
                        // Nothing of a race before is kept, as when a guest takes over.
                        host_id = from;
                        links.clear();
                        plan = None;
                        departed.clear();
                        (running, game_ready, ready_sent) = (false, false, false);
                        if matchmade.is_none() {
                            io.event(Event::Announce(format!("{name} is now the lobby host")));
                        }
                    }
                    Message::Lobby { players, watching, public, locked, bots, slots } if from == host_id && host.is_none() => {
                        let players: Vec<Player> = players
                            .iter()
                            .map(|(bytes, character, nick, extras)| {
                                EndpointId::from_bytes(bytes).map(|id| Player {
                                    id,
                                    character: *character,
                                    nick: clean_nick(nick),
                                    extras: extras.clone(),
                                })
                            })
                            .collect::<Result<_, _>>()?;
                        let spectators: Vec<Player> = watching
                            .iter()
                            .map(|(bytes, nick)| {
                                EndpointId::from_bytes(bytes).map(|id| Player {
                                    id,
                                    character: 0,
                                    nick: clean_nick(nick),
                                    extras: Vec::new(),
                                })
                            })
                            .collect::<Result<_, _>>()?;
                        let you = players.iter().position(|p| p.id == me);
                        // (Whoever the host let in may come to us too, should we host.)
                        if let Some(m) = &mut matchmade {
                            for p in &players {
                                m.admit(p.id);
                            }
                        }
                        // The lobby is in the hands of a host that is there: what we kept of the
                        // ones before it, and what players told us in its place, is over.
                        heirs.order = players.iter().map(|p| p.id).collect();
                        heirs.nicks = players.iter().map(|p| (p.id, p.nick.clone())).collect();
                        heirs.public = public.and_then(|(realm, name, track)| {
                            Some(Public { realm: EndpointId::from_bytes(&realm).ok()?, name, track })
                        });
                        let slots = crate::Slots::new(slots);
                        heirs.slots = slots;
                        heirs.dead.clear();
                        heirs.heard.clear();
                        heirs.handed_over = false;
                        io.event(Event::Lobby { players, spectators, you, locked, bots, slots });
                    }
                    Message::Start { epoch: new, slot, characters, track, hash, rules, retail, roster, hard, bots }
                        if from == host_id && host.is_none() =>
                    {
                        let roster: Vec<EndpointId> = roster
                            .iter()
                            .map(EndpointId::from_bytes)
                            .collect::<Result<_, _>>()?;
                        let slot = slot as usize;
                        let bots = (bots as usize).min(characters.len().saturating_sub(1));
                        if let Some(m) = &mut matchmade {
                            m.starts();
                            (m.track, m.rules) = (track, rules);
                        }
                        want_again = false;
                        my_vote = None;
                        epoch = new;
                        race_on = true;
                        departed.clear();
                        let new_plan = Plan { roster: roster.clone(), players: characters.len(), bots };
                        // The players that were in the race before this one are linked already.
                        links.retain(|id, _| roster.contains(id));
                        start_over(&mut links, epoch, &new_plan, me);
                        (running, game_ready, ready_sent) = (false, false, false);
                        dial_links(&endpoint, &roster, &hard, &links, &dialed_tx);
                        let locals = new_plan.locals_of(me);
                        plan = Some(new_plan);
                        io.event(Event::Started { slot, locals, characters, players: roster, track, hash, rules, bots, retail });
                    }
                    Message::Announce { text } => {
                        if from == host_id && host.is_none() {
                            io.event(Event::Announce(text));
                        }
                    }
                    Message::Standings(standings) => {
                        if from == host_id && host.is_none() {
                            io.event(Event::Standings(standings));
                        }
                    }
                    Message::Countdown(countdown) => {
                        if from == host_id && host.is_none() {
                            io.event(Event::Countdown(countdown));
                        }
                    }
                    // Only a guest of the lobby speaks, and the host says who it was.
                    // (One who talks too fast is not heard.)
                    Message::Say { text } => if let Some(host) = &mut host
                        && host.guests.iter().any(|g| g.id == from)
                        && host.talkers
                            .entry(from)
                            .or_insert_with(|| RateLimit::chat_for_host(Instant::now()))
                            .allow(Instant::now())
                    {
                        let text = clean_chat(&text);
                        if !text.is_empty() {
                            let chat = Message::Chat { from: *from.as_bytes(), text: text.clone() };
                            for guest in &host.guests {
                                let _ = send_reliably(&guest.connection, &chat).await;
                            }
                            io.event(Event::Chat { from, text });
                        }
                    },
                    Message::Chat { from: speaker, text } => {
                        if from == host_id
                            && host.is_none()
                            && let Ok(speaker) = EndpointId::from_bytes(&speaker)
                        {
                            let text = clean_chat(&text);
                            if !text.is_empty() {
                                io.event(Event::Chat { from: speaker, text });
                            }
                        }
                    }
                    Message::Ready => {
                        if let Some(host) = &mut host && plan.is_some() {
                            host.ready_from.insert(from);
                        }
                    }
                    Message::Go => if from == host_id && !running {
                        running = true;
                        io.event(Event::Go);
                    },
                    Message::Inputs(inputs) => {
                        if inputs.epoch != epoch {
                            // The tail of the race before.
                        } else if let (Some(plan), Some(link)) = (&plan, links.get_mut(&from)) {
                            link.peer_has = link.peer_has.max(inputs.ack);
                            for ((_, has), &ack) in link.extra_senders.iter_mut().zip(&inputs.acks) {
                                *has = (*has).max(ack);
                            }
                            let before = link.receiver.next();
                            link.receiver.accept(&inputs).map_err(|gap| {
                                format!("lost pads of player {}: {gap:?}", plan.slot_of(from).unwrap_or(0))
                            })?;
                            let after = link.receiver.next();
                            if after > before {
                                link.advanced = Instant::now();
                                let pads = (before..after)
                                    .map(|t| link.receiver.get(t).expect("just accepted"))
                                    .collect();
                                link.receiver.forget(after);
                                if let Some(slot) = plan.slot_of(from) {
                                    io.event(Event::Pads { slot, first: before, pads });
                                }
                            }
                            // (A spectator makes no pads, so its clock says nothing.)
                            if let Some(slot) = plan.slot_of(from).filter(|_| !plan.is_spectator(from)) {
                                let ours = link.sender.tick() as i32 - link.receiver.next() as i32;
                                io.event(Event::Lead { slot, ahead: (ours - inputs.lead) as f32 / 2.0 });
                            }
                        }
                    }
                    // The pads of an extra player of a peer's (or a bot of the host's).
                    Message::Extra { epoch: sent, stream, first, pads } => {
                        if sent == epoch
                            && let (Some(plan), Some(link)) = (&plan, links.get_mut(&from))
                            && let Some(slot) = plan.extra_slot(from, stream as usize)
                            && let Some(receiver) = link.extra_receivers.get_mut(stream as usize)
                        {
                            let before = receiver.next();
                            receiver.accept_pads(first, &pads).map_err(|gap| {
                                format!("lost pads of player {slot} (an extra of {from}): {gap:?}")
                            })?;
                            let after = receiver.next();
                            if after > before {
                                let pads = (before..after)
                                    .map(|t| receiver.get(t).expect("just accepted"))
                                    .collect();
                                receiver.forget(after);
                                io.event(Event::Pads { slot, first: before, pads });
                            }
                        }
                    }
                    Message::Checksum { epoch: sent, tick, hash } => {
                        let slot = plan.as_ref().and_then(|plan| plan.slot_of(from));
                        let linked = links.contains_key(&from);
                        match slot {
                            Some(slot) if sent == epoch && linked => {
                                io.event(Event::Checksum { slot, tick, hash });
                            }
                            _ => io.event(Event::ChecksumDropped {
                                from,
                                tick,
                                sent,
                                epoch,
                                planned: slot.is_some(),
                                linked,
                            }),
                        }
                    }
                    // A guest asks for a track the host chose.
                    Message::Want { track, hash } => if let Some(host) = &mut host
                        && let Some(guest) = host.guests.iter().find(|g| g.id == from)
                    {
                        let transfer = (from, track, hash);
                        let reply = match provided.get(&(track, hash)) {
                            Some(bytes) if bytes.len() <= MAX_BLOB => {
                                match host.transfers.begin(transfer) {
                                    Verdict::Send => Some(Message::Blob { track, hash, bytes: bytes.to_vec() }),
                                    Verdict::Duplicate => None,
                                    Verdict::Busy => Some(Message::NoBlob { track, hash }),
                                }
                            }
                            _ => Some(Message::NoBlob { track, hash }),
                        };
                        if let Some(reply) = reply {
                            // On a stream of its own, which the loop does not wait for: the
                            // guest takes its time to read it.
                            let connection = guest.connection.clone();
                            let sent_tx = sent_tx.clone();
                            n0_future::task::spawn(async move {
                                let _ = send_reliably(&connection, &reply).await;
                                let _ = sent_tx.send(transfer);
                            });
                        }
                    },
                    // Only what we asked for, and only from the host.
                    Message::Blob { track, hash, bytes } => {
                        if from == host_id && fetching.remove(&(track, hash)) {
                            io.event(Event::Blob { track, hash, bytes });
                        }
                    }
                    Message::NoBlob { track, hash } => {
                        if from == host_id && fetching.remove(&(track, hash)) {
                            io.event(Event::BlobMissing { track, hash });
                        }
                    }
                    Message::Gone { epoch: sent, slot } => {
                        if sent == epoch && from == host_id && host.is_none() {
                            io.event(Event::Gone { slot: slot as usize });
                        }
                    }
                    Message::Have { epoch: sent, slot, first, pads } => {
                        if sent == epoch
                            && let Some(host) = &mut host
                            && let Some(from_slot) = plan.as_ref().and_then(|plan| plan.slot_of(from))
                            && let Some(d) = host.departures.get_mut(&(slot as usize))
                        {
                            d.heard(from_slot, first, pads);
                        }
                    }
                    Message::Left { epoch: sent, slot, first, pads } => {
                        if sent == epoch
                            && from == host_id
                            && host.is_none()
                            && let Some(plan) = &plan
                            && let Some(&id) = plan.roster.get(slot as usize)
                        {
                            departed.insert(id);
                            io.event(Event::Left { slot: slot as usize, first, pads });
                        }
                    }
                    Message::Snapshot { .. }
                    | Message::Reject { .. }
                    | Message::Start { .. }
                    | Message::Handoff { .. }
                    | Message::HandoffAck
                    | Message::Lobby { .. } => {}
                    Message::Stop { epoch: stopped } => {
                        if stopped == epoch && from == host_id && host.is_none() {
                            io.event(Event::Stopped);
                        }
                    }
                    Message::Pause { epoch: sent, at } => {
                        if sent == epoch && from == host_id && host.is_none() {
                            io.event(Event::Paused(at));
                        }
                    }
                    // (`listen` takes these.)
                    Message::Ping { .. } | Message::Pong { .. } => {}
                },
                Heard::Ping { rtt, relay } => {
                    pings.insert(from, rtt);
                    io.event(Event::Rtt { id: from, rtt, relay });
                }
                Heard::Closed { id: closed, code } => {
                    // The old connection of a player that came back: the new one is in `guests`.
                    let stale = host
                        .iter()
                        .flat_map(|h| &h.guests)
                        .any(|g| g.id == from && g.connection.stable_id() != closed);
                    if !stale {
                        io.event(Event::PeerLeft(from));
                        pings.remove(&from);
                    }
                    // A link goes with its own connection, or with the player's lobby one.
                    let lobby_closed = host_connection.as_ref().is_some_and(|c| c.stable_id() == closed)
                        || host.iter().flat_map(|h| &h.guests).any(|g| g.connection.stable_id() == closed);
                    if lobby_closed || links.get(&from).is_some_and(|l| l.connection.stable_id() == closed) {
                        links.remove(&from);
                    }
                    unclaimed.retain(|c| c.stable_id() != closed);
                    // A guest whose host is gone has no lobby, nor a race: the host runs both.
                    if from == host_id
                        && host.is_none()
                        && host_connection.as_ref().is_some_and(|c| c.stable_id() == closed)
                    {
                        if code == Some(KICKED) {
                            return Err("the host removed you: nothing came from you for too long. \
                                 You can join the lobby again, but not this race".into());
                        }
                        // A race has the host to settle the pads of whoever leaves it: it cannot
                        // go on without one (yet), so it is stopped, as if the host had.
                        // The lobby after it goes on with the next player in the order it was
                        // told in.
                        // (A match's host is a player as any other: it is named as one.)
                        let gone = heirs.nicks.get(&from).map_or_else(|| from.fmt_short().to_string(), |n| name_of(from, n));
                        if race_on {
                            race_on = false;
                            running = false;
                            departed.clear();
                            io.event(Event::Stopped);
                            let text = match matchmade {
                                Some(_) => format!("{gone} left: the race can't go on without them"),
                                None => "The host left the race".into(),
                            };
                            io.event(Event::Announce(text));
                        } else if matchmade.is_some() {
                            if !heirs.handed_over {
                                io.event(Event::Announce(format!("{gone} left")));
                            }
                        } else if heirs.handed_over {
                            // (The player it went to has its own word for it: `Event::Promoted`.)
                            if let Some(&to) = heirs.order.first() && to != me {
                                let name = heirs.nicks.get(&to).filter(|n| !n.is_empty()).cloned()
                                    .unwrap_or_else(|| to.fmt_short().to_string());
                                io.event(Event::Announce(format!("{name} is now the lobby host")));
                            }
                        } else {
                            io.event(Event::Announce("The host left the lobby".into()));
                        }
                        host_connection = None;
                        fetching.clear();
                        heirs.dead.insert(from);
                        heirs.searching = true;
                    }
                    if let Some(host) = &mut host {
                        if host.handoff.as_ref().is_some_and(|h| h.to == from) {
                            host.handoff = None;
                            io.event(Event::Announce("The player left: you are still the host".into()));
                        }
                        // A player of the race that is on stays in the roster, which the race
                        // is made of, until the next one.
                        let in_race = host.racing && plan.as_ref().is_some_and(|p| p.slot_of(from).is_some());
                        if in_race {
                            if !stale {
                                host.gone.insert(from);
                            }
                            if let Some(plan) = &plan
                                && let Some(main) = plan.slot_of(from)
                                && departed.insert(from)
                            {
                                // Nobody is waited for twice, and whoever is gone is not waited for.
                                for d in host.departures.values_mut() {
                                    d.waiting.remove(&main);
                                }
                                // Each of its slots (extras too) is settled on its own. Whoever
                                // is waited for answers for the slots it holds, once as itself:
                                // the first of its own (the host speaks for its bots).
                                let waiting: HashSet<usize> = (0..plan.roster.len())
                                    .filter(|&s| plan.is_main(s) && !plan.is_bot(s) && !departed.contains(&plan.roster[s]))
                                    .collect();
                                let slots: Vec<usize> = if main >= plan.players { vec![main] } else { plan.slots_of(from).collect() };
                                for slot in slots {
                                    host.departures.insert(slot, Departure { waiting: waiting.clone(), first: 0, pads: Vec::new() });
                                    let gone = Message::Gone { epoch, slot: slot as u8 };
                                    for guest in &host.guests {
                                        if plan.slot_of(guest.id).is_some() && !departed.contains(&guest.id) {
                                            let _ = send_reliably(&guest.connection, &gone).await;
                                        }
                                    }
                                    io.event(Event::Gone { slot });
                                }
                            }
                        } else if !stale {
                            let had = host.guests.len();
                            host.guests.retain(|g| g.id != from);
                            if host.guests.len() != had {
                                tell_lobby(me, character, &nick, host, &io).await;
                            }
                        }
                    }
                }
            },
            _ = ping_timer.tick() => {
                // (One per player: the round trips are kept by player.)
                let connections = one_per_peer(
                    links.values().map(|l| &l.connection),
                    host.iter()
                        .flat_map(|h| &h.guests)
                        .map(|g| &g.connection)
                        .chain(&host_connection)
                        .chain(&unclaimed),
                );
                for connection in connections {
                    send_datagram(connection, &Message::Ping { stamp: stamp() });
                }
            }
            _ = timer.tick() => if running {
                for link in links.values_mut() {
                    link.send();
                }
                if let Some(host) = &mut host
                    && host.racing
                    && !paused
                    && let Some(limit) = match matchmade {
                        Some(_) => Some(Duration::from_secs(KICK_AFTER_DEFAULT.into())),
                        None => kick_after(),
                    }
                {
                    let own = links.values().next().map(|link| link.sender.tick());
                    let heard: Vec<(EndpointId, Tick, Instant)> = links
                        .iter()
                        .filter(|(id, _)| !departed.contains(*id))
                        .filter(|(id, _)| plan.as_ref().is_none_or(|plan| !plan.is_spectator(**id)))
                        .map(|(&id, link)| (id, link.receiver.next(), link.advanced))
                        .collect();
                    let silent = own.map_or_else(Vec::new, |own| stalled(own, &heard, Instant::now(), limit));
                    for id in silent {
                        // Closing the connection is what a player leaving does: the rest follows
                        // from `Heard::Closed`. (The link goes now, or the next tick would do this
                        // again.)
                        links.remove(&id);
                        let Some(guest) = host.guests.iter().find(|g| g.id == id) else { continue };
                        guest.connection.close(KICKED.into(), b"no pads");
                        let who = if guest.nick.1.is_empty() {
                            id.fmt_short().to_string()
                        } else {
                            guest.nick.1.clone()
                        };
                        let text = format!(
                            "{who} was removed from the race: nothing came from them for {} seconds",
                            limit.as_secs()
                        );
                        for other in host.guests.iter().filter(|g| g.id != id) {
                            let _ = send_reliably(&other.connection, &Message::Announce { text: text.clone() }).await;
                        }
                        io.event(Event::Announce(text));
                    }
                }
            },
        }

        // A guest whose host is gone: the next player of the order hosts, and the others go to it.
        // (TODO: two hosts, should a guest lose its way to an heir that is up and the rest not;
        // the one later in the order should step down for the earlier when it hears of it.)
        if heirs.searching && host.is_none() {
            heirs.searching = false;
            match heirs.next_host() {
                None => return Err("the host closed the lobby".into()),
                Some(id) if id == me => {
                    let mut state = HostState {
                        extras: extras.clone(),
                        public: heirs.public.clone(),
                        slots: heirs.slots,
                        shown_bots: matchmade.as_ref().map(Matchmade::shown_bots).unwrap_or_default(),
                        ..HostState::default()
                    };
                    // The players that dialed us before this are the guests, once they say who
                    // they are (what they said is below).
                    for connection in std::mem::take(&mut unclaimed) {
                        if connection.alpn() == MESH_ALPN {
                            unclaimed.push(connection);
                            continue;
                        }
                        let id = connection.remote_id();
                        if id == me || state.guests.iter().any(|g| g.id == id) {
                            continue;
                        }
                        io.event(Event::PeerJoined(id));
                        state.guests.push(Guest {
                            id,
                            connection,
                            hello: None,
                            extras: Vec::new(),
                            nick: (0, String::new()),
                            spectator: false,
                            hard: false,
                        });
                    }
                    in_match_order(&mut state, &matchmade);
                    if let Some(m) = &mut matchmade {
                        if want_again {
                            m.ready(me);
                        }
                        if let Some(track) = my_vote {
                            m.vote(me, track);
                        }
                    }
                    if let Some(public) = &state.public {
                        // (A lobby that was handed over has its listing waiting for us.)
                        let mut publisher = if heirs.handed_over {
                            Publisher::claiming(&endpoint, public.realm, io.events.clone())
                        } else {
                            Publisher::start(&endpoint, public.realm, io.events.clone())
                        };
                        publisher.set(Some(public.clone()));
                        state.publisher = Some(publisher);
                    }
                    // Nothing of the race before is carried over: the next start is a new one.
                    host_connection = None;
                    host_id = me;
                    links.clear();
                    plan = None;
                    departed.clear();
                    epoch += 1;
                    (running, game_ready, ready_sent) = (false, false, false);
                    heirs.dialing = None;
                    heirs.handed_over = false;
                    // (As with `Event::Open`: a match's host is no one's business.)
                    if matchmade.is_none() {
                        io.event(Event::Promoted {
                            ticket: Ticket::of(&endpoint.addr()),
                            public: state.public.clone(),
                        });
                    }
                    tell_lobby(me, character, &nick, &state, &io).await;
                    refresh_listing(&state, build);
                    host = Some(state);
                    for (from, message) in std::mem::take(&mut heirs.heard) {
                        let _ = heard_tx.send((from, Heard::Message(message)));
                    }
                }
                Some(id) => {
                    heirs.dialing = Some(id);
                    let (endpoint, reached) = (endpoint.clone(), reached_tx.clone());
                    n0_future::task::spawn(async move {
                        // A failed try is not the heir being gone: its address may not be found
                        // yet (as in `dial`), so it is tried again until the time is up.
                        let deadline = Instant::now() + HEIR_DIAL_TIMEOUT;
                        let mut connection = None;
                        while Instant::now() < deadline {
                            let connect = endpoint.connect(EndpointAddr::new(id), &ALPN);
                            match timeout(
                                deadline.saturating_duration_since(Instant::now()),
                                connect,
                            )
                            .await
                            {
                                Ok(Ok(c)) => {
                                    connection = Some(c);
                                    break;
                                }
                                Ok(Err(_)) => sleep(Duration::from_millis(500)).await,
                                Err(_) => break,
                            }
                        }
                        let _ = reached.send((id, connection));
                    });
                }
            }
        }

        // The host: once everyone said what it holds of a player's pads that left, they all get
        // the same.
        if let Some(host) = &mut host
            && let Some(plan) = &plan
        {
            let settled: Vec<usize> = host
                .departures
                .iter()
                .filter(|(_, d)| d.waiting.is_empty())
                .map(|(&slot, _)| slot)
                .collect();
            for slot in settled {
                let Some(d) = host.departures.remove(&slot) else {
                    continue;
                };
                let left = Message::Left {
                    epoch,
                    slot: slot as u8,
                    first: d.first,
                    pads: d.pads.clone(),
                };
                for guest in &host.guests {
                    if plan.slot_of(guest.id).is_some() && !departed.contains(&guest.id) {
                        let _ = send_reliably(&guest.connection, &left).await;
                    }
                }
                io.event(Event::Left {
                    slot,
                    first: d.first,
                    pads: d.pads,
                });
            }
        }

        // A match's host keeps the matchmaker told how its lobby stands, for it to send players
        // into its free places once the match's own players are in (MATCHMAKING.md, backfill).
        // During a race too: who comes waits in the lobby for the next (`RACE_IN_PROGRESS`), or
        // races this one if it is in before the countdown ends. Not while a race is being
        // started (its roster is being made) or the lobby handed over. Not hosting ends it.
        match (&host, &matchmade) {
            (Some(host), Some(m)) => {
                let registration = registration.get_or_insert_with(|| register(&endpoint, m.server, m.lobby));
                let here: Vec<&Guest> = host
                    .guests
                    .iter()
                    .filter(|g| g.hello.is_some() && !host.gone.contains(&g.id))
                    .collect();
                let karts = 1 + host.extras.len() + here.iter().map(|g| 1 + g.extras.len()).sum::<usize>();
                let takes = m.gathered(1 + here.len(), Instant::now())
                    && host.start_wanted.is_none()
                    && host.handoff.is_none();
                let open = if takes { MAX_PLAYERS.saturating_sub(karts) as u8 } else { 0 };
                let players: Vec<(EndpointId, String)> = std::iter::once((me, nick.clone()))
                    .chain(here.iter().map(|g| (g.id, g.nick.1.clone())))
                    .collect();
                let state = (open, players);
                if told_open.as_ref() != Some(&state) {
                    let relay = endpoint.addr().relay_urls().next().map(|r| r.to_string());
                    let players = listed(&state.1, relay);
                    let _ = registration.tell.send(score::matching::ToServer::Open { open, players });
                    told_open = Some(state);
                }
            }
            _ => {
                registration = None;
                told_open = None;
            }
        }

        // A match's race is counted down at `Matchmade::next`, which everyone ready brings on
        // (once the match's players are in: `Matchmade::gathered`). When the count is up it
        // starts with whoever is there.
        if let Some(host) = &mut host
            && let Some(m) = &mut matchmade
            && !host.racing
            && host.start_wanted.is_none()
            && host.handoff.is_none()
        {
            let now = Instant::now();
            let present = present(host, me);
            let mut count_to: Option<Instant> = None;
            match m.countdown {
                None => {
                    // (Alone, a match goes on: bots fill its races, and the queue its places.)
                    let waits = m.wait_next(now);
                    let hurried = m.hurry(&present, now);
                    if hurried {
                        announce(host, &io, "Everyone is ready".into()).await;
                    }
                    if let Some(next) = m.next
                        && now + Duration::from_secs(COUNTDOWN_SECONDS) >= next
                    {
                        count_to = Some(next);
                    } else if waits || hurried {
                        tell_next(host, m, &present, &io).await;
                    }
                }
                Some(at) if now >= at => {
                    m.starts();
                    want_again = false;
                    my_vote = None;
                    host.start_wanted = Some((m.track, 0, m.rules, RetailBots::default()));
                }
                Some(_) => {}
            }
            if let Some(at) = count_to {
                // (The votes close: the track told now is the one raced.)
                tell_next(host, m, &present, &io).await;
                m.countdown = Some(at);
                let ms = at.saturating_duration_since(now).as_millis().min(u128::from(u32::MAX)) as u32;
                count_down(host, &io, Some(Countdown { track: m.track, ms, restart: false })).await;
            }
        }

        // The host starts the race once every guest has said what it drives.
        if let Some(host) = &mut host
            && let Some((track, hash, rules, mut retail)) = host
                .start_wanted
                .take_if(|_| host.guests.iter().all(|g| g.hello.is_some()))
        {
            // A race after another is a new one, with the players who are here now.
            host.guests.retain(|g| !host.gone.contains(&g.id));
            host.gone.clear();
            if plan.is_some() {
                epoch += 1;
            }
            departed.clear();
            host.departures.clear();
            // The players take the slots after ours, in the order they joined, then the extra
            // players of ours and of theirs in the same order, then our bots fill the race up
            // (they are ours, with our id), and the spectators take the slots after.
            let racers: Vec<&Guest> = host.guests.iter().filter(|g| !g.spectator).collect();
            let watchers: Vec<&Guest> = host.guests.iter().filter(|g| g.spectator).collect();
            // The extras take what room the players leave, ours first, then the guests' in the
            // order they joined. (There is room for all but in a match: `HostState::taken`.)
            let alone = host.guests.is_empty() && matchmade.is_none();
            let most = if alone { MAX_KARTS_ALONE } else { host.slots.get() };
            let mut room = most.saturating_sub(1 + racers.len());
            let mut fit = |extras: &[u8]| {
                let take = extras.len().min(room);
                room -= take;
                extras[..take].to_vec()
            };
            let own_extras = fit(&host.extras);
            let guest_extras: Vec<Vec<u8>> = racers.iter().map(|g| fit(&g.extras)).collect();
            if let Some(m) = &matchmade {
                let taken: Vec<u8> = std::iter::once(character)
                    .chain(racers.iter().filter_map(|g| g.hello.map(|(_, c)| c)))
                    .chain(own_extras.iter().copied())
                    .chain(guest_extras.iter().flatten().copied())
                    .collect();
                retail = m.retail_bots(&taken, room);
            }
            // A race has one kind of bot: the retail ones, if it was started with any, else ours.
            retail.characters.truncate(room);
            let brains = if retail.characters.is_empty() { room } else { 0 };
            let bot_characters: Vec<u8> = host.bots.iter().copied().take(brains).collect();
            let bots = bot_characters.len();
            let players = 1 + racers.len() + own_extras.len() + guest_extras.iter().map(Vec::len).sum::<usize>() + bots;
            let characters: Vec<u8> = std::iter::once(character)
                .chain(racers.iter().filter_map(|g| g.hello.map(|(_, c)| c)))
                .chain(own_extras.iter().copied())
                .chain(guest_extras.iter().flatten().copied())
                .chain(bot_characters)
                .collect();
            let ours = hard_nat(&endpoint);
            let roster: Vec<EndpointId> = std::iter::once(me)
                .chain(racers.iter().map(|g| g.id))
                .chain(std::iter::repeat_n(me, own_extras.len()))
                .chain(racers.iter().zip(&guest_extras).flat_map(|(g, e)| std::iter::repeat_n(g.id, e.len())))
                .chain(std::iter::repeat_n(me, bots))
                .chain(watchers.iter().map(|g| g.id))
                .collect();
            let hard: Vec<bool> = std::iter::once(ours)
                .chain(racers.iter().map(|g| g.hard))
                .chain(std::iter::repeat_n(ours, own_extras.len()))
                .chain(racers.iter().zip(&guest_extras).flat_map(|(g, e)| std::iter::repeat_n(g.hard, e.len())))
                .chain(std::iter::repeat_n(ours, bots))
                .chain(watchers.iter().map(|g| g.hard))
                .collect();
            let slots = (1..).zip(&racers).chain((players..).zip(&watchers));
            for (slot, guest) in slots {
                let start = Message::Start {
                    epoch,
                    slot: slot as u8,
                    characters: characters.clone(),
                    track,
                    hash,
                    rules,
                    retail: retail.clone(),
                    roster: roster.iter().map(|id| *id.as_bytes()).collect(),
                    hard: hard.clone(),
                    bots: bots as u8,
                };
                let _ = send_reliably(&guest.connection, &start).await;
            }
            let new_plan = Plan {
                roster: roster.clone(),
                players,
                bots,
            };
            links.retain(|id, _| roster.contains(id));
            start_over(&mut links, epoch, &new_plan, me);
            dial_links(&endpoint, &roster, &hard, &links, &dialed_tx);
            (running, game_ready, ready_sent) = (false, false, false);
            host.ready_from.clear();
            host.racing = true;
            paused = false;
            let locals = new_plan.locals_of(me);
            plan = Some(new_plan);
            io.event(Event::Started {
                slot: 0,
                locals,
                characters,
                players: roster,
                track,
                hash,
                rules,
                bots,
                retail,
            });
        }

        // Connections that the roster knows are links now.
        if let Some(plan) = &plan {
            unclaimed.retain(|connection| {
                let id = connection.remote_id();
                if connection.alpn() != MESH_ALPN || plan.slot_of(id).is_none() {
                    return true;
                }
                links
                    .entry(id)
                    .or_insert_with(|| Link::new(connection.clone(), epoch, plan.streams(me, id)));
                false
            });
        }

        // Connected to every other player, with the game ready: tell the host.
        if let Some(plan) = &plan
            && game_ready
            && !ready_sent
            && plan
                .roster
                .iter()
                .all(|&id| id == me || links.contains_key(&id) || departed.contains(&id))
        {
            ready_sent = true;
            match &host_connection {
                Some(connection) => send_reliably(connection, &Message::Ready).await?,
                None => {
                    if let Some(host) = &mut host {
                        host.ready_from.insert(me);
                    }
                }
            }
        }
        // The host: everyone is ready, so this is tick 0.
        if let Some(host) = &host
            && !running
            && let Some(plan) = &plan
            && plan
                .roster
                .iter()
                .all(|id| host.ready_from.contains(id) || departed.contains(id))
        {
            running = true;
            for link in links.values_mut() {
                link.advanced = Instant::now();
            }
            for guest in &host.guests {
                let _ = send_reliably(&guest.connection, &Message::Go).await;
            }
            io.event(Event::Go);
        }
    }
}
