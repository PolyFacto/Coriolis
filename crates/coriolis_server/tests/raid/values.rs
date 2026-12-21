//! Movement, shooting, visibility and lighting values: the server reads them
//! and hands them to its clients.

use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use coriolis_core::data::parse_record;
use coriolis_server::{
    BUILT_IN_LIGHTING, BUILT_IN_MOVEMENT, BUILT_IN_SHOOTING, BUILT_IN_VISIBILITY,
};
use coriolis_sim::{LightingTuning, MovementTuning, ShootingTuning, VisibilityTuning};

use crate::common::{NORTH, Player, Raid, facing, walking};

/// Longest wait for a saved file to reach the clients. The engine's promise
/// is under a second; the tests allow more so a busy machine does not fail
/// them.
const PATIENCE: Duration = Duration::from_secs(15);

/// Pause between two steps while waiting for the file to be noticed.
const POLL_INTERVAL: Duration = Duration::from_millis(5);

fn shipped() -> MovementTuning {
    parse_record(BUILT_IN_MOVEMENT).unwrap()
}

fn shipped_shooting() -> ShootingTuning {
    parse_record(BUILT_IN_SHOOTING).unwrap()
}

fn shipped_visibility() -> VisibilityTuning {
    parse_record(BUILT_IN_VISIBILITY).unwrap()
}

fn shipped_lighting() -> LightingTuning {
    parse_record(BUILT_IN_LIGHTING).unwrap()
}

/// Steps the raid in real time until `done` holds; panics when it takes
/// too long.
fn step_until(raid: &mut Raid, player: &mut Player, done: impl Fn(&Raid, &Player) -> bool) {
    let start = Instant::now();
    while !done(raid, player) {
        assert!(start.elapsed() < PATIENCE, "the file was not applied");
        thread::sleep(POLL_INTERVAL);
        raid.step(&mut [(&mut *player, facing(NORTH))]);
    }
}

#[test]
fn a_client_receives_the_values_when_it_connects() {
    let mut raid = Raid::new("values_on_connection");
    let mut player = raid.join();
    assert_eq!(player.tuning, Some((1, shipped())));
    // Once the client has said it has them, they are not sent again.
    raid.run(&mut [(&mut player, facing(NORTH))], 2.0);
    assert_eq!(player.tuning_messages, 1);
}

#[test]
fn the_values_are_sent_again_until_the_client_says_it_has_them() {
    let mut raid = Raid::new("values_resent");
    let mut player = raid.join();
    player.acknowledges_tuning = false;
    raid.run(&mut [(&mut player, facing(NORTH))], 2.0);
    // About four times a second, not at every step.
    assert!(
        (6..=10).contains(&player.tuning_messages),
        "{}",
        player.tuning_messages
    );
    player.acknowledges_tuning = true;
    raid.run(&mut [(&mut player, facing(NORTH))], 0.2);
    let received = player.tuning_messages;
    raid.run(&mut [(&mut player, facing(NORTH))], 2.0);
    assert_eq!(player.tuning_messages, received);
}

#[test]
fn saving_the_file_changes_the_server_and_its_clients() {
    let mut raid = Raid::new("values_changed");
    let mut player = raid.join();
    let slower = BUILT_IN_MOVEMENT.replace("walk: 4.0", "walk: 1.5");
    assert_ne!(slower, BUILT_IN_MOVEMENT);
    fs::write(&raid.movement_path, slower).unwrap();
    step_until(
        &mut raid,
        &mut player,
        |_, player| matches!(&player.tuning, Some((2, tuning)) if (tuning.speeds.walk - 1.5).abs() < 1e-6),
    );
    assert!((raid.server.tuning().speeds.walk - 1.5).abs() < 1e-6);

    // The character now walks at the new speed.
    raid.run(&mut [(&mut player, walking(NORTH))], 1.0);
    let speed = player.own().state.horizontal_speed();
    assert!((speed - 1.5).abs() < 0.01, "{speed}");
}

#[test]
fn a_bad_file_keeps_the_previous_values_everywhere() {
    let mut raid = Raid::new("values_bad");
    let mut player = raid.join();
    fs::write(&raid.movement_path, "(speeds: oops").unwrap();
    // Long enough for the file to be read again and refused.
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(600) {
        thread::sleep(POLL_INTERVAL);
        raid.step(&mut [(&mut player, facing(NORTH))]);
    }
    assert_eq!(*raid.server.tuning(), shipped());
    assert_eq!(player.tuning, Some((1, shipped())));
    assert_eq!(player.tuning_messages, 1);

    // Fixing the file applies it.
    let faster = BUILT_IN_MOVEMENT.replace("walk: 4.0", "walk: 5.0");
    fs::write(&raid.movement_path, faster).unwrap();
    step_until(&mut raid, &mut player, |raid, player| {
        (raid.server.tuning().speeds.walk - 5.0).abs() < 1e-6
            && matches!(&player.tuning, Some((2, _)))
    });
}

#[test]
fn saving_the_shooting_file_changes_the_server_and_its_clients() {
    let mut raid = Raid::new("shooting_changed");
    let mut player = raid.join();
    assert_eq!(player.shooting, Some((1, shipped_shooting())));
    let slower = BUILT_IN_SHOOTING.replace("rounds_per_minute: 600.0", "rounds_per_minute: 300.0");
    assert_ne!(slower, BUILT_IN_SHOOTING);
    fs::write(&raid.shooting_path, slower).unwrap();
    step_until(
        &mut raid,
        &mut player,
        |_, player| matches!(&player.shooting, Some((2, tuning)) if (tuning.weapon.rounds_per_minute - 300.0).abs() < 1e-6),
    );
    assert!((raid.server.shooting().weapon.rounds_per_minute - 300.0).abs() < 1e-6);
    // The movement values were not sent again for that.
    assert_eq!(player.tuning_messages, 1);
}

