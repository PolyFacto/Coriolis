//! Arriving, leaving, falling silent, and servers that refuse.

use std::net::{Ipv4Addr, SocketAddr};
use std::thread;
use std::time::{Duration, Instant};

use coriolis_net::{
    ClientConnection, ConnectionFailure, ConnectionSettings, ConnectionState, PeerAddress,
    RefusalReason, ServerMessage, UdpTransport, Version,
};
use coriolis_server::{BUILT_IN_SHOOTING, NoRules, Server, ServerSettings};

use crate::common::{
    NORTH, Raid, STEP, connection_settings, facing, server_config, shipped_settings, test_ground,
    walking,
};

/// Width of a character, in metres.
const CHARACTER_WIDTH: f32 = 0.6;

#[test]
fn two_players_see_each_other_at_different_start_points() {
    let mut raid = Raid::new("arrival");
    let mut first = raid.join();
    let mut second = raid.join();
    raid.step(&mut [(&mut first, facing(NORTH)), (&mut second, facing(NORTH))]);
    assert_ne!(first.id, second.id);
    assert_eq!(raid.server.player_count(), 2);
    for player in [&first, &second] {
        assert_eq!(player.seen().len(), 2);
        assert_eq!(player.sees(first.id), first.sees(first.id));
    }
    let apart = first
        .own()
        .state
        .position
        .distance(second.own().state.position);
    assert!(apart > CHARACTER_WIDTH, "{apart}");
    // The first player is where a lone player has always started.
    let start = first.own().state.position;
    assert!((start.x).abs() < 1e-6 && (start.y + 3.5).abs() < 1e-6);
}

#[test]
fn sixteen_players_arriving_together_all_get_a_place_of_their_own() {
    let mut raid = Raid::new("crowd");
    let mut connections: Vec<ClientConnection> = (0..16)
        .map(|_| raid.connection(connection_settings()))
        .collect();
    let mut received: Vec<Vec<ServerMessage>> = vec![Vec::new(); connections.len()];
    for _ in 0..6 {
        for (connection, messages) in connections.iter_mut().zip(&mut received) {
            messages.extend(connection.poll(raid.now));
        }
        raid.now += STEP;
        raid.server.step(raid.now);
    }
    let mut players: Vec<_> = connections
        .into_iter()
        .zip(received)
        .map(|(mut connection, mut messages)| {
            messages.extend(connection.poll(raid.now));
            Raid::player(connection, messages)
        })
        .collect();
    let mut stepping: Vec<_> = players
        .iter_mut()
        .map(|player| (player, facing(NORTH)))
        .collect();
    raid.step(&mut stepping);

    assert_eq!(raid.server.player_count(), 16);
    let seen = players[0].seen();
    assert_eq!(seen.len(), 16);
    for (index, first) in seen.iter().enumerate() {
        for second in &seen[index + 1..] {
            let apart = first.state.position.distance(second.state.position);
            assert!(apart > CHARACTER_WIDTH, "{apart}");
        }
    }
}

#[test]
fn a_player_who_closes_disappears_from_the_others_at_once() {
    let mut raid = Raid::new("departure");
    let mut staying = raid.join();
    let mut leaving = raid.join();
    raid.step(&mut [(&mut staying, facing(NORTH)), (&mut leaving, facing(NORTH))]);
    assert!(staying.sees(leaving.id).is_some());

    leaving.connection.close(raid.now);
    raid.step(&mut [(&mut staying, facing(NORTH))]);
    assert!(staying.sees(leaving.id).is_none());
    assert_eq!(raid.server.player_count(), 1);
}

#[test]
fn a_silent_player_stops_then_disappears_after_the_timeout() {
    let mut raid = Raid::new("silence");
    let mut watching = raid.join();
    let mut crashing = raid.join();
    raid.run(
        &mut [
            (&mut watching, facing(NORTH)),
            (&mut crashing, walking(NORTH)),
        ],
        0.5,
    );
    assert!(watching.sees(crashing.id).unwrap().state.horizontal_speed() > 3.0);

    // The client crashes with its key held: nothing more comes from it.
    raid.run(&mut [(&mut watching, facing(NORTH))], 1.0);
    let frozen = *watching.sees(crashing.id).unwrap();
    assert!(frozen.state.horizontal_speed() < 0.01);
    raid.run(&mut [(&mut watching, facing(NORTH))], 3.0);
    let still_there = watching.sees(crashing.id).unwrap().state.position;
    assert!(still_there.distance(frozen.state.position) < 1e-4);
    raid.run(&mut [(&mut watching, facing(NORTH))], 1.5);
    assert!(watching.sees(crashing.id).is_none());
    assert_eq!(raid.server.player_count(), 1);
}

#[test]
fn a_player_who_comes_back_gets_a_new_character_at_a_start_point() {
    let mut raid = Raid::new("return");
    let mut player = raid.join();
    let start = player.own().state.position;
    raid.run(&mut [(&mut player, walking(NORTH))], 1.0);
    assert!(player.own().state.position.distance(start) > 2.0);
    player.connection.close(raid.now);

    let player = raid.join();
    assert!(player.own().state.position.distance(start) < 0.01);
}

