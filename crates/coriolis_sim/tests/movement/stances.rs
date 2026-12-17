//! Crouching, going prone, and refusing to rise without room.

use coriolis_sim::character::{MovementIntent, SKIN, Stance};

use crate::common::{NORTH, Run, SOUTH, STEP, assert_near, facing, walking};

const SPEED_TOLERANCE: f32 = 0.01;

/// X of the middle of the passage that takes crouching.
const CROUCH_PASSAGE_X: f32 = 8.6;

/// X of the middle of the passage that takes going prone.
const PRONE_PASSAGE_X: f32 = 11.6;

/// Y of the north entrance of both passages, and of a point inside them.
const PASSAGE_ENTRANCE_Y: f32 = -4.0;
const INSIDE_PASSAGE_Y: f32 = -5.0;

/// Y of a point well past the south exit of both passages.
const PAST_PASSAGE_Y: f32 = -6.5;

fn crouched_at(x: f32, y: f32) -> Run {
    let mut run = Run::on_the_ground_at(x, y);
    run.press(&facing(SOUTH), |intent| intent.toggle_crouch = true);
    run.run(&facing(SOUTH), 0.5);
    assert_eq!(run.state.stance.goal(), Stance::Crouched);
    assert!(run.state.stance.is_settled());
    run
}

fn prone_at(x: f32, y: f32) -> Run {
    let mut run = Run::on_the_ground_at(x, y);
    run.press(&facing(SOUTH), |intent| intent.toggle_prone = true);
    run.run(&facing(SOUTH), 1.2);
    assert_eq!(run.state.stance.goal(), Stance::Prone);
    assert!(run.state.stance.is_settled());
    run
}

#[test]
fn crouching_lowers_the_view_smoothly_and_takes_its_time() {
    let mut run = Run::on_the_ground_at(0.0, -3.5);
    let stances = run.tuning.stances.clone();
    let mut previous = run.eye_height();
    run.press(&facing(NORTH), |intent| intent.toggle_crouch = true);
    let mut steps = 1;
    while !run.state.stance.is_settled() {
        let eye = run.eye_height();
        assert!(
            eye <= previous && previous - eye < 0.06,
            "{previous} to {eye}"
        );
        previous = eye;
        run.step(&facing(NORTH));
        steps += 1;
    }
    #[expect(clippy::cast_precision_loss, reason = "a few dozen steps")]
    let duration = steps as f32 * STEP;
    assert_near(duration, stances.crouch_time, 2.0 * STEP);
    assert_near(run.eye_height(), stances.crouched.eye_height, 1e-6);

    run.press(&facing(NORTH), |intent| intent.toggle_crouch = true);
    run.run(&facing(NORTH), stances.crouch_time + 0.1);
    assert_near(run.eye_height(), stances.standing.eye_height, 1e-6);
}

#[test]
fn going_prone_and_getting_up_take_longer() {
    let mut run = Run::on_the_ground_at(0.0, -3.5);
    let stances = run.tuning.stances.clone();
    run.press(&facing(NORTH), |intent| intent.toggle_prone = true);
    run.run(&facing(NORTH), stances.prone_time - 0.1);
    assert!(!run.state.stance.is_settled());
    run.run(&facing(NORTH), 0.2);
    assert_near(run.eye_height(), stances.prone.eye_height, 1e-6);

    run.press(&facing(NORTH), |intent| intent.toggle_prone = true);
    run.run(&facing(NORTH), stances.prone_time - 0.1);
    assert!(!run.state.stance.is_settled());
    run.run(&facing(NORTH), 0.2);
    assert_near(run.eye_height(), stances.standing.eye_height, 1e-6);
}

#[test]
fn each_stance_has_its_own_speed() {
    let mut run = crouched_at(0.0, 3.5);
    run.run(&walking(SOUTH), 1.0);
    assert_near(
        run.state.horizontal_speed(),
        run.tuning.speeds.crouched,
        SPEED_TOLERANCE,
    );

    let mut run = prone_at(0.0, 3.5);
    run.run(&walking(SOUTH), 1.0);
    assert_near(
        run.state.horizontal_speed(),
        run.tuning.speeds.prone,
        SPEED_TOLERANCE,
    );
}

#[test]
fn sprinting_from_crouched_stands_up() {
    let mut run = crouched_at(0.0, 3.5);
    let mut sprint = walking(SOUTH);
    sprint.sprint = true;
    run.run(&sprint, 1.5);
    assert_eq!(run.state.stance.goal(), Stance::Standing);
    assert_near(
        run.state.horizontal_speed(),
        run.tuning.speeds.sprint,
        SPEED_TOLERANCE,
    );
}

