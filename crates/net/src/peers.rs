//! What the session keeps of the other players: the lobby's guests, the race's roster, the
//! players that left it, and the link of pads to each player in it.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use iroh::endpoint::Connection;
use iroh::{Endpoint, EndpointId};
use n0_future::time::Instant;
use tokio::sync::mpsc::UnboundedSender;

use crate::conn::{dial, send_datagram};
use crate::realm::Publisher;
use crate::transfers::Transfers;
use crate::wire::{InputReceiver, InputSender, Message};
use crate::{Public, RateLimit, Ticket};
use crate::{Pad, Tick};

#[derive(Clone)]
pub(crate) enum Role {
    Host,
    Join(Ticket),
}

/// What only the lobby's host keeps: the guests, and what it takes to run the lobby and the
/// races started from it. A peer is a host while it has one of these; the rest of a session
/// (the connections, the race) is the same for every peer.
#[derive(Default)]
pub(crate) struct HostState {
    /// The players that joined, in the order they did.
    pub(crate) guests: Vec<Guest>,
    /// How fast each guest has been talking, and saying it is ready or not.
    pub(crate) talkers: HashMap<EndpointId, RateLimit>,
    pub(crate) readiers: HashMap<EndpointId, RateLimit>,
    /// The players of the race that left it. They are not told of in the lobby, and go from
    /// `guests` when the next race starts.
    pub(crate) gone: HashSet<EndpointId>,
    /// The track, its hash and the rules of a start that waits for the Hellos.
    pub(crate) start_wanted: Option<(u32, u64, crate::Rules, crate::RetailBots)>,
    /// The maps being sent.
    pub(crate) transfers: Transfers,
    /// Who is ready, before tick 0.
    pub(crate) ready_from: HashSet<EndpointId>,
    /// A race has been started and the game has not said it is over.
    pub(crate) racing: bool,
    /// No change of character is taken (`Session::lock_characters`).
    pub(crate) locked: bool,
    /// The bots the races are filled with, for the lobby to show (`Session::show_bots`).
    pub(crate) shown_bots: crate::LobbyBots,
    /// How many karts the races take (`Session::set_slots`).
    pub(crate) slots: crate::Slots,
    /// The players that left the race, whose pads are still being settled, by slot.
    pub(crate) departures: HashMap<usize, Departure>,
    /// The listing of the lobby in the realm, if it is public.
    pub(crate) publisher: Option<Publisher>,
    /// How it is listed (what the guests are told, for one of them to carry on with).
    pub(crate) public: Option<Public>,
    /// The lobby is being handed over to a guest that has not yet answered.
    pub(crate) handoff: Option<Handoff>,
    /// Our own extra players' characters (split screen), for the lobby to tell of.
    pub(crate) extras: Vec<u8>,
    /// The characters of the bots that fill a race up to `slots`, as many of them as
    /// it takes (`Session::set_bots`); none, to race without.
    pub(crate) bots: Vec<u8>,
}

impl HostState {
    /// The slots the players in the lobby take, split screens' extras included, without those of
    /// `but` (a guest that leaves the lobby or asks for others).
    pub(crate) fn taken_but(&self, but: Option<EndpointId>) -> usize {
        let guests = self.guests.iter().filter(|g| Some(g.id) != but && !self.gone.contains(&g.id));
        1 + self.extras.len() + guests.map(Guest::takes).sum::<usize>()
    }

    pub(crate) fn taken(&self) -> usize {
        self.taken_but(None)
    }

}

/// Whether a machine that takes `had` of the lobby's slots can take `wants`, with `others` taken
/// by the rest; if not, how many are free. Taking no more than before is always fine.
pub(crate) fn room_for(slots: crate::Slots, others: usize, had: usize, wants: usize) -> Result<(), usize> {
    if wants <= had || others + wants <= slots.get() {
        Ok(())
    } else {
        Err(slots.get().saturating_sub(others + had))
    }
}

/// A handover of the lobby that waits for the guest to say it is ready.
pub(crate) struct Handoff {
    pub(crate) to: EndpointId,
    /// When the host gives up and stays the host.
    pub(crate) until: Instant,
}

