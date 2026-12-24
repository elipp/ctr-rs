//! The wires to one peer: sending, and the task that listens to a connection.

use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Duration;

use bytes::Bytes;
use iroh::endpoint::{Connection, ConnectionError};
use iroh::{Endpoint, EndpointAddr, EndpointId};
use n0_future::time::{Instant, MissedTickBehavior, interval};
use tokio::sync::mpsc::UnboundedSender;

use crate::wire::Message;
use crate::{Error, MAX_BLOB, MESH_ALPN};

pub(crate) async fn send_reliably(connection: &Connection, message: &Message) -> Result<(), Error> {
    let mut stream = connection.open_uni().await?;
    stream.write_all(&message.to_bytes()).await?;
    stream.finish()?;
    Ok(())
}

/// Like [`send_reliably`], and waits for the message to be delivered (or for the peer to give it up),
/// so that closing the connection right after does not lose it.
pub(crate) async fn send_delivered(connection: &Connection, message: &Message) -> Result<(), Error> {
    let mut stream = connection.open_uni().await?;
    stream.write_all(&message.to_bytes()).await?;
    stream.finish()?;
    let _ = n0_future::time::timeout(Duration::from_secs(2), stream.stopped()).await;
    Ok(())
}

pub(crate) fn send_datagram(connection: &Connection, message: &Message) {
    // A datagram that does not go is as good as one that is lost.
    let _ = connection.send_datagram(Bytes::from(message.to_bytes()));
}

/// What a player who joins during a race is told.
pub(crate) const RACE_IN_PROGRESS: &str = "Race in progress, you will join the next one";

/// What a connection said, tagged with who.
pub(crate) enum Heard {
    Message(Message),
    /// The round trip of a ping we sent, which came back, and whether the connection's selected
    /// path goes through a relay (none when it has no path).
    Ping {
        rtt: Duration,
        relay: Option<bool>,
    },
    /// The connection closed: the number it has (see `Connection::stable_id`), and the code the
    /// other side closed it with, if it did ([`KICKED`](crate::KICKED); 0 for a plain close).
    Closed {
        id: usize,
        code: Option<u32>,
    },
}

/// The clock that the stamps of the pings are read from. Only ours reads them.
pub(crate) fn stamp() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_micros() as u64
}

/// The connections without the repeats: a player can be in the lobby and the race both.
pub(crate) fn distinct<'a>(
    connections: impl Iterator<Item = &'a Connection>,
) -> Vec<&'a Connection> {
    let mut seen = HashSet::new();
    connections.filter(|c| seen.insert(c.stable_id())).collect()
}

/// One connection per player: the `preferred` ones, then the `rest` of those whose player has
/// none yet. (A player in the race has its lobby connection and its link both.)
pub(crate) fn one_per_peer<'a>(
    preferred: impl Iterator<Item = &'a Connection>,
    rest: impl Iterator<Item = &'a Connection>,
) -> Vec<&'a Connection> {
    let mut seen = HashSet::new();
    distinct(preferred.chain(rest))
        .into_iter()
        .filter(|c| seen.insert(c.remote_id()))
        .collect()
}

/// Reads the datagrams and the reliable messages of a connection until it closes.
pub(crate) fn listen(
    connection: Connection,
    from: EndpointId,
    heard: UnboundedSender<(EndpointId, Heard)>,
) {
    n0_future::task::spawn(watch(connection.clone(), from));
    n0_future::task::spawn(async move {
        loop {
            let message = tokio::select! {
                datagram = connection.read_datagram() => datagram.ok().map(|d| Message::from_bytes(&d)),
                stream = connection.accept_uni() => match stream {
                    Ok(mut stream) => match stream.read_to_end(MAX_BLOB + 1024).await {
                        Ok(bytes) => Some(Message::from_bytes(&bytes)),
                        Err(_) => continue,
                    },
                    Err(_) => None ,
                },
            };
            match message {
                // Answered here, where the connection is, and at once: the loop may be busy.
                Some(Ok(Message::Ping { stamp })) => {
                    send_datagram(&connection, &Message::Pong { stamp })
                }
                Some(Ok(Message::Pong { stamp: sent })) => {
                    let rtt = Duration::from_micros(stamp().saturating_sub(sent));
                    let relay = connection
                        .paths()
                        .iter()
                        .find(|path| path.is_selected())
                        .map(|path| path.is_relay());
                    if heard.send((from, Heard::Ping { rtt, relay })).is_err() {
                        return;
                    }
                }
                Some(Ok(message)) => {
                    if heard.send((from, Heard::Message(message))).is_err() {
                        return;
                    }
                }
                // Not ours to understand: a stranger's, or a newer build's.
                Some(Err(_)) => {}
                None => {
                    let code = match connection.close_reason() {
                        Some(ConnectionError::ApplicationClosed(close)) => {
                            u32::try_from(close.error_code.into_inner()).ok()
                        }
                        _ => None,
                    };
                    let id = connection.stable_id();
                    let _ = heard.send((from, Heard::Closed { id, code }));
                    return;
                }
            }
        }
    });
}

