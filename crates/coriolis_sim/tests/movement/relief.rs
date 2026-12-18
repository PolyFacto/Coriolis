//! Steps, stairs, slopes and edges.

use coriolis_core::math::Vec3;
use coriolis_sim::character::{Locomotion, SKIN};

use crate::common::{EAST, NORTH, Run, SOUTH, assert_near, facing, stayed_grounded, walking};

const SPEED_TOLERANCE: f32 = 0.02;
const HEIGHT_TOLERANCE: f32 = 0.01;

/// X of the middle of the staircase, which climbs northwards from Y = -2.4
/// to the terrace, 3.2 m up.
const STAIRCASE_X: f32 = -4.4;
const TERRACE_HEIGHT: f32 = 3.2;

/// Height of the platform the ramps lead to. It spans 16 to 18 on X and -1
/// to 1 on Y; the gentle ramp climbs eastwards to its west side and the
/// steep ramp descends northwards from its north side, down to Y = 2.05.
const PLATFORM_HEIGHT: f32 = 1.5;
const STEEP_RAMP_FOOT_Y: f32 = 2.05;

#[test]
fn stairs_are_climbed_at_walking_speed_without_leaving_the_ground() {
    let mut run = Run::on_the_ground_at(STAIRCASE_X, -3.4);
    run.run(&walking(NORTH), 0.25);
    let steps = run.run(&walking(NORTH), 1.5);
    assert!(stayed_grounded(&steps));
    let walk = run.tuning.speeds.walk;
    let mut previous = steps[0].state.position.z;
    for step in &steps {
        assert_near(step.state.horizontal_speed(), walk, SPEED_TOLERANCE);
        let climbed = step.state.position.z - previous;
        assert!(
            (-1e-4..=run.tuning.ground.step_height).contains(&climbed),
            "climbed {climbed} to {}",
            step.state.position
        );
        previous = step.state.position.z;
    }
    assert_near(
        run.state.position.z,
        TERRACE_HEIGHT + SKIN,
        HEIGHT_TOLERANCE,
    );
    assert!(run.state.position.y > 2.4);
}

#[test]
fn stairs_are_descended_without_leaving_the_ground() {
    let mut run = Run::standing_at(STAIRCASE_X, 3.5, TERRACE_HEIGHT);
    let steps = run.run(&walking(SOUTH), 2.5);
    assert!(stayed_grounded(&steps));
    assert!(steps.iter().all(|step| step.landing_speed.is_none()));
    assert_near(run.state.position.z, SKIN, HEIGHT_TOLERANCE);
    assert!(run.state.position.y < -2.4);
}

#[test]
fn a_low_kerb_is_stepped_over_and_a_half_metre_wall_is_not() {
    // The firing line is a 5 cm kerb across the lane at Y = 15.2.
    let mut run = Run::on_the_ground_at(0.0, 14.0);
    let steps = run.run(&walking(NORTH), 1.0);
    assert!(stayed_grounded(&steps));
    assert!(run.state.position.y > 16.0);
    assert_near(run.state.position.z, SKIN, HEIGHT_TOLERANCE);

    // The lane's side wall is 0.5 m high; its inner face is at X = 8.
    let mut run = Run::on_the_ground_at(7.0, 20.0);
    run.run(&walking(EAST), 1.5);
    let radius = run.tuning.stances.radius;
    assert_near(run.state.position.x, 8.0 - radius - SKIN, HEIGHT_TOLERANCE);
    assert_near(run.state.position.z, SKIN, HEIGHT_TOLERANCE);
}

#[test]
fn the_gentle_ramp_is_walked_up_at_walking_speed() {
    let mut run = Run::on_the_ground_at(10.5, 0.0);
    run.run(&walking(EAST), 0.3);
    let steps = run.run(&walking(EAST), 1.4);
    assert!(stayed_grounded(&steps));
    let walk = run.tuning.speeds.walk;
    for step in &steps {
        assert_near(step.state.horizontal_speed(), walk, SPEED_TOLERANCE);
    }
    assert!(run.state.position.x > 16.0 && run.state.position.x < 18.0);
    assert_near(
        run.state.position.z,
        PLATFORM_HEIGHT + SKIN,
        HEIGHT_TOLERANCE,
    );
}

#[test]
fn the_gentle_ramp_is_walked_down_without_leaving_the_ground() {
    const WEST: f32 = 90.0;
    let mut run = Run::standing_at(16.5, 0.0, PLATFORM_HEIGHT);
    let steps = run.run(&walking(WEST), 2.0);
    assert!(stayed_grounded(&steps));
    assert_near(run.state.position.z, SKIN, HEIGHT_TOLERANCE);
    assert!(run.state.position.x < 11.5);
}

#[test]
fn the_steep_ramp_cannot_be_walked_up() {
    let mut run = Run::on_the_ground_at(17.0, 3.5);
    let steps = run.run(&walking(SOUTH), 2.0);
    assert!(stayed_grounded(&steps));
    assert_near(run.state.position.z, SKIN, HEIGHT_TOLERANCE);
    assert!(run.state.position.y > STEEP_RAMP_FOOT_Y - 0.1);
}

#[test]
fn a_character_on_the_steep_ramp_slides_down_it() {
    let mut run = Run::standing_at(17.0, 1.4, 1.3);
    let steps = run.run(&facing(NORTH), 2.5);
    let on_the_slope: Vec<_> = steps
        .iter()
        .filter(|step| (0.3..1.0).contains(&step.state.position.z))
        .collect();
    assert!(on_the_slope.len() >= 5, "{}", on_the_slope.len());
    for step in on_the_slope {
        assert_eq!(step.state.locomotion, Locomotion::Airborne);
        assert!(step.state.velocity.y > 0.0 && step.state.velocity.z < 0.0);
    }
    assert!(run.is_grounded());
    assert_near(run.state.position.z, SKIN, HEIGHT_TOLERANCE);
    assert!(run.state.position.y > STEEP_RAMP_FOOT_Y);

    // Pushing against the slope from on it does not climb it either.
    let mut run = Run::standing_at(17.0, 1.4, 1.3);
    run.run(&walking(SOUTH), 2.5);
    assert!(run.state.position.z < 0.1);
}

#[test]
fn walking_off_an_edge_falls_and_reports_the_landing_speed() {
    let mut run = Run::standing_at(17.0, 0.0, PLATFORM_HEIGHT);
    let steps = run.run(&walking(EAST), 1.5);
    assert!(
        steps
            .iter()
            .any(|step| step.state.locomotion == Locomotion::Airborne)
    );
    let landings: Vec<f32> = steps.iter().filter_map(|step| step.landing_speed).collect();
    assert_eq!(landings.len(), 1);
    let free_fall = (2.0 * run.tuning.gravity * PLATFORM_HEIGHT).sqrt();
    assert_near(landings[0], free_fall, 0.6);
    assert!(run.is_grounded());
    assert_near(run.state.position.z, SKIN, HEIGHT_TOLERANCE);
    assert!(run.state.position.x > 18.0);
}

#[test]
fn nothing_holds_a_character_above_the_void() {
    let far_outside = Vec3::new(500.0, 500.0, 0.0);
    let mut run = Run::standing_at(far_outside.x, far_outside.y, far_outside.z);
    run.run(&facing(NORTH), 1.0);
    assert_eq!(run.state.locomotion, Locomotion::Airborne);
    assert!(run.state.position.z < -3.0);
}
