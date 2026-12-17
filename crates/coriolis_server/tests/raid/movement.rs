//! What the server does with the characters: blocking, placing, recovering.

use coriolis_core::math::ViewAngles;
use coriolis_server::ServerSettings;
use coriolis_sim::character::MovementIntent;

use crate::common::{
    EAST, NORTH, Raid, WEST, facing, lone_platform, shipped_settings, test_ground, walking,
};

/// Width of a character, in metres.
const CHARACTER_WIDTH: f32 = 0.6;

#[test]
fn players_block_each_other_on_the_server() {
    let mut raid = Raid::new("blocking");
    // The first two start points are side by side, one metre apart along X.
    let mut east = raid.join();
    let mut west = raid.join();
    raid.run(
        &mut [(&mut east, walking(WEST)), (&mut west, walking(EAST))],
        2.0,
    );
    let (east_x, west_x) = (east.own().state.position.x, west.own().state.position.x);
    assert!(east_x - west_x >= CHARACTER_WIDTH, "{east_x} and {west_x}");
    assert!(east_x - west_x < CHARACTER_WIDTH + 0.05);
    // Both clients are told the same thing.
    assert_eq!(east.sees(west.id), west.sees(west.id));
}

#[test]
fn everyone_sees_where_a_player_looks_and_how_they_stand() {
    let mut raid = Raid::new("looking");
    let mut watching = raid.join();
    let mut looking = raid.join();
    let view = ViewAngles::new(1.2, -0.4);
    let intent = MovementIntent {
        view,
        toggle_prone: true,
        ..MovementIntent::default()
    };
    raid.step(&mut [(&mut watching, facing(NORTH)), (&mut looking, intent)]);
    let held = MovementIntent {
        view,
        ..MovementIntent::default()
    };
    raid.run(
        &mut [(&mut watching, facing(NORTH)), (&mut looking, held)],
        1.2,
    );
    let seen = watching.sees(looking.id).unwrap();
    assert_eq!(seen.view, view);
    assert!(seen.state.stance.is_settled());
    assert!(seen.state.capsule(raid.server.tuning()).height < 1.0);
}

#[test]
fn a_newcomer_is_told_which_way_it_was_put() {
    let mut raid = Raid::with("placement", shipped_settings(), lone_platform());
    let player = raid.join();
    let placement = player.snapshot.as_ref().unwrap().placement;
    assert_eq!(placement.count, 0);
    assert_eq!(placement.view, ViewAngles::new(1.0, 0.0));
}

#[test]
fn returning_to_start_is_decided_by_the_server() {
    let mut raid = Raid::new("return_request");
    let mut player = raid.join();
    let start = player.own().state.position;
    raid.run(&mut [(&mut player, walking(NORTH))], 1.0);
    assert!(player.own().state.position.distance(start) > 2.0);

    player.return_requests += 1;
    raid.step(&mut [(&mut player, walking(NORTH))]);
    raid.step(&mut [(&mut player, facing(NORTH))]);
    assert!(player.own().state.position.distance(start) < 0.2);
    assert_eq!(player.snapshot.as_ref().unwrap().placement.count, 1);
    // The request is made once, however many packets repeat it.
    raid.run(&mut [(&mut player, facing(NORTH))], 0.5);
    assert_eq!(player.snapshot.as_ref().unwrap().placement.count, 1);
}

#[test]
fn returning_to_start_goes_to_a_free_start_point() {
    let mut raid = Raid::new("return_taken");
    let mut first = raid.join();
    let start = first.own().state.position;
    raid.run(&mut [(&mut first, walking(NORTH))], 1.0);
    // Someone else now stands where the first player started.
    let mut second = raid.join();
    raid.run(
        &mut [(&mut first, facing(NORTH)), (&mut second, walking(EAST))],
        0.3,
    );
    assert!(second.own().state.position.distance(start) < 1.0);

    first.return_requests += 1;
    raid.run(
        &mut [(&mut first, facing(NORTH)), (&mut second, facing(NORTH))],
        0.1,
    );
    let apart = first
        .own()
        .state
        .position
        .distance(second.own().state.position);
    assert!(apart > CHARACTER_WIDTH, "{apart}");
    assert!((first.own().state.position.y - start.y).abs() < 0.01);
}

#[test]
fn a_server_can_refuse_development_requests() {
    let settings = ServerSettings {
        allow_development_requests: false,
        ..shipped_settings()
    };
    let mut raid = Raid::with("no_requests", settings, test_ground());
    let mut player = raid.join();
    let start = player.own().state.position;
    raid.run(&mut [(&mut player, walking(NORTH))], 1.0);
    player.return_requests += 1;
    raid.run(&mut [(&mut player, facing(NORTH))], 0.5);
    assert!(player.own().state.position.distance(start) > 2.0);
    assert_eq!(player.snapshot.as_ref().unwrap().placement.count, 0);
}

#[test]
fn a_character_that_falls_out_of_the_scene_is_put_back_at_a_start_point() {
    let mut raid = Raid::with("fall", shipped_settings(), lone_platform());
    let mut player = raid.join();
    let mut lowest = 0.0_f32;
    let mut has_fallen = false;
    for _ in 0..4 * 60 {
        raid.step(&mut [(&mut player, walking(NORTH))]);
        let height = player.own().state.position.z;
        lowest = lowest.min(height);
        has_fallen |= height < -1.0;
        if has_fallen && height > -0.5 {
            break;
        }
    }
    assert!(has_fallen, "the character never left the platform");
    assert!(lowest > -5.5, "{lowest}");
    let state = player.own().state;
    assert!(
        state.position.truncate().length() < 0.2,
        "{}",
        state.position
    );
    assert!(state.velocity.length() < 4.5);
    assert_eq!(player.snapshot.as_ref().unwrap().placement.count, 1);
}