#[test]
fn a_full_server_refuses_the_next_player_and_says_why() {
    let settings = ServerSettings {
        max_players: 2,
        ..shipped_settings()
    };
    let mut raid = Raid::with("full", settings, test_ground());
    let _first = raid.join();
    let _second = raid.join();
    let mut third = raid.connection(connection_settings());
    raid.settle(&mut third);
    assert_eq!(
        *third.state(),
        ConnectionState::Failed(ConnectionFailure::Refused(RefusalReason::ServerFull))
    );
    assert_eq!(raid.server.player_count(), 2);
}

#[test]
fn a_client_of_another_version_is_refused_and_told_so() {
    let mut raid = Raid::new("version");
    let mut other = raid.connection(ConnectionSettings {
        version: Version {
            build: "0.0.0-other".to_owned(),
            ..Version::current()
        },
        ..connection_settings()
    });
    raid.settle(&mut other);
    let ConnectionState::Failed(ConnectionFailure::Refused(reason)) = other.state() else {
        panic!("the client should have been refused, not {}", other.state());
    };
    assert_eq!(
        *reason,
        RefusalReason::VersionMismatch {
            server: Version::current()
        }
    );
    assert!(reason.to_string().contains("another version"));
    assert_eq!(raid.server.player_count(), 0);
}

#[test]
fn a_client_of_an_earlier_step_is_refused() {
    /// Versions of the packet formats before snapshots acknowledged
    /// intents (step 3a), before shooting (step 3b), before intents said
    /// which moment the client displays (step 4a), before the server named
    /// its scene (step 4b), before it said what it collides against
    /// (step 5a), before rounds went through matter (step 6a), before the
    /// server said what may be left out of the picture (step 6b), before
    /// levels of detail cross-faded (step 7), then before the server kept
    /// the world's clock and sent the lighting values (step 9), and before
    /// those values held the shadows of the sun and the moon and sky
    /// occlusion (step 9, second branch), and before the server set the
    /// switches of lights and those values held their shadows (step 9,
    /// third branch), and before those values held an eye adapting apart
    /// to light and darkness, its measure at night and the ceiling of the
    /// bloom (step 9, night exposure), the temporal anti-aliasing (step 9,
    /// fourth branch), the share of each new frame on a still pixel and the
    /// history of sky occlusion (fix of the shadows of step 9), and before
    /// they held the probes of indirect light and the switch of sky
    /// occlusion (step 10, first branch).
    const EARLIER_PROTOCOLS: [u16; 15] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    let mut raid = Raid::new("version_earlier");
    for protocol in EARLIER_PROTOCOLS {
        let mut old = raid.connection(ConnectionSettings {
            version: Version {
                protocol,
                ..Version::current()
            },
            ..connection_settings()
        });
        raid.settle(&mut old);
        assert!(matches!(
            old.state(),
            ConnectionState::Failed(ConnectionFailure::Refused(
                RefusalReason::VersionMismatch { .. }
            ))
        ));
        assert_eq!(raid.server.player_count(), 0);
    }
}

#[test]
fn clients_notice_a_server_that_stopped() {
    let mut raid = Raid::new("stopped");
    let mut player = raid.join();
    // The server stops stepping; the client keeps sending into the void.
    for _ in 0..4 * 60 {
        raid.now += STEP;
        player.send(facing(NORTH), raid.now);
        player.receive(raid.now);
    }
    assert_eq!(*player.connection.state(), ConnectionState::Lost);
}

#[test]
fn a_server_and_a_client_talk_over_real_udp_on_the_loopback_address() {
    const PATIENCE: Duration = Duration::from_secs(20);
    let transport = UdpTransport::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    let server_address = transport.local_address().unwrap();
    let (config, ..) = server_config(
        "udp",
        shipped_settings(),
        test_ground(),
        Box::new(NoRules),
        BUILT_IN_SHOOTING,
    );
    let mut server = Server::new(Box::new(transport), config).unwrap();
    let mut connection = ClientConnection::connect(
        Box::new(UdpTransport::bind_to_reach(server_address).unwrap()),
        PeerAddress::Udp(server_address),
        connection_settings(),
        Instant::now(),
    )
    .unwrap();

    let start = Instant::now();
    let mut has_values = false;
    let mut has_itself = false;
    while !(has_values && has_itself) {
        assert!(
            start.elapsed() < PATIENCE,
            "still {} after {PATIENCE:?}",
            connection.state()
        );
        let now = Instant::now();
        server.step(now);
        for message in connection.poll(now) {
            match (message, connection.state()) {
                (ServerMessage::Tuning { .. }, _) => has_values = true,
                (ServerMessage::Snapshot(snapshot), ConnectionState::Connected { player, .. }) => {
                    has_itself |= snapshot.players.iter().any(|seen| seen.player == *player);
                }
                _ => {}
            }
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(server.player_count(), 1);
}
