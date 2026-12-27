//! Where the player is: what race is on, and what lobby they are in. What the pause menu offers
//! (`pause::Item::applies`) and the help box's pages (`help::Page::applies`) go by it, rather than
//! each by their own reading of `Lobby` and `RaceOn`.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::drive::LocalPlayers;
use crate::lobby::Lobby;
use crate::race_on::RaceOn;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Race {
    /// Free drive.
    None,
    /// Of our local players only: ours to restart and end.
    Alone,
    /// A lobby's.
    Shared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// In no lobby.
    Out,
    /// Queued for quick play, or answering the match found.
    Searching,
    /// In a quick play match's lobby. Nobody there is its host as far as the players go: its
    /// bots and races are the matchmaker's.
    Match,
    Guest,
    Host,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Situation {
    pub race: Race,
    pub place: Place,
    /// While a match waits for its next race: whether we said we are ready.
    pub ready: Option<bool>,
    /// The countdown to a lobby's race is on.
    pub starting: bool,
    /// Nobody may change racer (`Lobby::characters_locked`).
    pub racers_locked: bool,
    /// There is a quick play match to go back to.
    pub last_match: bool,
    /// The local players.
    pub players: usize,
}

impl Situation {
    pub fn racing(self) -> bool {
        self.race != Race::None
    }
}

/// Reads the [`Situation`].
#[derive(SystemParam)]
pub(crate) struct Here<'w> {
    lobby: Res<'w, Lobby>,
    race_on: Res<'w, RaceOn>,
    players: Res<'w, LocalPlayers>,
}

impl Here<'_> {
    pub fn situation(&self) -> Situation {
        let (lobby, race_on) = (&*self.lobby, &*self.race_on);
        Situation {
            race: if !race_on.is_on() {
                Race::None
            } else if race_on.shared() {
                Race::Shared
            } else {
                Race::Alone
            },
            // (The queue has a session too.)
            place: if lobby.queue.is_some() {
                Place::Searching
            } else if !lobby.is_open() {
                Place::Out
            } else if lobby.quick_play {
                Place::Match
            } else if lobby.is_host() {
                Place::Host
            } else {
                Place::Guest
            },
            ready: lobby.matched_waiting(race_on).then_some(lobby.again),
            starting: lobby.starting.is_some(),
            racers_locked: lobby.characters_locked(),
            last_match: lobby.last_match.is_some(),
            players: self.players.0,
        }
    }
}