/// What a guest keeps of the lobby to carry it on if the host goes: the players in the order
/// they succeed in (the first one that is left hosts), and what the host would be keeping.
#[derive(Default)]
pub(crate) struct Heirs {
    /// The players of the lobby that can host, the host first, as the latest
    /// [`Message::Lobby`] said.
    pub(crate) order: Vec<EndpointId>,
    /// What each of them is called, as the same said (empty for none).
    pub(crate) nicks: HashMap<EndpointId, String>,
    /// How the lobby is listed, if it is.
    pub(crate) public: Option<Public>,
    /// How many karts its races take: it may have more players than the default by now.
    pub(crate) slots: crate::Slots,
    /// The hosts that are gone, as far as we have found out (the one that closed, and every heir
    /// that could not be reached or closed in turn).
    pub(crate) dead: HashSet<EndpointId>,
    /// Looking for the next host: pick one and dial it.
    pub(crate) searching: bool,
    /// The heir being dialed.
    pub(crate) dialing: Option<EndpointId>,
    /// What players that took us for the host said (they dialed us before we knew we were), for
    /// when we are.
    pub(crate) heard: Vec<(EndpointId, Message)>,
    /// The host did not leave: it handed the lobby over to the first of the order, which has
    /// the listing of the lobby waiting for it.
    pub(crate) handed_over: bool,
}

impl Heirs {
    /// The one to carry the lobby on: the first of the order that is not known to be gone.
    pub(crate) fn next_host(&self) -> Option<EndpointId> {
        self.order
            .iter()
            .copied()
            .find(|id| !self.dead.contains(id))
    }
}

/// A player in the lobby, as the host knows it.
pub(crate) struct Guest {
    pub(crate) id: EndpointId,
    pub(crate) connection: Connection,
    /// What it said it drives, and the number of the Hello that said it; none  until it comes.
    pub(crate) hello: Option<(u32, u8)>,
    /// The characters of its extra players (from its Hello).
    pub(crate) extras: Vec<u8>,
    /// What it wants to be called, and the number of the Hello or Nick that said it.
    pub(crate) nick: (u32, String),
    /// It only watches: no kart, no pads (from its Hello).
    pub(crate) spectator: bool,
    /// Its NAT is the hard kind (from its Nat).
    pub(crate) hard: bool,
}

impl Guest {
    /// The slots it takes: none before it said what it drives, or if it only watches.
    pub(crate) fn takes(&self) -> usize {
        if self.spectator || self.hello.is_none() { 0 } else { 1 + self.extras.len() }
    }
}

/// The race as agreed at the start.
pub(crate) struct Plan {
    /// The endpoint of each slot. The host is 0, and the spectators come after the players.
    /// A player with extras (split screen) has more slots, after the guests', and the host's bots
    /// are the last of the players, with the host's endpoint.
    pub(crate) roster: Vec<EndpointId>,
    /// How many of the roster race: the slots from here on are spectators.
    pub(crate) players: usize,
    /// How many of the players are the host's bots (the last of them).
    pub(crate) bots: usize,
}

impl Plan {
    /// The slot of `id`: its own (the first it has), not one of its extras' or bots'.
    pub(crate) fn slot_of(&self, id: EndpointId) -> Option<usize> {
        self.roster.iter().position(|&r| r == id)
    }

