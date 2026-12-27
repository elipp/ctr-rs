//! Keeping a lobby in the realm's list (see `realm-proto`).
//!
//! The host's session works out what the list should say about its lobby, and a task of its own
//! holds the connection to the realm and says it. The listing lasts as long as the connection,
//! so a session that ends needs no goodbye; one that loses the connection (the realm restarted,
//! the network went) is listed again when the task gets another.

use std::time::Duration;

use iroh::endpoint::Connection;
use iroh::{Endpoint, EndpointAddr, EndpointId};
use realm_proto::{ALPN, Listing, MAX_RESPONSE, Reject, Request, Response, State, is_name_char};
use std::sync::mpsc::Sender;
use tokio::sync::{mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel}, oneshot, watch};

use crate::pending::Pending;
use crate::{Error, Event};

/// The realm that lobbies are listed in unless the player picks another.
pub const DEFAULT_REALM: &str = "255860d3bf91bdb74ba38490edad92a818a760496dd1465f1f583c2a49d6c2e9";

/// How many players a lobby is listed as having room for. (The listing says it; the host does
/// not hold the lobby to it.)
pub const LOBBY_CAPACITY: u8 = 8;

/// What a listing says of the builds that can play together: the lobby protocol, and the sim.
pub(crate) fn version(build: u32) -> String {
    format!("{} sim {build}", String::from_utf8_lossy(&crate::ALPN))
}

/// The first wait before the realm is tried again, and the longest.
const RETRY_MIN: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);

/// How long the realm may take to answer.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);

/// The realm to list lobbies in: the id in the environment variable `CTR_REALM` if there is one
/// (to try a realm of one's own), else [`DEFAULT_REALM`].
pub fn default_realm() -> EndpointId {
    std::env::var("CTR_REALM")
        .ok()
        .and_then(|id| id.trim().parse().ok())
        .unwrap_or_else(|| {
            DEFAULT_REALM
                .parse()
                .expect("the default realm is an endpoint id")
        })
}

/// What a lobby is called in the list when the host does not say.
pub const DEFAULT_LOBBY_NAME: &str = "Public lobby";

/// The most chars of a lobby's name.
pub const MAX_LOBBY_NAME: usize = realm_proto::MAX_NAME;

/// A lobby name as the list takes it: spaces trimmed and not doubled, or why it cannot be one.
/// Only the chars the game's fonts have are allowed ([`is_name_char`]), and at most
/// [`MAX_LOBBY_NAME`] of them. (The realm turns down any other.)
pub fn lobby_name(name: &str) -> Result<String, String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some(c) = name.chars().find(|&c| !is_name_char(c)) {
        return Err(format!(
            "A lobby name cannot have '{c}': it can have letters A to Z, digits, spaces and ' ! : , = - % . + ? _ /"
        ));
    }
    if name.chars().count() > MAX_LOBBY_NAME {
        return Err(format!(
            "A lobby name has at most {MAX_LOBBY_NAME} characters"
        ));
    }
    Ok(name)
}

/// How a public lobby is listed: the rest of the listing (the players, whether a race is on)
/// is the session's to know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Public {
    /// The realm to list the lobby in.
    pub realm: EndpointId,
    /// What the lobby is called.
    pub name: String,
    /// The level it drives on, as the players see it.
    pub track: String,
}

/// What the publisher asks of the task that holds the connection.
enum Command {
    /// Hand the listing over to another host (see [`Request::Transfer`]); the result comes back
    /// on `done`.
    Transfer {
        to: EndpointId,
        done: oneshot::Sender<Result<(), String>>,
    },
}

impl Command {
    /// There is no connection to ask the realm with.
    fn refuse(self) {
        match self {
            Command::Transfer { done, .. } => {
                let _ = done.send(Err("the lobby is not listed in the realm".into()));
            }
        }
    }
}

/// The listing of one lobby, kept up to date in one realm.
pub(crate) struct Publisher {
    pub(crate) realm: EndpointId,
    listing: watch::Sender<Option<Listing>>,
    commands: UnboundedSender<Command>,
    /// The name and the track.
    about: Option<(String, String)>,
}

impl Publisher {
    pub(crate) fn start(
        endpoint: &Endpoint,
        realm: EndpointId,
        events: Sender<Event>,
    ) -> Publisher {
        Publisher::spawn(endpoint, realm, events, false)
    }