#[test]
fn a_bad_shooting_file_keeps_the_previous_values_everywhere() {
    let mut raid = Raid::new("shooting_bad");
    let mut player = raid.join();
    // A distance the munition cannot reach before it is removed.
    let unreachable = BUILT_IN_SHOOTING.replace("[50.0, 100.0, 200.0, 300.0]", "[50.0, 9000.0]");
    assert_ne!(unreachable, BUILT_IN_SHOOTING);
    for bad in ["(gravity: oops", unreachable.as_str()] {
        fs::write(&raid.shooting_path, bad).unwrap();
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(600) {
            thread::sleep(POLL_INTERVAL);
            raid.step(&mut [(&mut player, facing(NORTH))]);
        }
        assert_eq!(*raid.server.shooting(), shipped_shooting());
        assert_eq!(player.shooting, Some((1, shipped_shooting())));
        assert!(raid.server.shooting_status().last_error.is_some());
    }

    // Fixing the file applies it.
    let heavier = BUILT_IN_SHOOTING.replace("gravity: 9.81", "gravity: 12.0");
    assert_ne!(heavier, BUILT_IN_SHOOTING);
    fs::write(&raid.shooting_path, heavier).unwrap();
    step_until(&mut raid, &mut player, |raid, player| {
        (raid.server.shooting().gravity - 12.0).abs() < 1e-6
            && matches!(&player.shooting, Some((2, _)))
    });
}

#[test]
fn saving_the_visibility_file_changes_what_every_client_leaves_out() {
    let mut raid = Raid::new("visibility_changed");
    let mut player = raid.join();
    assert_eq!(player.visibility, Some((1, shipped_visibility())));
    let stricter = BUILT_IN_VISIBILITY.replace("smallest_angle: 0.12", "smallest_angle: 0.3");
    assert_ne!(stricter, BUILT_IN_VISIBILITY);
    fs::write(&raid.visibility_path, stricter).unwrap();
    step_until(
        &mut raid,
        &mut player,
        |_, player| matches!(&player.visibility, Some((2, values)) if (values.smallest_angle - 0.3).abs() < 1e-6),
    );
    assert!((raid.server.visibility().smallest_angle - 0.3).abs() < 1e-6);

    // A file that cannot be read keeps the values everywhere.
    fs::write(
        &raid.visibility_path,
        "(smallest_angle: 90.0, cover_size: 0.5)",
    )
    .unwrap();
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(600) {
        thread::sleep(POLL_INTERVAL);
        raid.step(&mut [(&mut player, facing(NORTH))]);
    }
    assert!(raid.server.visibility_status().last_error.is_some());
    assert!(matches!(&player.visibility, Some((2, _))));
    // The other values were not sent again for that.
    assert_eq!(player.tuning_messages, 1);
}

#[test]
fn saving_the_lighting_file_changes_the_exposure_and_bloom_of_every_client() {
    let mut raid = Raid::new("lighting_changed");
    let mut player = raid.join();
    assert_eq!(player.lighting, Some((1, shipped_lighting())));
    let darker = BUILT_IN_LIGHTING.replace("night_darkness: 0.3", "night_darkness: 0.9");
    assert_ne!(darker, BUILT_IN_LIGHTING);
    fs::write(&raid.lighting_path, darker).unwrap();
    step_until(
        &mut raid,
        &mut player,
        |_, player| matches!(&player.lighting, Some((2, values)) if (values.exposure.night_darkness - 0.9).abs() < 1e-6),
    );
    assert!((raid.server.lighting().exposure.night_darkness - 0.9).abs() < 1e-6);

    // A file that cannot be used keeps the values everywhere.
    fs::write(
        &raid.lighting_path,
        BUILT_IN_LIGHTING.replace("night_darkness: 0.3", "night_darkness: 2.0"),
    )
    .unwrap();
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(600) {
        thread::sleep(POLL_INTERVAL);
        raid.step(&mut [(&mut player, facing(NORTH))]);
    }
    assert!(raid.server.lighting_status().last_error.is_some());
    assert!(matches!(&player.lighting, Some((2, _))));
    assert_eq!(player.tuning_messages, 1);
}

#[test]
fn saving_the_shadows_of_the_lights_reaches_every_client_and_is_refused_out_of_range() {
    let mut raid = Raid::new("light_shadows_changed");
    let mut player = raid.join();
    let shipped = shipped_lighting().lights;
    assert_eq!(shipped.priority_shadows, 16);
    assert_eq!(shipped.nearest_shadows, 8);
    let fewer = BUILT_IN_LIGHTING.replace("nearest_shadows: 8", "nearest_shadows: 4");
    assert_ne!(fewer, BUILT_IN_LIGHTING);
    fs::write(&raid.lighting_path, fewer).unwrap();
    step_until(
        &mut raid,
        &mut player,
        |_, player| matches!(&player.lighting, Some((2, values)) if values.lights.nearest_shadows == 4),
    );
    assert_eq!(raid.server.lighting().lights.nearest_shadows, 4);

    // More shadows than a light may have keeps the values everywhere.
    fs::write(
        &raid.lighting_path,
        BUILT_IN_LIGHTING.replace("priority_shadows: 16", "priority_shadows: 33"),
    )
    .unwrap();
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(600) {
        thread::sleep(POLL_INTERVAL);
        raid.step(&mut [(&mut player, facing(NORTH))]);
    }
    let error = raid.server.lighting_status().last_error.clone().unwrap();
    assert!(
        error.to_string().contains("lights.priority_shadows"),
        "{error}"
    );
    assert!(matches!(&player.lighting, Some((2, values)) if values.lights.nearest_shadows == 4));
}