    /// The slots of the players that `id` makes pads for or drives, in the order of their
    /// streams: its own, then its extras, then (the host's) its bots.
    pub(crate) fn slots_of(&self, id: EndpointId) -> impl Iterator<Item = usize> + '_ {
        (0..self.players).filter(move |&slot| self.roster[slot] == id)
    }

    /// The slots that are `id`'s own players, extras included, but not the host's bots: the ones
    /// a game at `id` plays.
    pub(crate) fn locals_of(&self, id: EndpointId) -> Vec<usize> {
        self.slots_of(id).filter(|&slot| !self.is_bot(slot)).collect()
    }

    /// The slot of the extra stream `stream` (from 0) of `id`.
    pub(crate) fn extra_slot(&self, id: EndpointId, stream: usize) -> Option<usize> {
        self.slots_of(id).nth(stream + 1)
    }

    /// Whether `slot` is one of the host's bots: it makes no pads of its own, nor says what it
    /// holds of another's.
    pub(crate) fn is_bot(&self, slot: usize) -> bool {
        (self.players - self.bots..self.players).contains(&slot)
    }

    /// The extra streams of a link of `me` to `id`: the ones it sends and the ones it takes.
    /// Each player sends the pads of its other slots (the host's bots included) to everyone.
    pub(crate) fn streams(&self, me: EndpointId, id: EndpointId) -> (usize, usize) {
        let extras = |id| self.slots_of(id).count().saturating_sub(1);
        (extras(me), extras(id))
    }

    /// Whether `id` is in the roster as a spectator: it sends no pads, so nothing is waited for
    /// from it.
    pub(crate) fn is_spectator(&self, id: EndpointId) -> bool {
        self.slot_of(id).is_some_and(|slot| slot >= self.players)
    }

    /// Whether `slot` is the first of its endpoint's: the one that speaks for it (says what it
    /// holds of the pads of a player that left, ...).
    pub(crate) fn is_main(&self, slot: usize) -> bool {
        self.slot_of(self.roster[slot]) == Some(slot)
    }
}

/// The host's tally of a player that left the race: who has not said yet what they hold of
/// its pads, and the most anyone held.
pub(crate) struct Departure {
    /// The slots to hear from.
    pub(crate) waiting: HashSet<usize>,
    /// The first tick of `pads`, and the pads: the longest run any client has.
    pub(crate) first: Tick,
    pub(crate) pads: Vec<Pad>,
}

impl Departure {
    /// `slot` holds `pads` of the player that left, from `first`.
    pub(crate) fn heard(&mut self, slot: usize, first: Tick, pads: Vec<Pad>) {
        self.waiting.remove(&slot);
        let end = |first: Tick, pads: &[Pad]| first as usize + pads.len();
        if end(first, &pads) > end(self.first, &self.pads) {
            self.first = first;
            self.pads = pads;
        }
    }
}

/// The connection to another player in the race, and the pads that go over it.
pub(crate) struct Link {
    pub(crate) connection: Connection,
    /// Our pads, until it confirms them.
    pub(crate) sender: InputSender,
    /// Its pads, as far as they have come in.
    pub(crate) receiver: InputReceiver,
    /// The first of our ticks it has not confirmed.
    pub(crate) peer_has: Tick,
    /// The race the link is for.
    pub(crate) epoch: u32,
    /// When its pads last went further (or the link began).
    pub(crate) advanced: Instant,
    /// The pads of each of our extra streams until the peer confirms them, and the first tick of
    /// each it has not.
    pub(crate) extra_senders: Vec<(InputSender, Tick)>,
    /// The pads of each of its extra streams, as far as they have come in.
    pub(crate) extra_receivers: Vec<InputReceiver>,
}

impl Link {
    /// A link that sends the pads of `sends` extra streams of ours and takes those of `receives`
    /// of its (see [`Plan::streams`]).
    pub(crate) fn new(connection: Connection, epoch: u32, (sends, receives): (usize, usize)) -> Link {
        Link {
            epoch,
            connection,
            sender: InputSender::default(),
            receiver: InputReceiver::default(),
            peer_has: 0,
            advanced: Instant::now(),
            extra_senders: (0..sends).map(|_| (InputSender::default(), 0)).collect(),
            extra_receivers: (0..receives).map(|_| InputReceiver::default()).collect(),
        }
    }

    /// Sends the pads it lacks of ours, and of our extra streams', and what we have of its.
    pub(crate) fn send(&mut self) {
        let mut packet = self.sender.packet(self.peer_has, self.receiver.next());
        packet.epoch = self.epoch;
        packet.acks = self.extra_receivers.iter().map(InputReceiver::next).collect();
        send_datagram(&self.connection, &Message::Inputs(packet));
        for (stream, (sender, peer_has)) in self.extra_senders.iter_mut().enumerate() {
            let packet = sender.packet(*peer_has, 0);
            let message = Message::Extra {
                epoch: self.epoch,
                stream: stream as u8,
                first: packet.first,
                pads: packet.pads,
            };
            send_datagram(&self.connection, &message);
        }
    }
}