    /// Like [`start`](Publisher::start), for a lobby that another host handed over to us (see
    /// [`transfer`](Publisher::transfer)): the first thing it does in the realm is claim the
    /// listing. If there is none to claim (it took too long, or the realm does not know of it),
    /// the lobby is listed afresh, as `start` would.
    pub(crate) fn claiming(
        endpoint: &Endpoint,
        realm: EndpointId,
        events: Sender<Event>,
    ) -> Publisher {
        Publisher::spawn(endpoint, realm, events, true)
    }

    fn spawn(
        endpoint: &Endpoint,
        realm: EndpointId,
        events: Sender<Event>,
        claim: bool,
    ) -> Publisher {
        let (listing, rx) = watch::channel(None);
        let (commands, commands_rx) = unbounded_channel();
        n0_future::task::spawn(keep(
            endpoint.clone(),
            realm,
            rx,
            commands_rx,
            events,
            claim,
        ));
        Publisher {
            realm,
            listing,
            commands,
            about: None,
        }
    }

    /// Hands the listing over to the host `to`, which has a few seconds to claim it with
    /// [`claiming`](Publisher::claiming). The lobby is off the list meanwhile, and this
    /// publisher is done: it lists no more, whatever is set or refreshed after.
    pub(crate) async fn transfer(&self, to: EndpointId) -> Result<(), String> {
        let (done, result) = oneshot::channel();
        self.commands
            .send(Command::Transfer { to, done })
            .map_err(|_| "the lobby is not listed in the realm".to_string())?;
        n0_future::time::timeout(ANSWER_TIMEOUT * 2, result)
            .await
            .map_err(|_| "the realm did not answer".to_string())?
            .map_err(|_| "the lobby is not listed in the realm".to_string())?
    }

    /// Lists the lobby as `public` says, or takes it off the list (`None`).
    pub(crate) fn set(&mut self, public: Option<Public>) {
        self.about = public.map(|p| (p.name, p.track));
    }

    /// Sends the listing if it changed. `players` is how many play in the lobby (the host
    /// too), and `build` the sim version, which a guest has to share.
    pub(crate) fn refresh(&self, players: u8, racing: bool, build: u32) {
        let listing = self.about.as_ref().map(|(name, track)| Listing {
            name: name.clone(),
            players,
            max_players: LOBBY_CAPACITY.max(players),
            state: if racing { State::Racing } else { State::Lobby },
            track: track.clone(),
            version: version(build),
        });
        self.listing.send_if_modified(|current| {
            let changed = *current != listing;
            *current = listing;
            changed
        });
    }
}

/// Holds the connection to the realm while there is a listing, and keeps it up to date. Ends
/// when the publisher is dropped, or when the listing has been handed over. `claim`: the first
/// connection claims a listing that was handed over to us.
async fn keep(
    endpoint: Endpoint,
    realm: EndpointId,
    mut listing: watch::Receiver<Option<Listing>>,
    mut commands: UnboundedReceiver<Command>,
    events: Sender<Event>,
    mut claim: bool,
) {
    let mut wait = RETRY_MIN;
    let mut told: Option<String> = None;
    loop {
        let listed = async { listing.wait_for(Option::is_some).await.is_ok() };
        tokio::select! {
            listed = listed => if !listed {
                return;
            },
            Some(command) = commands.recv() => {
                command.refuse();
                continue;
            }
        }
        match list(&endpoint, realm, &mut listing, &mut commands, &events, &mut claim).await {
            Ok(true) => return,
            Ok(false) => {
                wait = RETRY_MIN;
                told = None;
                continue;
            }
            Err(e) => {
                // One report of a failure, not one for each try.
                let e = e.to_string();
                if told.as_ref() != Some(&e) {
                    let _ = events.send(Event::Listed(Err(e.clone())));
                    told = Some(e);
                }
            }
        }
        // Nothing can be handed over while there is no connection.
        let sleep = n0_future::time::sleep(wait);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = &mut sleep => break,
                Some(command) = commands.recv() => command.refuse(),
            }
        }
        wait = (wait * 2).min(RETRY_MAX);
    }
}