/// How long nothing has to come for [`watch`] to log it: longer than [`KEEP_ALIVE`](crate::KEEP_ALIVE),
/// which has packets coming on a connection nobody uses.
const SILENCE: Duration = Duration::from_secs(4);

/// Logs what becomes of a connection until it closes: the way it goes (direct or by the relay),
/// when packets stop coming and come again, and why it closed. A task of its own, as [`listen`]
/// is busy for as long as a map takes to come.
async fn watch(connection: Connection, from: EndpointId) {
    let what = if connection.alpn() == MESH_ALPN { "race link" } else { "lobby connection" };
    let who = from.fmt_short();
    let mut timer = interval(Duration::from_secs(1));
    timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // Every packet counts, QUIC's own too.
    let mut received = connection.stats().udp_rx.datagrams;
    let mut last_received = Instant::now();
    let mut last_tick = Instant::now();
    let mut silent = false;
    let mut route = "no path yet";
    let mut rtt = Duration::ZERO;
    let why = loop {
        tokio::select! {
            why = connection.closed() => break why,
            _ = timer.tick() => {}
        }
        let now = Instant::now();
        let stopped = now.duration_since(last_tick);
        last_tick = now;
        if stopped >= SILENCE {
            // Not the network's doing: the system froze the app, or the thread was held up.
            tracing::warn!("{what} to {who}: our own network thread did not run for {:.1} s", stopped.as_secs_f32());
        }
        let count = connection.stats().udp_rx.datagrams;
        let quiet = now.duration_since(last_received);
        if count != received {
            if silent {
                tracing::warn!("{what} to {who}: packets come again after {:.1} s ({route})", quiet.as_secs_f32());
            }
            (received, last_received, silent) = (count, now, false);
        } else if !silent && quiet >= SILENCE {
            silent = true;
            tracing::warn!("{what} to {who}: no packets for {:.1} s ({route})", quiet.as_secs_f32());
        }
        let paths = connection.paths();
        if let Some(path) = paths.iter().find(|path| path.is_selected()) {
            rtt = path.rtt();
            let way = if path.is_relay() { "relay" } else { "direct" };
            if way != route {
                tracing::info!("{what} to {who}: {route} -> {way}, rtt {} ms", rtt.as_millis());
                route = way;
            }
        }
    };
    let text = format!(
        "{what} to {who} closed: {why} ({route}, last rtt {} ms, last packet {:.1} s ago)",
        rtt.as_millis(),
        last_received.elapsed().as_secs_f32(),
    );
    match why {
        // Somebody meant it.
        ConnectionError::ApplicationClosed(_) | ConnectionError::LocallyClosed => tracing::info!("{text}"),
        _ => tracing::warn!("{text}"),
    }
}

/// Connects the link to a player of the roster, trying for a while: it may not be listening yet.
pub(crate) fn dial(endpoint: Endpoint, id: EndpointId, dialed: UnboundedSender<Connection>) {
    n0_future::task::spawn(async move {
        for _ in 0..20 {
            if let Ok(connection) = endpoint.connect(EndpointAddr::new(id), MESH_ALPN).await {
                let _ = dialed.send(connection);
                return;
            }
            n0_future::time::sleep(Duration::from_millis(500)).await;
        }
    });
}
