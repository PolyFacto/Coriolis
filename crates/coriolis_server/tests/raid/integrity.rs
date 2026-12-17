//! What a client cannot do to a server: crash it, move faster than the
//! simulation, or lose a key press to a lost packet.

use coriolis_net::{ClientMessage, Transport};
use coriolis_sim::character::{Locomotion, MovementIntent, Stance};

use crate::common::{EAST, NORTH, Raid, facing, walking};

/// First bytes of every packet of the protocol.
const PROTOCOL_START: &[u8] = b"CORI";

/// A sequence of numbers that looks random and is the same on every run.
fn noise(seed: u32) -> impl Iterator<Item = u8> {
    let mut state = seed;
    std::iter::repeat_with(move || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state.to_le_bytes()[3]
    })
}

#[test]
fn garbage_never_crashes_the_server_nor_disturbs_its_players() {
    let mut raid = Raid::new("garbage");
    let mut player = raid.join();
    let mut attacker = raid.network.endpoint();
    let start = player.own().state.position;
    for seed in 0..120_u32 {
        // Random bytes, then the same bytes behind a valid start so that
        // they reach deeper into the reading code, as every kind of packet.
        let length = usize::try_from(seed * 11).unwrap();
        let garbage: Vec<u8> = noise(seed).take(length).collect();
        attacker.send(raid.server_address, &garbage);
        for kind in 0..=8 {
            let mut packet = PROTOCOL_START.to_vec();
            packet.push(kind);
            packet.extend(&garbage);
            attacker.send(raid.server_address, &packet);
            packet.resize(128, 0);
            attacker.send(raid.server_address, &packet);
        }
        attacker.send(raid.server_address, &[]);
        raid.step(&mut [(&mut player, walking(NORTH))]);
    }
    assert_eq!(raid.server.player_count(), 1);
    let walked = player.own().state.position.y - start.y;
    assert!((walked - 7.6).abs() < 0.3, "{walked}");
}

#[test]
fn an_impossible_intent_is_ignored() {
    let mut raid = Raid::new("impossible");
    let mut player = raid.join();
    let start = player.own().state.position;
    for forward in [50.0, f32::NAN, f32::INFINITY, -1.5] {
        let impossible = MovementIntent {
            forward,
            ..facing(NORTH)
        };
        for _ in 0..30 {
            player.send(impossible, raid.now);
            raid.advance(&mut [(&mut player, impossible)]);
        }
    }
    assert_eq!(raid.server.player_count(), 1);
    assert!(player.own().state.position.distance(start) < 0.01);
}

#[test]
fn sending_intents_faster_does_not_move_faster() {
    let mut raid = Raid::new("faster");
    let mut honest = raid.join();
    let mut cheater = raid.join();
    let starts = [honest.own().state.position, cheater.own().state.position];
    for _ in 0..90 {
        // The cheater sends the keys of three steps during each step.
        for _ in 0..2 {
            cheater.send(walking(NORTH), raid.now);
        }
        raid.step(&mut [
            (&mut honest, walking(NORTH)),
            (&mut cheater, walking(NORTH)),
        ]);
    }
    let honest_distance = honest.own().state.position.y - starts[0].y;
    let cheater_distance = cheater.own().state.position.y - starts[1].y;
    assert!(honest_distance > 4.0, "{honest_distance}");
    assert!(
        cheater_distance <= honest_distance + 0.01,
        "{cheater_distance} against {honest_distance}"
    );
}

#[test]
fn a_lost_packet_does_not_lose_a_jump() {
    let mut raid = Raid::new("lost_jump");
    let mut player = raid.join();
    raid.run(&mut [(&mut player, facing(NORTH))], 0.2);
    let jump = MovementIntent {
        jump: true,
        ..facing(NORTH)
    };
    // The packet that first carries the jump never arrives.
    let _lost = player.next_message(jump);
    raid.advance(&mut [(&mut player, jump)]);
    assert_eq!(player.own().state.locomotion, Locomotion::Grounded);
    raid.step(&mut [(&mut player, facing(NORTH))]);
    raid.step(&mut [(&mut player, facing(NORTH))]);
    assert_eq!(player.own().state.locomotion, Locomotion::Airborne);
}

#[test]
fn two_lost_packets_in_a_row_do_not_lose_a_stance_key() {
    let mut raid = Raid::new("lost_crouch");
    let mut player = raid.join();
    raid.run(&mut [(&mut player, facing(NORTH))], 0.2);
    let crouch = MovementIntent {
        toggle_crouch: true,
        ..facing(NORTH)
    };
    let _lost = player.next_message(crouch);
    raid.advance(&mut [(&mut player, crouch)]);
    let _lost_too = player.next_message(facing(NORTH));
    raid.advance(&mut [(&mut player, crouch)]);
    raid.run(&mut [(&mut player, facing(NORTH))], 0.5);
    let stance = player.own().state.stance;
    assert_eq!(stance.goal(), Stance::Crouched);
    assert!(stance.is_settled());
}

#[test]
fn a_client_cannot_speak_for_another() {
    let mut raid = Raid::new("impersonation");
    let mut victim = raid.join();
    let mut attacker = raid.join();
    let start = victim.own().state.position;
    // The attacker is a real player: all it can do is send its own intents,
    // which only ever move its own character.
    raid.run(
        &mut [(&mut victim, facing(NORTH)), (&mut attacker, walking(EAST))],
        1.0,
    );
    assert!(victim.own().state.position.distance(start) < 0.01);
    // When it says it leaves, it is the one who leaves.
    attacker
        .connection
        .send(ClientMessage::Disconnect, raid.now);
    raid.step(&mut [(&mut victim, facing(NORTH))]);
    assert!(victim.sees(victim.id).is_some());
    assert!(victim.sees(attacker.id).is_none());
}