#[test]
fn jumping_from_prone_gets_up_instead_of_jumping() {
    let mut run = prone_at(0.0, 3.5);
    let step = run.press(&facing(SOUTH), |intent| intent.jump = true);
    assert_eq!(step.state.stance.goal(), Stance::Standing);
    let steps = run.run(&facing(SOUTH), 1.2);
    assert!(crate::common::stayed_grounded(&steps));
    assert!(run.state.stance.is_settled());
    assert_near(run.state.position.z, SKIN, 1e-3);
}

#[test]
fn a_change_of_stance_can_be_turned_back_midway() {
    let mut run = Run::on_the_ground_at(0.0, -3.5);
    run.press(&facing(NORTH), |intent| intent.toggle_prone = true);
    run.run(&facing(NORTH), 0.4);
    let lowest = run.eye_height();
    run.press(&facing(NORTH), |intent| intent.toggle_prone = true);
    assert_eq!(run.state.stance.goal(), Stance::Standing);
    run.run(&facing(NORTH), 0.6);
    assert!(run.state.stance.is_settled());
    assert!(lowest > run.tuning.stances.prone.eye_height);
    assert_near(
        run.eye_height(),
        run.tuning.stances.standing.eye_height,
        1e-6,
    );
}

#[test]
fn the_low_passage_takes_crouching() {
    let radius = Run::on_the_ground_at(0.0, 0.0).tuning.stances.radius;

    let mut standing = Run::on_the_ground_at(CROUCH_PASSAGE_X, -3.0);
    standing.run(&walking(SOUTH), 3.0);
    assert!(standing.state.position.y > PASSAGE_ENTRANCE_Y + radius);

    let mut crouched = crouched_at(CROUCH_PASSAGE_X, -3.0);
    crouched.run(&walking(SOUTH), 3.0);
    assert!(crouched.state.position.y < PAST_PASSAGE_Y);
}

#[test]
fn the_lowest_passage_takes_going_prone() {
    let radius = Run::on_the_ground_at(0.0, 0.0).tuning.stances.radius;

    let mut crouched = crouched_at(PRONE_PASSAGE_X, -3.0);
    crouched.run(&walking(SOUTH), 3.0);
    assert!(crouched.state.position.y > PASSAGE_ENTRANCE_Y + radius);

    let mut prone = prone_at(PRONE_PASSAGE_X, -3.5);
    prone.run(&walking(SOUTH), 5.0);
    assert!(prone.state.position.y < PAST_PASSAGE_Y);
}

#[test]
fn a_character_does_not_rise_where_there_is_no_room() {
    let mut run = crouched_at(CROUCH_PASSAGE_X, -3.0);
    run.run(&walking(SOUTH), 1.0);
    assert!(run.state.position.y < PASSAGE_ENTRANCE_Y - 0.5);
    assert!(run.state.position.y > INSIDE_PASSAGE_Y - 0.5);
    let mut sprint = facing(SOUTH);
    sprint.sprint = true;
    sprint.forward = 1.0;
    let attempts: [fn(&mut MovementIntent); 2] = [
        |intent| intent.toggle_crouch = true,
        |intent| intent.jump = true,
    ];
    for attempt in attempts {
        run.press(&facing(SOUTH), attempt);
        run.run(&facing(SOUTH), 0.2);
        assert_eq!(run.state.stance.goal(), Stance::Crouched);
        assert!(run.is_grounded());
    }
    run.run(&sprint, 0.2);
    assert_eq!(run.state.stance.goal(), Stance::Crouched);

    run.run(&walking(SOUTH), 2.0);
    run.press(&facing(SOUTH), |intent| intent.toggle_crouch = true);
    assert_eq!(run.state.stance.goal(), Stance::Standing);
}

#[test]
fn a_prone_character_rises_only_as_far_as_there_is_room() {
    let mut run = prone_at(PRONE_PASSAGE_X, -3.5);
    run.run(&walking(SOUTH), 1.8);
    assert!(run.state.position.y < PASSAGE_ENTRANCE_Y - 0.5);
    assert!(run.state.position.y > INSIDE_PASSAGE_Y - 0.5);
    let attempts: [fn(&mut MovementIntent); 3] = [
        |intent| intent.toggle_prone = true,
        |intent| intent.toggle_crouch = true,
        |intent| intent.jump = true,
    ];
    for attempt in attempts {
        run.press(&facing(SOUTH), attempt);
        run.run(&facing(SOUTH), 0.2);
        assert_eq!(run.state.stance.goal(), Stance::Prone);
    }

    let mut run = prone_at(CROUCH_PASSAGE_X, -3.5);
    run.run(&walking(SOUTH), 1.8);
    assert!(run.state.position.y < PASSAGE_ENTRANCE_Y - 0.5);
    run.press(&facing(SOUTH), |intent| intent.toggle_prone = true);
    assert_eq!(run.state.stance.goal(), Stance::Crouched);
}
