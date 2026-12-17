//! Walking, sprinting, inertia and walls.

use coriolis_sim::character::SKIN;

use crate::common::{EAST, NORTH, Run, SOUTH, STEP, WEST, assert_near, facing, walking};

const SPEED_TOLERANCE: f32 = 0.01;
const POSITION_TOLERANCE: f32 = 0.005;

#[test]
fn a_character_left_alone_stands_still_on_the_ground() {
    let mut run = Run::on_the_ground_at(0.0, -3.5);
    let start = run.state;
    run.run(&facing(NORTH), 1.0);
    assert!(run.is_grounded());
    assert!(run.state.position.abs_diff_eq(start.position, 1e-4));
    assert_near(
        run.eye_height(),
        run.tuning.stances.standing.eye_height,
        1e-6,
    );
}

#[test]
fn walking_reaches_the_walking_speed_and_no_more() {
    let mut run = Run::on_the_ground_at(0.0, -3.5);
    let steps = run.run(&walking(NORTH), 1.0);
    let walk = run.tuning.speeds.walk;
    assert_near(run.state.horizontal_speed(), walk, SPEED_TOLERANCE);
    assert!(
        steps
            .iter()
            .all(|step| step.state.horizontal_speed() <= walk + SPEED_TOLERANCE)
    );
    assert!(run.state.position.y > -3.5 + walk * 0.8);
}

#[test]
fn starting_and_stopping_take_a_moment() {
    let mut run = Run::on_the_ground_at(0.0, -3.5);
    let walk = run.tuning.speeds.walk;
    run.step(&walking(NORTH));
    assert!(run.state.horizontal_speed() < walk / 2.0);
    run.run(&walking(NORTH), 1.0);

    run.step(&facing(NORTH));
    let coasting = run.state.horizontal_speed();
    assert!(coasting > 0.0 && coasting < walk);
    run.run(&facing(NORTH), 1.0);
    assert_near(run.state.horizontal_speed(), 0.0, 1e-6);
}

#[test]
fn diagonal_walking_is_not_faster() {
    let mut run = Run::on_the_ground_at(0.0, -3.5);
    let mut intent = walking(NORTH);
    intent.right = 1.0;
    run.run(&intent, 1.0);
    assert_near(
        run.state.horizontal_speed(),
        run.tuning.speeds.walk,
        SPEED_TOLERANCE,
    );
}

#[test]
fn sprinting_works_forwards_only() {
    let mut run = Run::on_the_ground_at(0.0, -3.5);
    let mut sprint = walking(NORTH);
    sprint.sprint = true;
    run.run(&sprint, 1.0);
    assert_near(
        run.state.horizontal_speed(),
        run.tuning.speeds.sprint,
        SPEED_TOLERANCE,
    );

    let mut run = Run::on_the_ground_at(0.0, 3.5);
    let mut backwards = facing(NORTH);
    backwards.forward = -1.0;
    backwards.sprint = true;
    run.run(&backwards, 1.0);
    assert_near(
        run.state.horizontal_speed(),
        run.tuning.speeds.walk,
        SPEED_TOLERANCE,
    );

    let mut run = Run::on_the_ground_at(0.0, -3.5);
    let mut sideways = facing(NORTH);
    sideways.right = 1.0;
    sideways.sprint = true;
    run.run(&sideways, 1.0);
    assert_near(
        run.state.horizontal_speed(),
        run.tuning.speeds.walk,
        SPEED_TOLERANCE,
    );
}

#[test]
fn sprinting_through_the_door_and_the_corridor_never_catches() {
    let mut run = Run::on_the_ground_at(0.0, -3.5);
    let mut sprint = walking(NORTH);
    sprint.sprint = true;
    run.run(&sprint, 1.0);
    let steps = run.run(&sprint, 3.0);
    let sprint_speed = run.tuning.speeds.sprint;
    assert!(
        steps
            .iter()
            .all(|step| (step.state.horizontal_speed() - sprint_speed).abs() < SPEED_TOLERANCE)
    );
    assert!(run.state.position.y > 13.2, "{}", run.state.position);
    assert!(run.is_grounded());
}

#[test]
fn a_wall_stops_the_character_a_radius_away() {
    let mut run = Run::on_the_ground_at(0.0, -3.5);
    run.run(&walking(WEST), 3.0);
    let radius = run.tuning.stances.radius;
    assert_near(
        run.state.position.x,
        -5.0 + radius + SKIN,
        POSITION_TOLERANCE,
    );
    assert_near(run.state.horizontal_speed(), 0.0, SPEED_TOLERANCE);
}

#[test]
fn a_crate_and_a_silhouette_stop_the_character() {
    let mut run = Run::on_the_ground_at(2.5, -2.0);
    run.run(&walking(SOUTH), 2.0);
    let radius = run.tuning.stances.radius;
    assert_near(
        run.state.position.y,
        -3.5 + radius + SKIN,
        POSITION_TOLERANCE,
    );
    assert_near(run.state.position.z, SKIN, POSITION_TOLERANCE);

    let mut run = Run::on_the_ground_at(-1.75, 1.0);
    run.run(&walking(NORTH), 2.0);
    assert_near(
        run.state.position.y,
        3.0 - radius - SKIN,
        POSITION_TOLERANCE,
    );
}

#[test]
fn walking_into_a_wall_at_an_angle_slides_along_it_without_shaking() {
    const NORTH_EAST: f32 = -45.0;
    let mut run = Run::on_the_ground_at(0.0, -3.5);
    run.run(&walking(NORTH_EAST), 1.9);
    let radius = run.tuning.stances.radius;
    let against_wall = 5.0 - radius - SKIN;
    assert_near(run.state.position.x, against_wall, POSITION_TOLERANCE);

    let steps = run.run(&walking(NORTH_EAST), 0.5);
    let along_wall = run.tuning.speeds.walk * std::f32::consts::FRAC_1_SQRT_2;
    let mut previous = steps[0].state.position;
    for step in &steps[1..] {
        let position = step.state.position;
        assert_near(position.x, against_wall, POSITION_TOLERANCE);
        assert_near(position.x, previous.x, 5e-4);
        assert_near(step.state.velocity.y, along_wall, 0.05);
        assert_near(position.y - previous.y, along_wall * STEP, 1e-3);
        previous = position;
    }
}

#[test]
fn a_corner_stops_the_character_without_letting_it_through() {
    const NORTH_EAST: f32 = -45.0;
    let mut run = Run::on_the_ground_at(3.0, 3.6);
    run.run(&walking(NORTH_EAST), 3.0);
    let limit = 5.0 - run.tuning.stances.radius;
    assert!(run.state.position.x <= limit && run.state.position.y <= limit);
    assert_near(run.state.position.x, limit - SKIN, POSITION_TOLERANCE);
    assert_near(run.state.position.y, limit - SKIN, POSITION_TOLERANCE);
}

#[test]
fn the_east_door_leads_outside() {
    let mut run = Run::on_the_ground_at(3.0, 0.0);
    let steps = run.run(&walking(EAST), 2.0);
    assert!(run.state.position.x > 8.0);
    assert!(crate::common::stayed_grounded(&steps));
}

#[test]
fn the_same_intents_always_give_the_same_movement() {
    let intents = [walking(NORTH), walking(WEST), walking(-45.0), facing(SOUTH)];
    let play = || {
        let mut run = Run::on_the_ground_at(0.0, -3.5);
        for intent in &intents {
            run.run(intent, 0.7);
            run.press(intent, |pressed| pressed.jump = true);
        }
        run.state
    };
    assert_eq!(play(), play());
}
