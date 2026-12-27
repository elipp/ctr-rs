use std::time::{Duration, Instant};

use net::{Event, Pad, Session};

/// The version of the sim the sessions say they play.
const BUILD: u32 = 1;

const RULES: net::Rules = net::Rules {
    laps: 3,
    masked_weapons: 0x0300,
    even_odds: true,
    seed: 1234,
};

fn wait_for(session: &Session, what: &str, mut f: impl FnMut(Event) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        while let Some(event) = session.next_event() {
            if let Event::Failed(why) = &event {
                panic!("{what}: failed: {why}");
            }
            if f(event) {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out waiting for {what}");
}

/// What a player holds at a tick, which tells who made a pad and when.
fn pad(slot: usize, tick: u32) -> Pad {
    Pad {
        held: (slot as u32) << 16 | tick,
        ..Pad::default()
    }
}

#[test]
fn a_host_and_two_peers_race_over_a_mesh() {
    let host = net::host(3, &[], "", BUILD);
    let mut ticket = None;
    wait_for(&host, "the lobby to open", |e| match e {
        Event::Open(t) => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    let first = net::join(ticket.clone().unwrap(), 7, &[], "", BUILD);
    wait_for(&first, "joining", |e| matches!(e, Event::Joined(_)));
    wait_for(&host, "the first peer", |e| {
        matches!(e, Event::PeerJoined(_))
    });
    let second = net::join(ticket.unwrap(), 11, &[], "", BUILD);
    wait_for(&second, "joining", |e| matches!(e, Event::Joined(_)));
    wait_for(&host, "the second peer", |e| {
        matches!(e, Event::PeerJoined(_))
    });
    std::thread::sleep(Duration::from_secs(8));
    let sessions = [&host, &first, &second];
    for s in sessions {
        s.poll();
    }
    // Both change their minds after the lobby is up.
    host.set_character(4);
    first.set_character(9);
    std::thread::sleep(Duration::from_millis(500));
    let retail = net::RetailBots {
        characters: vec![1, 2],
        difficulty: 0xf0,
        cup: false,
    };
    host.start(5, 0, RULES, retail.clone());

    // Everyone hears of the race and its bots, and says it is ready.
    let mut slots = [0; 3];
    for (i, session) in sessions.into_iter().enumerate() {
        wait_for(session, "the start", |e| match e {
            Event::Started {
                slot,
                locals,
                characters,
                players,
                track,
                hash,
                rules,
                bots,
                retail: heard,
            } => {
                assert_eq!(hash, 0);
                assert_eq!(bots, 0);
                assert_eq!(rules, RULES);
                assert_eq!(heard, retail);
                assert_eq!(characters, [4, 9, 11]);
                assert_eq!(players.len(), 3);
                assert_eq!(track, 5);
                assert_eq!(locals, [slot]);
                slots[i] = slot;
                true
            }
            _ => false,
        });
        session.ready();
    }
    assert_eq!(slots, [0, 1, 2]);

    // Tick 0 comes for all. (A pad that is early is not lost: it comes as an event, before or after.)
    let mut early: [Vec<(usize, u32, Vec<Pad>)>; 3] = Default::default();
    for (i, session) in sessions.into_iter().enumerate() {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut go = false;
        while !go {
            assert!(Instant::now() < deadline, "timed out waiting for tick 0");
            for event in session.poll() {
                match event {
                    Event::Go => go = true,
                    Event::Pads { slot, first, pads } => early[i].push((slot, first, pads)),
                    Event::Failed(why) => panic!("tick 0: failed: {why}"),
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    // Each makes a pad per tick, with no delay, and gets the pads of the other two in order.
    let mut got = [[0u32; 3]; 3];
    let mut made = 0;
    let deadline = Instant::now() + Duration::from_secs(40);
    while got
        .iter()
        .enumerate()
        .any(|(me, g)| (0..3).any(|s| s != me && g[s] < 60))
    {
        assert!(Instant::now() < deadline, "stalled at {got:?}");
        for (me, session) in sessions.into_iter().enumerate() {
            if made < 90 {
                session.input(pad(me, made));
            }
            let events = std::mem::take(&mut early[me])
                .into_iter()
                .map(|(slot, first, pads)| Event::Pads { slot, first, pads })
                .chain(session.poll());
            for event in events {
                if let Event::Pads { slot, first, pads } = event {
                    assert_ne!(slot, me);
                    assert_eq!(first, got[me][slot], "pads of {slot} for {me} out of order");
                    for (i, p) in pads.iter().enumerate() {
                        assert_eq!(*p, pad(slot, first + i as u32));
                    }
                    got[me][slot] += pads.len() as u32;
                }
            }
        }
        made += 1;
        std::thread::sleep(Duration::from_millis(33));
    }

    // Each tells the others its hash of a tick, and hears theirs.
    for (me, session) in sessions.into_iter().enumerate() {
        session.checksum(30, 0xabc0 + me as u64);
    }
    for (me, session) in sessions.into_iter().enumerate() {
        let mut heard = [None; 3];
        wait_for(session, "the checksums", |e| {
            if let Event::Checksum { slot, tick, hash } = e {
                assert_eq!(tick, 30);
                heard[slot] = Some(hash);
            }
            (0..3).all(|s| s == me || heard[s] == Some(0xabc0 + s as u64))
        });
    }
}

#[test]
fn a_character_changed_between_races_is_the_one_that_races() {
    let host = net::host(3, &[], "", BUILD);
    let mut ticket = None;
    wait_for(&host, "the lobby to open", |e| match e {
        Event::Open(t) => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    let guest = net::join(ticket.unwrap(), 7, &[], "", BUILD);
    wait_for(&guest, "joining", |e| matches!(e, Event::Joined(_)));
    wait_for(&host, "the guest", |e| matches!(e, Event::PeerJoined(_)));
    std::thread::sleep(Duration::from_secs(2));
    let sessions = [&host, &guest];

    host.start(5, 0, RULES, net::RetailBots::default());
    for session in sessions {
        wait_for(session, "the first start", |e| match e {
            Event::Started { characters, .. } => {
                assert_eq!(characters, [3, 7]);
                true
            }
            _ => false,
        });
    }

    // The race is over, and both pick another racer for the next.
    for session in sessions {
        session.over();
    }
    host.set_character(4);
    guest.set_character(9);
    std::thread::sleep(Duration::from_millis(500));
    host.start(5, 0, RULES, net::RetailBots::default());
    for session in sessions {
        wait_for(session, "the second start", |e| match e {
            Event::Started { characters, .. } => {
                assert_eq!(characters, [4, 9]);
                true
            }
            _ => false,
        });
    }
}

#[test]
fn a_guest_fetches_a_custom_track_from_the_host() {
    let host = net::host(3, &[], "", BUILD);
    let mut ticket = None;
    wait_for(&host, "the lobby to open", |e| match e {
        Event::Open(t) => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    let guest = net::join(ticket.unwrap(), 7, &[], "", BUILD);
    wait_for(&guest, "joining", |e| matches!(e, Event::Joined(_)));
    wait_for(&host, "the guest", |e| matches!(e, Event::PeerJoined(_)));

    // A track bigger than a datagram, so that it takes a stream of its own.
    let bytes: Vec<u8> = (0..700_000u32).map(|i| (i * 31 >> 3) as u8).collect();
    let (track, hash) = (0x8000_1234, 0xabcd_ef01);
    host.provide(track, hash, std::sync::Arc::new(bytes.clone()));

    guest.fetch(track, hash);
    wait_for(&guest, "the track", |e| match e {
        Event::Blob {
            track: t,
            hash: h,
            bytes: got,
        } => {
            assert_eq!((t, h), (track, hash));
            assert!(got == bytes, "the track came through changed");
            true
        }
        _ => false,
    });

    // A track the host does not have, or has under another hash, is said to be missing.
    guest.fetch(track, hash + 1);
    wait_for(
        &guest,
        "the refusal",
        |e| matches!(e, Event::BlobMissing { track: t, hash: h } if t == track && h == hash + 1),
    );
}

#[test]
fn asking_for_a_track_twice_brings_it_once() {
    let host = net::host(3, &[], "", BUILD);
    let mut ticket = None;
    wait_for(&host, "the lobby to open", |e| match e {
        Event::Open(t) => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    let guest = net::join(ticket.unwrap(), 7, &[], "", BUILD);
    wait_for(&guest, "joining", |e| matches!(e, Event::Joined(_)));
    wait_for(&host, "the guest", |e| matches!(e, Event::PeerJoined(_)));

    let bytes: Vec<u8> = (0..700_000u32).map(|i| (i * 31 >> 3) as u8).collect();
    let (track, hash) = (0x8000_1234, 0xabcd_ef01);
    host.provide(track, hash, std::sync::Arc::new(bytes));

    guest.fetch(track, hash);
    guest.fetch(track, hash);
    wait_for(&guest, "the track", |e| matches!(e, Event::Blob { .. }));
    // Neither a second copy nor a refusal follows.
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        for event in guest.poll() {
            assert!(
                !matches!(event, Event::Blob { .. } | Event::BlobMissing { .. }),
                "the second ask was answered"
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_guest_with_another_build_is_turned_away() {
    let host = net::host(3, &[], "", BUILD);
    let mut ticket = None;
    wait_for(&host, "the lobby to open", |e| match e {
        Event::Open(t) => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    let guest = net::join(ticket.unwrap(), 7, &[], "", BUILD + 1);
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut why = None;
    while why.is_none() {
        assert!(Instant::now() < deadline, "the guest was not turned away");
        for event in guest.poll() {
            if let Event::Failed(text) = event {
                why = Some(text);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(why.unwrap().contains("another version"));
}

#[test]
fn a_player_who_leaves_ends_with_the_most_pads_anyone_had() {
    let host = net::host(3, &[], "", BUILD);
    let mut ticket = None;
    wait_for(&host, "the lobby to open", |e| match e {
        Event::Open(t) => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    let first = net::join(ticket.clone().unwrap(), 7, &[], "", BUILD);
    wait_for(&first, "joining", |e| matches!(e, Event::Joined(_)));
    wait_for(&host, "the first peer", |e| {
        matches!(e, Event::PeerJoined(_))
    });
    let second = net::join(ticket.unwrap(), 11, &[], "", BUILD);
    wait_for(&second, "joining", |e| matches!(e, Event::Joined(_)));
    wait_for(&host, "the second peer", |e| {
        matches!(e, Event::PeerJoined(_))
    });
    std::thread::sleep(Duration::from_secs(8));
    host.start(5, 0, RULES, net::RetailBots::default());
    for session in [&host, &first, &second] {
        wait_for(session, "the start", |e| matches!(e, Event::Started { .. }));
        session.ready();
    }
    for session in [&host, &first, &second] {
        wait_for(session, "tick 0", |e| matches!(e, Event::Go));
    }

    // The last guest goes. The host and the other guest hold different amounts of its pads.
    drop(second);
    wait_for(&host, "the host to hear of it", |e| {
        matches!(e, Event::Gone { slot: 2 })
    });
    wait_for(&first, "the guest to hear of it", |e| {
        matches!(e, Event::Gone { slot: 2 })
    });
    let pads: Vec<Pad> = (0..5).map(|t| pad(2, t)).collect();
    host.have(2, 0, pads[..3].to_vec());
    first.have(2, 0, pads.clone());
    for session in [&host, &first] {
        wait_for(session, "the pads to be settled", |e| match e {
            Event::Left {
                slot,
                first,
                pads: got,
            } => {
                assert_eq!((slot, first), (2, 0));
                assert_eq!(got, pads);
                true
            }
            _ => false,
        });
    }
}

#[test]
fn a_player_who_left_the_race_is_not_in_the_lobby_after_it() {
    let host = net::host(3, &[], "", BUILD);
    let mut ticket = None;
    wait_for(&host, "the lobby to open", |e| match e {
        Event::Open(t) => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    let first = net::join(ticket.clone().unwrap(), 7, &[], "", BUILD);
    wait_for(&first, "joining", |e| matches!(e, Event::Joined(_)));
    wait_for(&host, "the first peer", |e| {
        matches!(e, Event::PeerJoined(_))
    });
    let second = net::join(ticket.unwrap(), 11, &[], "", BUILD);
    wait_for(&second, "joining", |e| matches!(e, Event::Joined(_)));
    wait_for(&host, "the second peer", |e| {
        matches!(e, Event::PeerJoined(_))
    });
    std::thread::sleep(Duration::from_secs(8));
    host.start(5, 0, RULES, net::RetailBots::default());
    for session in [&host, &first, &second] {
        wait_for(session, "the start", |e| matches!(e, Event::Started { .. }));
        session.ready();
    }
    for session in [&host, &first, &second] {
        wait_for(session, "tick 0", |e| matches!(e, Event::Go));
    }

    drop(second);
    for session in [&host, &first] {
        wait_for(session, "the departure", |e| {
            matches!(e, Event::Gone { slot: 2 })
        });
    }

    // The race ends: the lobby is the host and the guest who stayed.
    host.over();
    first.over();
    for session in [&host, &first] {
        wait_for(session, "the lobby after the race", |e| match e {
            Event::Lobby { players, .. } => players.len() == 2,
            _ => false,
        });
    }
}

/// Opens a lobby and has `guests` join it, in order, each driving character 7 + its number. Waits
/// until every session sees all of them in the lobby.
fn lobby_of(guests: usize) -> (Session, Vec<Session>) {
    let host = net::host(3, &[], "", BUILD);
    let mut ticket = None;
    wait_for(&host, "the lobby to open", |e| match e {
        Event::Open(t) => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    let guests: Vec<Session> = (0..guests)
        .map(|i| {
            let guest = net::join(ticket.clone().unwrap(), 7 + i as u8, &[], "", BUILD);
            wait_for(&guest, "joining", |e| matches!(e, Event::Joined(_)));
            wait_for(&host, "a peer", |e| matches!(e, Event::PeerJoined(_)));
            guest
        })
        .collect();
    let everyone = guests.len() + 1;
    for session in guests.iter().chain([&host]) {
        wait_for(session, "everyone in the lobby", |e| match e {
            Event::Lobby { players, .. } => players.len() == everyone,
            _ => false,
        });
    }
    // (The players' addresses take a while to be found by id, which migrating needs.)
    std::thread::sleep(Duration::from_secs(8));
    (host, guests)
}

/// The ticket that a session that became the host says the others join with.
fn promoted(session: &Session) -> net::Ticket {
    let mut ticket = None;
    wait_for(session, "becoming the host", |e| match e {
        Event::Promoted { ticket: t, .. } => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    ticket.unwrap()
}

#[test]
fn the_first_guest_hosts_the_lobby_when_the_host_leaves() {
    let (host, guests) = lobby_of(2);
    let [first, second] = <[Session; 2]>::try_from(guests).ok().unwrap();
    drop(host);

    let ticket = promoted(&first);
    wait_for(&second, "following the new host", |e| {
        matches!(e, Event::Joined(id) if id == ticket.id)
    });
    // The lobby is the new host and the guest that followed, in that order.
    for session in [&first, &second] {
        wait_for(session, "the new lobby", |e| match e {
            Event::Lobby { players, .. } => {
                players.len() == 2 && players[0].id == ticket.id && players[0].character == 7
                    && players[1].character == 8
            }
            _ => false,
        });
    }
    // It works as a lobby: the new host starts a race with the guest.
    std::thread::sleep(Duration::from_secs(1));
    first.start(5, 0, RULES, net::RetailBots::default());
    for session in [&first, &second] {
        wait_for(session, "the start", |e| match e {
            Event::Started { characters, .. } => {
                assert_eq!(characters, [7, 8]);
                true
            }
            _ => false,
        });
    }
}

#[test]
fn the_next_guest_hosts_when_the_first_is_gone_as_well() {
    let (host, guests) = lobby_of(3);
    let [first, second, third] = <[Session; 3]>::try_from(guests).ok().unwrap();
    // The heir is gone before it took over, and the guests behind it have to find that out.
    drop(host);
    drop(first);

    let ticket = promoted(&second);
    wait_for(&third, "following the second guest", |e| {
        matches!(e, Event::Joined(id) if id == ticket.id)
    });
    for session in [&second, &third] {
        wait_for(session, "the new lobby", |e| match e {
            Event::Lobby { players, .. } => {
                players.len() == 2 && players[0].id == ticket.id && players[1].character == 9
            }
            _ => false,
        });
    }
}

#[test]
fn the_last_guest_hosts_a_lobby_of_one() {
    let (host, guests) = lobby_of(1);
    let [guest] = <[Session; 1]>::try_from(guests).ok().unwrap();
    drop(host);
    promoted(&guest);
    // (The lobby event that comes with becoming the host is read with that one.)
    guest.set_character(5);
    wait_for(&guest, "the lobby of one", |e| match e {
        Event::Lobby { players, .. } => players.len() == 1,
        _ => false,
    });
}

#[test]
fn the_race_stops_and_the_lobby_goes_on_when_the_host_leaves_it() {
    let (host, guests) = lobby_of(2);
    let [first, second] = <[Session; 2]>::try_from(guests).ok().unwrap();
    host.start(5, 0, RULES, net::RetailBots::default());
    for session in [&host, &first, &second] {
        wait_for(session, "the start", |e| matches!(e, Event::Started { .. }));
        session.ready();
    }
    for session in [&host, &first, &second] {
        wait_for(session, "tick 0", |e| matches!(e, Event::Go));
    }

    drop(host);
    // The race is stopped (not failed) for both, and the first guest hosts the lobby.
    let (mut stopped, mut ticket) = (false, None);
    wait_for(&first, "the race to stop and becoming the host", |e| {
        match e {
            Event::Stopped => stopped = true,
            Event::Promoted { ticket: t, .. } => ticket = Some(t),
            _ => {}
        }
        stopped && ticket.is_some()
    });
    // (The other guest hears of it before it follows the new host.)
    wait_for(&second, "the race to stop", |e| matches!(e, Event::Stopped));
    // The game says the race is over, and the lobby is the new host and the other guest.
    first.over();
    second.over();
    let ticket = ticket.unwrap();
    wait_for(&second, "following the new host", |e| {
        matches!(e, Event::Joined(id) if id == ticket.id)
    });
    wait_for(&first, "the new lobby", |e| match e {
        Event::Lobby { players, .. } => players.len() == 2 && players[0].id == ticket.id,
        _ => false,
    });
}

#[test]
fn every_player_has_one_connection_to_each_other_in_a_race() {
    let (host, guests) = lobby_of(2);
    host.start(5, 0, RULES, net::RetailBots::default());
    let sessions = [&host, &guests[0], &guests[1]];
    for session in sessions {
        wait_for(session, "the start", |e| matches!(e, Event::Started { .. }));
        session.ready();
    }
    for session in sessions {
        wait_for(session, "tick 0", |e| matches!(e, Event::Go));
    }
    // The host's links are the same kind as the guests': one per player, the lobby's connection
    // to the same player not counted twice.
    for session in sessions {
        session.net_info();
        wait_for(session, "the connections", |e| match e {
            Event::NetInfo(peers) => {
                assert_eq!(peers.len(), 2, "{peers:?}");
                assert_ne!(peers[0].id, peers[1].id);
                true
            }
            _ => false,
        });
    }
}

/// The ids of the players of the lobby of `host`, in its order (it asks for the lobby to be told
/// again, and reads that).
fn lobby_ids(host: &Session, players: usize) -> Vec<iroh::EndpointId> {
    host.set_character(3);
    let mut ids = Vec::new();
    wait_for(host, "the lobby", |e| match e {
        Event::Lobby { players: p, .. } if p.len() == players => {
            ids = p.iter().map(|p| p.id).collect();
            true
        }
        _ => false,
    });
    ids
}

/// Waits for the host to say why a handover was turned down.
fn refused(host: &Session, why: &str) {
    wait_for(host, "the handover to be turned down", |e| {
        matches!(&e, Event::Announce(text) if text.contains(why))
    });
}

#[test]
fn the_host_hands_the_lobby_over_to_a_guest() {
    let (host, guests) = lobby_of(2);
    let [first, second] = <[Session; 2]>::try_from(guests).ok().unwrap();
    let ids = lobby_ids(&host, 3);

    // The first guest is the one picked, whatever the order of the lobby.
    host.promote(ids[1]);
    let ticket = promoted(&first);
    assert_eq!(ticket.id, ids[1]);

    // The old host and the other guest follow it, and are told it was no crash.
    for session in [&host, &second] {
        let (mut told, mut joined) = (false, false);
        wait_for(session, "following the new host", |e| {
            match e {
                Event::Announce(text) if text.contains("is now the lobby host") => told = true,
                Event::Joined(id) if id == ticket.id => joined = true,
                _ => {}
            }
            told && joined
        });
    }
    // The lobby is the new host and the two that follow it.
    for (who, session) in [("the new host", &first), ("the other guest", &second), ("the old host", &host)] {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut seen = Vec::new();
        let mut ok = false;
        while !ok && Instant::now() < deadline {
            for event in session.poll() {
                if let Event::Lobby { players, .. } = event {
                    let mut characters: Vec<u8> = players.iter().map(|p| p.character).collect();
                    characters.sort();
                    ok |= players.len() == 3 && players[0].id == ticket.id && characters == [3, 7, 8];
                    seen.push(
                        players
                            .iter()
                            .map(|p| format!("{}:{}", p.id.fmt_short(), p.character))
                            .collect::<Vec<_>>(),
                    );
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            ok,
            "{who} never saw the lobby of three with {} first; it saw {seen:?}",
            ticket.id.fmt_short()
        );
    }
    // It works as a lobby, and the old host is a guest in it: the new host starts the race.
    std::thread::sleep(Duration::from_secs(1));
    first.start(5, 0, RULES, net::RetailBots::default());
    for session in [&first, &second, &host] {
        wait_for(session, "the start", |e| match e {
            Event::Started { characters, .. } => {
                let mut characters = characters;
                characters.sort();
                assert_eq!(characters, [3, 7, 8]);
                true
            }
            _ => false,
        });
    }
}

#[test]
fn a_handover_is_turned_down_for_who_is_not_a_guest_of_the_lobby() {
    let (host, guests) = lobby_of(1);
    let ids = lobby_ids(&host, 2);
    host.promote(ids[0]);
    refused(&host, "host already");
    host.promote(iroh::SecretKey::generate().public());
    refused(&host, "no such player");
    // Nothing happened to the lobby: the guest has not become the host.
    let [guest] = <[Session; 1]>::try_from(guests).ok().unwrap();
    for event in guest.poll() {
        assert!(!matches!(event, Event::Promoted { .. }), "promoted");
    }
}

#[test]
fn a_handover_is_turned_down_in_a_race() {
    let (host, guests) = lobby_of(1);
    let [guest] = <[Session; 1]>::try_from(guests).ok().unwrap();
    let ids = lobby_ids(&host, 2);
    host.start(5, 0, RULES, net::RetailBots::default());
    for session in [&host, &guest] {
        wait_for(session, "the start", |e| matches!(e, Event::Started { .. }));
    }
    host.promote(ids[1]);
    refused(&host, "right now");
    // The guest stays a guest of the host.
    std::thread::sleep(Duration::from_secs(1));
    for event in guest.poll() {
        assert!(
            !matches!(event, Event::Promoted { .. } | Event::Joined(_)),
            "{event:?}"
        );
    }
}

#[test]
fn a_host_alone_has_room_for_many_more_bots() {
    let host = net::host(3, &[], "", BUILD);
    wait_for(&host, "the lobby to open", |e| matches!(e, Event::Open(_)));
    host.set_bots(vec![1; 200]);
    host.start(5, 0, RULES, net::RetailBots::default());
    wait_for(&host, "the start", |e| match e {
        Event::Started { characters, bots, .. } => {
            assert_eq!(characters.len(), net::MAX_KARTS_ALONE);
            assert_eq!(bots, net::MAX_KARTS_ALONE - 1);
            true
        }
        _ => false,
    });
}

#[test]
fn a_host_can_make_room_for_more_karts_and_its_guests_are_told() {
    let host = net::host(3, &[], "", BUILD);
    let mut ticket = None;
    wait_for(&host, "the lobby to open", |e| match e {
        Event::Open(t) => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    let guest = net::join(ticket.unwrap(), 7, &[], "", BUILD);
    host.set_slots(net::Slots::new(16));
    wait_for(&guest, "the lobby's slots", |e| match e {
        Event::Lobby { slots, players, .. } => slots.get() == net::MAX_SLOTS && players.len() == 2,
        _ => false,
    });
    host.set_bots(vec![1; 200]);
    host.start(5, 0, RULES, net::RetailBots::default());
    for session in [&host, &guest] {
        wait_for(session, "the start", |e| match e {
            Event::Started { characters, bots, .. } => {
                assert_eq!(characters.len(), net::MAX_SLOTS);
                assert_eq!(bots, net::MAX_SLOTS - 2);
                true
            }
            _ => false,
        });
    }
}

/// The lobby of `host` as told to `session` has players with these numbers of extras.
fn wait_for_extras(session: &Session, what: &str, want: &[usize]) {
    wait_for(session, what, |e| match e {
        Event::Lobby { players, .. } => {
            players.iter().map(|p| p.extras.len()).collect::<Vec<_>>() == want
        }
        _ => false,
    });
}

#[test]
fn every_player_takes_a_slot_and_the_ones_with_none_are_turned_away() {
    let host = net::host(3, &[1, 1, 1], "", BUILD);
    let mut ticket = None;
    wait_for(&host, "the lobby to open", |e| match e {
        Event::Open(t) => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    let ticket = ticket.unwrap();
    // 4 and 2 of the 8.
    let guest = net::join(ticket.clone(), 7, &[2], "", BUILD);
    wait_for_extras(&host, "the guest", &[3, 1]);

    // Three do not fit in the two that are left, whole or in part.
    let crowd = net::join(ticket.clone(), 8, &[2, 2], "", BUILD);
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut why = None;
    while why.is_none() {
        assert!(Instant::now() < deadline, "they were not turned away");
        for event in crowd.poll() {
            if let Event::Failed(text) = event {
                why = Some(text);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(why.unwrap(), net::no_room(2));

    // Nor three more at a machine that is in, which stays as it was; two do.
    let refused = |e| matches!(e, Event::NoRoom { free: 2, spectator: false });
    guest.set_extras(&[2, 4, 5, 6]);
    wait_for(&guest, "the guest's refusal", refused);
    host.set_extras(&[1; 6]);
    wait_for(&host, "the host's refusal", refused);
    guest.set_extras(&[2, 4, 5]);
    wait_for_extras(&host, "the guest's extras", &[3, 3]);

    // A spectator needs no slot, until it drives.
    let watcher = net::spectate(ticket, "", BUILD);
    wait_for(&watcher, "the lobby", |e| matches!(e, Event::Lobby { .. }));
    watcher.set_spectator(false);
    wait_for(&watcher, "the watcher's refusal", |e| {
        matches!(e, Event::NoRoom { free: 0, spectator: true })
    });
    // Another player at the host's gone, there is one.
    host.set_extras(&[1, 1]);
    wait_for_extras(&watcher, "the free slot", &[2, 3]);
    watcher.set_spectator(false);
    wait_for_extras(&host, "the watcher to drive", &[2, 3, 0]);
}

#[test]
fn the_slots_do_not_go_below_the_players() {
    let host = net::host(3, &[1; 7], "", BUILD);
    let mut ticket = None;
    host.set_slots(net::Slots::new(16));
    wait_for(&host, "the lobby to open", |e| match e {
        Event::Open(t) => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    let _guest = net::join(ticket.unwrap(), 7, &[], "", BUILD);
    wait_for_extras(&host, "the guest", &[7, 0]);
    host.set_slots(net::Slots::new(8));
    wait_for(&host, "the refusal", |e| matches!(e, Event::Announce(_)));
    host.set_extras(&[1; 6]);
    wait_for(&host, "the lobby as big as before", |e| match e {
        Event::Lobby { slots, .. } => slots.get() == 16,
        _ => false,
    });
}

#[test]
fn the_hosts_bots_fill_the_race_and_their_pads_reach_the_guests() {
    let host = net::host(3, &[], "", BUILD);
    let mut ticket = None;
    wait_for(&host, "the lobby to open", |e| match e {
        Event::Open(t) => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    let guest = net::join(ticket.unwrap(), 7, &[], "", BUILD);
    wait_for(&guest, "joining", |e| matches!(e, Event::Joined(_)));
    wait_for(&host, "the guest", |e| matches!(e, Event::PeerJoined(_)));
    std::thread::sleep(Duration::from_secs(2));
    let sessions = [&host, &guest];
    for s in sessions {
        s.poll();
    }
    // More characters than it takes: the race is filled up to `MAX_PLAYERS`, no further.
    host.set_bots((0..10).collect());
    host.start(5, 0, RULES, net::RetailBots::default());
    let players = net::MAX_PLAYERS;
    let bots = players - 2;
    for (i, session) in sessions.into_iter().enumerate() {
        wait_for(session, "the start", |e| match e {
            Event::Started {
                slot,
                characters,
                players: roster,
                bots: b,
                ..
            } => {
                assert_eq!(slot, i);
                assert_eq!(b, bots);
                assert_eq!(characters.len(), players);
                assert_eq!(characters[..2], [3, 7]);
                assert_eq!(characters[2..], (0..bots as u8).collect::<Vec<_>>());
                // (The bots are the host's.)
                assert!(roster[2..].iter().all(|&id| id == roster[0]));
                true
            }
            _ => false,
        });
        session.ready();
    }
    let mut early: [Vec<(usize, u32, Vec<Pad>)>; 2] = Default::default();
    for (i, session) in sessions.into_iter().enumerate() {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut go = false;
        while !go {
            assert!(Instant::now() < deadline, "timed out waiting for tick 0");
            for event in session.poll() {
                match event {
                    Event::Go => go = true,
                    Event::Pads { slot, first, pads } => early[i].push((slot, first, pads)),
                    Event::Failed(why) => panic!("tick 0: failed: {why}"),
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    // The host makes its bots' pads with its own, and the guest gets every one of them in order;
    // the host gets only the guest's.
    let mut got = [[0u32; net::MAX_PLAYERS]; 2];
    let mut made = 0;
    let deadline = Instant::now() + Duration::from_secs(40);
    let done = |got: &[[u32; net::MAX_PLAYERS]; 2]| {
        got[0][1] >= 60 && (0..players).all(|s| s == 1 || got[1][s] >= 60)
    };
    while !done(&got) {
        assert!(Instant::now() < deadline, "stalled at {got:?}");
        if made < 90 {
            host.bot_input((2..players).map(|slot| pad(slot, made)).collect());
            host.input(pad(0, made));
            guest.input(pad(1, made));
        }
        for (me, session) in sessions.into_iter().enumerate() {
            let events = std::mem::take(&mut early[me])
                .into_iter()
                .map(|(slot, first, pads)| Event::Pads { slot, first, pads })
                .chain(session.poll());
            for event in events {
                if let Event::Pads { slot, first, pads } = event {
                    assert_ne!(slot, me);
                    assert!(me == 1 || slot == 1, "the host got pads of {slot}");
                    assert_eq!(first, got[me][slot], "pads of {slot} for {me} out of order");
                    for (i, p) in pads.iter().enumerate() {
                        assert_eq!(*p, pad(slot, first + i as u32));
                    }
                    got[me][slot] += pads.len() as u32;
                }
            }
        }
        made += 1;
        std::thread::sleep(Duration::from_millis(33));
    }
}

#[test]
fn retail_bots_take_the_place_of_the_hosts_bots_and_fill_up_to_max_players() {
    let host = net::host(3, &[], "", BUILD);
    let mut ticket = None;
    wait_for(&host, "the lobby to open", |e| match e {
        Event::Open(t) => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    let guest = net::join(ticket.unwrap(), 7, &[], "", BUILD);
    wait_for(&guest, "joining", |e| matches!(e, Event::Joined(_)));
    wait_for(&host, "the guest", |e| matches!(e, Event::PeerJoined(_)));
    std::thread::sleep(Duration::from_secs(2));
    let sessions = [&host, &guest];
    for s in sessions {
        s.poll();
    }
    // Brain bots asked for too, and more retail ones than there is room for: a race has one kind,
    // the retail ones, as many as fit.
    host.set_bots((0..10).collect());
    let retail = net::RetailBots {
        characters: (0..10).collect(),
        difficulty: 0xa0,
        cup: false,
    };
    host.start(5, 0, RULES, retail);
    for (i, session) in sessions.into_iter().enumerate() {
        wait_for(session, "the start", |e| match e {
            Event::Started {
                slot,
                characters,
                players,
                bots,
                retail,
                ..
            } => {
                assert_eq!(slot, i);
                assert_eq!(bots, 0);
                assert_eq!(characters, [3, 7]);
                assert_eq!(players.len(), 2);
                assert_eq!(retail.characters, (0..6).collect::<Vec<u8>>());
                assert_eq!(retail.difficulty, 0xa0);
                true
            }
            _ => false,
        });
    }
}

#[test]
fn extra_players_take_slots_and_their_pads_reach_everyone() {
    let host = net::host(3, &[5], "", BUILD);
    let mut ticket = None;
    wait_for(&host, "the lobby to open", |e| match e {
        Event::Open(t) => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    let guest = net::join(ticket.unwrap(), 7, &[8, 9], "", BUILD);
    wait_for(&guest, "joining", |e| matches!(e, Event::Joined(_)));
    wait_for(&host, "the guest", |e| matches!(e, Event::PeerJoined(_)));
    std::thread::sleep(Duration::from_secs(2));
    let sessions = [&host, &guest];
    for s in sessions {
        s.poll();
    }
    host.start(5, 0, RULES, net::RetailBots::default());
    // Host, guest, the host's extra, then the guest's.
    let locals = [vec![0, 2], vec![1, 3, 4]];
    for (i, session) in sessions.into_iter().enumerate() {
        wait_for(session, "the start", |e| match e {
            Event::Started { slot, locals: mine, characters, players, .. } => {
                assert_eq!(characters, [3, 7, 5, 8, 9]);
                assert_eq!(players.len(), 5);
                assert_eq!(slot, i);
                assert_eq!(mine, locals[i]);
                true
            }
            _ => false,
        });
        session.ready();
    }
    let mut early: [Vec<(usize, u32, Vec<Pad>)>; 2] = Default::default();
    for (i, session) in sessions.into_iter().enumerate() {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut go = false;
        while !go {
            assert!(Instant::now() < deadline, "timed out waiting for tick 0");
            for event in session.poll() {
                match event {
                    Event::Go => go = true,
                    Event::Pads { slot, first, pads } => early[i].push((slot, first, pads)),
                    Event::Failed(why) => panic!("tick 0: failed: {why}"),
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    // Each makes the pads of all its slots, and gets those of the other's, in order.
    let mut got = [[0u32; 5]; 2];
    let mut made = 0;
    let deadline = Instant::now() + Duration::from_secs(40);
    let done = |got: &[[u32; 5]; 2]| (0..5).all(|s| locals[0].contains(&s) || got[0][s] >= 60)
        && (0..5).all(|s| locals[1].contains(&s) || got[1][s] >= 60);
    while !done(&got) {
        assert!(Instant::now() < deadline, "stalled at {got:?}");
        if made < 90 {
            host.extra_input(vec![pad(2, made)]);
            host.input(pad(0, made));
            guest.extra_input(vec![pad(3, made), pad(4, made)]);
            guest.input(pad(1, made));
        }
        for (me, session) in sessions.into_iter().enumerate() {
            let events = std::mem::take(&mut early[me])
                .into_iter()
                .map(|(slot, first, pads)| Event::Pads { slot, first, pads })
                .chain(session.poll());
            for event in events {
                if let Event::Pads { slot, first, pads } = event {
                    assert!(!locals[me].contains(&slot), "{me} got its own pads of {slot}");
                    assert_eq!(first, got[me][slot], "pads of {slot} for {me} out of order");
                    for (i, p) in pads.iter().enumerate() {
                        assert_eq!(*p, pad(slot, first + i as u32));
                    }
                    got[me][slot] += pads.len() as u32;
                }
            }
        }
        made += 1;
        std::thread::sleep(Duration::from_millis(33));
    }
}

#[test]
fn extras_changed_in_the_lobby_are_the_ones_that_race_unless_characters_are_fixed() {
    let host = net::host(3, &[5], "", BUILD);
    let mut ticket = None;
    wait_for(&host, "the lobby to open", |e| match e {
        Event::Open(t) => {
            ticket = Some(t);
            true
        }
        _ => false,
    });
    let guest = net::join(ticket.unwrap(), 7, &[8], "", BUILD);
    wait_for(&guest, "joining", |e| matches!(e, Event::Joined(_)));
    wait_for(&host, "the guest", |e| matches!(e, Event::PeerJoined(_)));
    std::thread::sleep(Duration::from_secs(2));
    let sessions = [&host, &guest];

    // Both change their extras' racers: the host's and the guest's.
    host.set_extras(&[10]);
    guest.set_extras(&[11]);
    std::thread::sleep(Duration::from_millis(500));
    // With the characters fixed, a change is not taken, nor one of how many they are.
    host.lock_characters(true);
    std::thread::sleep(Duration::from_millis(500));
    guest.set_extras(&[12, 1]);
    host.set_extras(&[13, 1]);
    std::thread::sleep(Duration::from_millis(500));
    host.start(5, 0, RULES, net::RetailBots::default());
    for session in sessions {
        wait_for(session, "the start", |e| match e {
            Event::Started { characters, .. } => {
                assert_eq!(characters, [3, 7, 10, 11]);
                true
            }
            _ => false,
        });
    }
}