/// One connection's worth: lists the lobby, and follows it, until it is taken off the list
/// (`Ok(false)`, the connection is closed), handed over (`Ok(true)`) or the connection fails.
async fn list(
    endpoint: &Endpoint,
    realm: EndpointId,
    listing: &mut watch::Receiver<Option<Listing>>,
    commands: &mut UnboundedReceiver<Command>,
    events: &Sender<Event>,
    claim: &mut bool,
) -> Result<bool, Error> {
    let connection = endpoint
        .connect(EndpointAddr::new(realm), ALPN)
        .await
        .map_err(|e| -> Error {
            if is_alpn_mismatch(&e) {
                OUTDATED.into()
            } else {
                e.into()
            }
        })?;
    if *claim {
        match ask(&connection, &Request::Claim).await? {
            // Ours now. Or there was nothing to claim, and the announce below lists it afresh.
            Response::Ok | Response::Rejected(Reject::NothingToClaim) => *claim = false,
            Response::Rejected(Reject::TooFast) => {
                return Err("asking the realm too often".into());
            }
            Response::Rejected(Reject::Full) => return Err("the realm is full".into()),
            Response::Rejected(_) | Response::Lobbies(_) | Response::Relays(_) | Response::Latest(_) => {
                return Err("the realm answered nonsense".into());
            }
        }
    }
    let mut said: Option<Listing> = None;
    loop {
        let current = listing.borrow_and_update().clone();
        match &current {
            None => {
                connection.close(0u32.into(), b"unlisted");
                return Ok(false);
            }
            Some(_) if current == said => {}
            Some(now) => match ask(&connection, &Request::Announce(now.clone())).await? {
                Response::Ok => {
                    if said.is_none() {
                        let _ = events.send(Event::Listed(Ok(())));
                    }
                    said = current;
                }
                // Asking again with the same listing would only be told the same.
                Response::Rejected(Reject::Invalid) => {
                    let _ = events.send(Event::Listed(Err(
                        "the realm does not take the listing".into()
                    )));
                    said = current;
                }
                Response::Rejected(Reject::TooFast) => {
                    return Err("asking the realm too often".into());
                }
                Response::Rejected(Reject::Full) => return Err("the realm is full".into()),
                Response::Rejected(Reject::NotListed | Reject::NothingToClaim) => {
                    return Err("the realm answered nonsense".into());
                }
                Response::Lobbies(_) | Response::Relays(_) | Response::Latest(_) => return Err("the realm answered nonsense".into()),
            },
        }
        tokio::select! {
            changed = listing.changed() => if changed.is_err() {
                connection.close(0u32.into(), b"bye");
                return Ok(false);
            },
            Some(Command::Transfer { to, done }) = commands.recv() => {
                let result = match ask(&connection, &Request::Transfer(*to.as_bytes())).await {
                    Ok(Response::Ok) => Ok(()),
                    Ok(Response::Rejected(why)) => Err(format!("the realm turned the handover down: {why:?}")),
                    Ok(Response::Lobbies(_) | Response::Relays(_) | Response::Latest(_)) => Err("the realm answered nonsense".to_string()),
                    Err(e) => Err(e.to_string()),
                };
                let handed = result.is_ok();
                let _ = done.send(result);
                if handed {
                    connection.close(0u32.into(), b"handed over");
                    return Ok(true);
                }
            },
            _ = connection.closed() => return Err("the realm closed the connection".into()),
        }
    }
}

async fn ask(connection: &Connection, request: &Request) -> Result<Response, Error> {
    let (mut send, mut recv) = connection.open_bi().await?;
    send.write_all(&request.to_bytes()).await?;
    send.finish()?;
    let bytes = n0_future::time::timeout(ANSWER_TIMEOUT, recv.read_to_end(MAX_RESPONSE))
        .await
        .map_err(|_| "the realm did not answer")??;
    Ok(Response::from_bytes(&bytes)?)
}

/// A lobby in the realm's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicLobby {
    /// What it is joined with (see [`Ticket`](crate::Ticket)).
    pub id: EndpointId,
    pub name: String,
    pub players: u8,
    pub max_players: u8,
    /// A race is on: whoever joins waits for the next one.
    pub racing: bool,
    pub track: String,
    /// It plays our build (see `build` of [`browse`]): a lobby that does not turns us away.
    pub compatible: bool,
}

/// What a host is told when the realm turns its protocol away.
pub(crate) const OUTDATED: &str = "please update the game";

/// Why a list could not be fetched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowseError {
    /// The realm does not speak our protocol (it has moved on, or we have): one of the two builds
    /// has to be updated, and the realm is the one that is kept current.
    Outdated,
    Failed(String),
}

impl std::fmt::Display for BrowseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BrowseError::Outdated => f.write_str(OUTDATED),
            BrowseError::Failed(why) => f.write_str(why),
        }
    }
}