/// The players of `roster` that we dial for their links, those we are not `linked` to. Of each
/// pair one dials, whoever the host is and whichever way they came to the lobby: a player with a
/// `hard` NAT (see [`Message::Nat`]) when the other has not, as only the one that dials makes the
/// holes (iroh's client side holepunches, its server side waits), and otherwise the one with the
/// lower id. `hard` has the flag of each of the roster.
pub(crate) fn to_dial(
    me: EndpointId,
    roster: &[EndpointId],
    hard: &[bool],
    linked: impl Fn(&EndpointId) -> bool,
) -> Vec<EndpointId> {
    let hard_of = |i: usize| hard.get(i).copied().unwrap_or(false);
    let Some(mine) = roster.iter().position(|&id| id == me) else {
        return Vec::new();
    };
    roster
        .iter()
        .enumerate()
        .filter(|&(i, id)| {
            *id != me
                // (A player's extras and the host's bots have its id: it is dialed once.)
                && roster.iter().position(|r| r == id) == Some(i)
                && !linked(id)
                && match (hard_of(mine), hard_of(i)) {
                    (true, false) => true,
                    (false, true) => false,
                    _ => me.as_bytes() < id.as_bytes(),
                }
        })
        .map(|(_, &id)| id)
        .collect()
}

/// Dials the players that [`to_dial`] says.
pub(crate) fn dial_links(
    endpoint: &Endpoint,
    roster: &[EndpointId],
    hard: &[bool],
    links: &HashMap<EndpointId, Link>,
    dialed: &UnboundedSender<Connection>,
) {
    for id in to_dial(endpoint.id(), roster, hard, |id| links.contains_key(id)) {
        dial(endpoint.clone(), id, dialed.clone());
    }
}

/// The players to remove from a race: the ones whose pads stopped coming for `limit`, and
/// are behind everyone else. (When one player hangs, the rest wait for it and stop sending as
/// well, so being silent is not enough: the one to blame is the one that is furthest back.) `own`
/// is how far our pads go, and `guests` has for each player how far theirs go and when that
/// last changed.
pub(crate) fn stalled(
    own: Tick,
    guests: &[(EndpointId, Tick, Instant)],
    now: Instant,
    limit: Duration,
) -> Vec<EndpointId> {
    let back = guests.iter().map(|&(_, next, _)| next).fold(own, Tick::min);
    guests
        .iter()
        .filter(|&&(_, next, since)| next <= back && now.duration_since(since) >= limit)
        .map(|&(id, _, _)| id)
        .collect()
}