/// Whether a failed connection is the realm turning our protocol away: TLS alert 120,
/// `no_application_protocol`, which QUIC reports as "the cryptographic handshake failed: error 120".
pub(crate) fn is_alpn_mismatch(e: &(dyn std::error::Error + 'static)) -> bool {
    let mut e = Some(e);
    while let Some(err) = e {
        if err.to_string().contains("handshake failed: error 120") {
            return true;
        }
        e = err.source();
    }
    false
}

/// The list being fetched from a realm, which [`Browse::poll`] hands over when it is here.
pub struct Browse(Pending<Result<Vec<PublicLobby>, BrowseError>>);

impl Browse {
    /// The list or what went wrong, once, when the realm has answered.
    pub fn poll(&self) -> Option<Result<Vec<PublicLobby>, BrowseError>> {
        self.0
            .poll()
            .map(|r| r.unwrap_or_else(|stopped| Err(BrowseError::Failed(stopped.to_string()))))
    }
}

/// How long the whole fetch may take.
const BROWSE_TIMEOUT: Duration = Duration::from_secs(15);

/// Fetches the lobbies listed in `realm` in the background: the game polls the [`Browse`].
/// `build` is the version of the sim (`race::SIM_VERSION`), to tell which lobbies we can join.
pub fn browse(realm: EndpointId, build: u32) -> Browse {
    Browse(Pending::spawn("realm", move || async move {
        n0_future::time::timeout(BROWSE_TIMEOUT, fetch(realm, build))
            .await
            .unwrap_or_else(|_| Err(BrowseError::Failed("the realm took too long".into())))
    }))
}

async fn fetch(realm: EndpointId, build: u32) -> Result<Vec<PublicLobby>, BrowseError> {
    let failed = |e: Error| BrowseError::Failed(e.to_string());
    let endpoint = crate::endpoint_builder().bind().await.map_err(|e| failed(e.into()))?;
    let list = async {
        let connection = endpoint
            .connect(EndpointAddr::new(realm), ALPN)
            .await
            .map_err(|e| {
                if is_alpn_mismatch(&e) {
                    BrowseError::Outdated
                } else {
                    failed(e.into())
                }
            })?;
        let response = ask(&connection, &Request::List).await;
        connection.close(0u32.into(), b"bye");
        response.map_err(failed)
    }
    .await;
    endpoint.close().await;
    let Response::Lobbies(entries) = list? else {
        return Err(BrowseError::Failed("the realm answered nonsense".into()));
    };
    let ours = version(build);
    Ok(entries
        .into_iter()
        .filter_map(|entry| {
            let Listing {
                name,
                players,
                max_players,
                state,
                track,
                version,
            } = entry.listing;
            Some(PublicLobby {
                id: EndpointId::from_bytes(&entry.id).ok()?,
                name,
                players,
                max_players,
                racing: state == State::Racing,
                track,
                compatible: version == ours,
            })
        })
        .collect())
}

/// What the game asks `realm` once, at the start: the relays it recommends, which are added to
/// [`crate::extra_relays`] for the endpoints built after the answer, and the latest release of the
/// game (its tag), which is the [`Pending`]'s answer. None if the realm is down, does not know, or
/// is too old for the request.
pub fn greet(realm: EndpointId) -> Pending<Option<String>> {
    Pending::spawn("realm greeting", move || async move {
        let fetch = async {
            let endpoint = crate::dialer_builder().bind().await?;
            let response = async {
                let connection = endpoint.connect(EndpointAddr::new(realm), ALPN).await?;
                // (Kept at once: a realm that does not know the next request hangs up on it.
                // `/net info` shows what came: there is no log here to tell.)
                if let Response::Relays(urls) = ask(&connection, &Request::Relays).await? {
                    let urls = urls.iter().filter_map(|url| crate::relay_url(url).ok()).collect();
                    *crate::RECOMMENDED.lock().unwrap() = urls;
                }
                let response = ask(&connection, &Request::Latest).await;
                connection.close(0u32.into(), b"bye");
                response
            }
            .await;
            endpoint.close().await;
            response
        };
        match n0_future::time::timeout(BROWSE_TIMEOUT, fetch).await {
            Ok(Ok(Response::Latest(tag))) => tag,
            _ => None,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (The realm turns down a listing with a longer one.)
    #[test]
    fn the_version_fits_a_listing() {
        let version = version(999);
        assert!(version.chars().count() <= realm_proto::MAX_VERSION, "{version}");
    }

    #[test]
    fn lobby_names_are_checked() {
        assert_eq!(lobby_name("  Fast   lane \n").as_deref(), Ok("Fast lane"));
        assert_eq!(lobby_name("").as_deref(), Ok(""));
        assert!(lobby_name("Fäst").unwrap_err().contains("'ä'"));
        assert!(lobby_name("a\u{7}").is_err());
        assert!(lobby_name(&"a".repeat(MAX_LOBBY_NAME)).is_ok());
        assert!(lobby_name(&"a".repeat(MAX_LOBBY_NAME + 1)).is_err());
    }
}