/// Starts the links of `me` over for the race of `epoch` that `plan` is: nothing sent or
/// received yet, on the connections that are up.
pub(crate) fn start_over(links: &mut HashMap<EndpointId, Link>, epoch: u32, plan: &Plan, me: EndpointId) {
    for (&id, link) in links.iter_mut() {
        *link = Link::new(link.connection.clone(), epoch, plan.streams(me, id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_gets_in_whole_or_not_at_all() {
        let slots = crate::Slots::default();
        // Joining: up to the last slot, and not past it.
        assert_eq!(room_for(slots, 6, 0, 2), Ok(()));
        assert_eq!(room_for(slots, 6, 0, 3), Err(2));
        assert_eq!(room_for(slots, 8, 0, 1), Err(0));
        // One more at a machine that is in: its own slots are not free, nor in its way.
        assert_eq!(room_for(slots, 5, 2, 3), Ok(()));
        assert_eq!(room_for(slots, 5, 2, 4), Err(1));
        // Spectators, and those who leave or change racer, get their way in a full lobby.
        assert_eq!(room_for(slots, 8, 0, 0), Ok(()));
        assert_eq!(room_for(slots, 6, 2, 2), Ok(()));
        assert_eq!(room_for(slots, 6, 2, 1), Ok(()));
        // The host made it bigger.
        assert_eq!(room_for(crate::Slots::new(16), 8, 0, 8), Ok(()));
        assert_eq!(room_for(crate::Slots::new(16), 9, 0, 8), Err(7));
    }

    #[test]
    fn the_furthest_back_silent_player_is_removed() {
        let [a, b] = std::array::from_fn(|_| iroh::SecretKey::generate().public());
        let now = Instant::now();
        let limit = Duration::from_secs(8);
        let long_ago = now - limit - Duration::from_secs(1);
        // The hung player is at 100; the one waiting for it went on to 160 and is silent as well.
        assert_eq!(
            stalled(160, &[(a, 100, long_ago), (b, 160, long_ago)], now, limit),
            [a]
        );
        // Silent for a moment only.
        assert!(stalled(160, &[(a, 100, now), (b, 160, long_ago)], now, limit).is_empty());
        // Everyone is where the host is.
        assert_eq!(stalled(100, &[(a, 100, long_ago)], now, limit), [a]);
        // Not for as long as a longer limit.
        assert!(stalled(100, &[(a, 100, long_ago)], now, limit * 2).is_empty());
        // The host is the furthest back: it is not blamed, nor are the others.
        assert!(stalled(90, &[(a, 100, long_ago), (b, 160, long_ago)], now, limit).is_empty());
    }

    #[test]
    fn of_each_pair_one_dials_whoever_the_host_is() {
        let ids: [EndpointId; 4] = std::array::from_fn(|_| iroh::SecretKey::generate().public());
        let hards = [
            [false; 4],
            [true, false, false, false],
            [false, true, true, false],
            [true; 4],
        ];
        // Any of them can be first in the roster, which is the host, with any of them hard.
        for host in 0..ids.len() {
            let mut roster = ids.to_vec();
            roster.swap(0, host);
            for hard in hards {
                let dials: Vec<(usize, usize)> = (0..roster.len())
                    .flat_map(|me| {
                        let wanted = to_dial(roster[me], &roster, &hard, |_| false);
                        roster
                            .iter()
                            .enumerate()
                            .filter(move |(_, id)| wanted.contains(id))
                            .map(move |(i, _)| (me, i))
                            .collect::<Vec<_>>()
                    })
                    .collect();
                // Six pairs, each dialed from one side only, and never from oneself.
                assert_eq!(dials.len(), 6, "{hard:?}");
                for &(from, to) in &dials {
                    assert_ne!(from, to);
                    assert!(!dials.contains(&(to, from)));
                    // A hard NAT is the dialer when the other is not.
                    assert!(!(hard[to] && !hard[from]), "{hard:?}: {from} dials {to}");
                }
            }
        }
    }

    #[test]
    fn a_player_we_are_linked_to_is_not_dialed() {
        let [a, b] = std::array::from_fn(|_| iroh::SecretKey::generate().public());
        let (low, high) = if a.as_bytes() < b.as_bytes() { (a, b) } else { (b, a) };
        let roster = [low, high];
        assert_eq!(to_dial(low, &roster, &[false; 2], |_| false), [high]);
        assert!(to_dial(low, &roster, &[false; 2], |id| *id == high).is_empty());
        assert!(to_dial(high, &roster, &[false; 2], |_| false).is_empty());
        // The one with the hard NAT dials, the lower id or not.
        assert!(to_dial(low, &roster, &[false, true], |_| false).is_empty());
        assert_eq!(to_dial(high, &roster, &[false, true], |_| false), [low]);
        // Both hard: as if neither.
        assert_eq!(to_dial(low, &roster, &[true; 2], |_| false), [high]);
    }

    #[test]
    fn the_first_player_left_in_the_order_hosts_next() {
        let [host, a, b] = std::array::from_fn(|_| iroh::SecretKey::generate().public());
        let mut heirs = Heirs {
            order: vec![host, a, b],
            ..Heirs::default()
        };
        heirs.dead.insert(host);
        assert_eq!(heirs.next_host(), Some(a));
        // The heir is gone too, before or after it took over.
        heirs.dead.insert(a);
        assert_eq!(heirs.next_host(), Some(b));
        heirs.dead.insert(b);
        assert_eq!(heirs.next_host(), None);
    }
}
