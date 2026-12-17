//! Jumping, and climbing onto obstacles.

use coriolis_core::math::Vec3;
use coriolis_sim::character::{CharacterStep, Locomotion, SKIN, Stance};
use coriolis_sim::collision::CollisionWorld;

use crate::common::{EAST, NORTH, Run, SOUTH, STEP, assert_near, facing, walking};

const HEIGHT_TOLERANCE: f32 = 0.02;

/// In front of the south face of the one-metre crate that stands alone in
/// the room; the face is at Y = 2 and the crate is 1 m deep.
const BEFORE_CRATE: (f32, f32) = (3.5, 1.3);

/// In front of the south face, at Y = 4, of the 1.5 m wall and of the 2.2 m
/// wall outside; both are 0.4 m thick.
const BEFORE_CLIMBABLE_WALL: (f32, f32) = (9.5, 3.4);
const BEFORE_TOO_TALL_WALL: (f32, f32) = (13.5, 3.4);

fn vault_of(step: &CharacterStep) -> Option<coriolis_sim::character::Vault> {
    match step.state.locomotion {
        Locomotion::Vaulting(vault) => Some(vault),
        Locomotion::Grounded | Locomotion::Airborne => None,
    }
}

/// Walks forwards and presses jump once; returns the step of the press.
fn jump_forwards(run: &mut Run, yaw: f32) -> CharacterStep {
    run.press(&walking(yaw), |intent| intent.jump = true)
}

/// Highest point at which a trace has the character on the ground.
fn highest_ground(steps: &[CharacterStep]) -> f32 {
    steps
        .iter()
        .filter(|step| step.state.locomotion == Locomotion::Grounded)
        .map(|step| step.state.position.z)
        .fold(f32::NEG_INFINITY, f32::max)
}

#[test]
fn a_jump_rises_to_the_tuned_height_and_reports_its_landing() {
    let mut run = Run::on_the_ground_at(0.0, 0.0);
    let start = run.state.position.z;
    let first = run.press(&facing(NORTH), |intent| intent.jump = true);
    assert_eq!(first.state.locomotion, Locomotion::Airborne);
    let steps = run.run(&facing(NORTH), 1.0);
    let apex = steps
        .iter()
        .map(|step| step.state.position.z)
        .fold(start, f32::max);
    assert_near(apex - start, run.tuning.jump_height, HEIGHT_TOLERANCE);

    let landings: Vec<f32> = steps.iter().filter_map(|step| step.landing_speed).collect();
    assert_eq!(landings.len(), 1);
    assert_near(landings[0], run.tuning.jump_speed(), 0.2);
    assert!(run.is_grounded());
    assert_near(run.state.position.z, start, 1e-3);
}

#[test]
fn there_is_no_jump_while_airborne() {
    let mut run = Run::on_the_ground_at(0.0, 0.0);
    run.press(&facing(NORTH), |intent| intent.jump = true);
    run.run(&facing(NORTH), 0.2);
    let before = run.state.velocity.z;
    run.press(&facing(NORTH), |intent| intent.jump = true);
    assert!(run.state.velocity.z < before);
}

#[test]
fn there_is_almost_no_steering_while_airborne() {
    let mut run = Run::on_the_ground_at(0.0, -3.5);
    run.run(&walking(NORTH), 0.5);
    let speed = run.state.horizontal_speed();
    jump_forwards(&mut run, NORTH);
    let mut backwards = facing(NORTH);
    backwards.forward = -1.0;
    let mut airtime = 0.0;
    while !run.is_grounded() {
        run.step(&backwards);
        airtime += STEP;
    }
    let lost = speed - run.state.velocity.y;
    assert!(lost > 0.0 && lost <= run.tuning.inertia.air_acceleration * airtime + 0.6);
    assert!(run.state.velocity.y > speed / 2.0);
}

#[test]
fn a_jump_reaches_the_small_crate_but_not_the_large_one() {
    // Walking south towards a crate and jumping a metre before touching it.
    let jump_at_crate = |x: f32, north_face: f32| {
        let mut run = Run::on_the_ground_at(x, north_face + 2.5);
        let jump_from = north_face + run.tuning.stances.radius + 1.0;
        while run.state.position.y > jump_from {
            run.step(&walking(SOUTH));
        }
        let pressed = jump_forwards(&mut run, SOUTH);
        assert_eq!(pressed.state.locomotion, Locomotion::Airborne);
        highest_ground(&run.run(&walking(SOUTH), 1.0))
    };
    assert_near(jump_at_crate(1.05, -3.7), 0.5 + SKIN, HEIGHT_TOLERANCE);
    assert!(jump_at_crate(2.5, -3.5) < 0.1);
}

#[test]
fn space_vaults_onto_a_one_metre_crate_with_a_quick_pass() {
    let mut run = Run::on_the_ground_at(BEFORE_CRATE.0, BEFORE_CRATE.1);
    let vault = vault_of(&jump_forwards(&mut run, NORTH)).expect("a vault starts");
    assert_near(vault.duration(), run.tuning.vault.low_time, 1e-6);

    let steps = run.run(&facing(NORTH), run.tuning.vault.low_time - 2.0 * STEP);
    assert!(steps.iter().all(|step| vault_of(step).is_some()));
    run.run(&facing(NORTH), 4.0 * STEP);
    assert!(run.is_grounded());
    assert_near(run.state.position.z, 1.0 + SKIN, HEIGHT_TOLERANCE);
    assert!(run.state.position.y > 2.0 + run.tuning.stances.radius - 0.05);
    assert!(run.state.position.y < 3.0);
    assert_eq!(run.state.stance.goal(), Stance::Standing);

    let resting = run.state.position;
    run.run(&facing(NORTH), 0.5);
    assert!(run.is_grounded() && run.state.position.abs_diff_eq(resting, 1e-3));
}

#[test]
fn space_climbs_the_wall_of_a_metre_and_a_half_more_slowly() {
    let mut run = Run::on_the_ground_at(BEFORE_CLIMBABLE_WALL.0, BEFORE_CLIMBABLE_WALL.1);
    let vault = vault_of(&jump_forwards(&mut run, NORTH)).expect("a vault starts");
    assert_near(vault.duration(), run.tuning.vault.high_time, 1e-6);
    run.run(&facing(NORTH), run.tuning.vault.high_time + 0.1);
    assert!(run.is_grounded());
    assert_near(run.state.position.z, 1.5 + SKIN, HEIGHT_TOLERANCE);
    assert!(run.state.position.y > 4.0 && run.state.position.y < 4.4);
}

#[test]
fn the_wall_above_two_metres_is_not_climbed() {
    let mut run = Run::on_the_ground_at(BEFORE_TOO_TALL_WALL.0, BEFORE_TOO_TALL_WALL.1);
    let pressed = jump_forwards(&mut run, NORTH);
    assert_eq!(pressed.state.locomotion, Locomotion::Airborne);
    let steps = run.run(&walking(NORTH), 1.5);
    assert!(highest_ground(&steps) < 0.1);
    assert!(run.state.position.y < 4.0);
}

#[test]
fn a_vault_needs_to_face_the_obstacle_and_move_towards_it() {
    const OBLIQUE: f32 = 70.0;
    let close_to_crate = (BEFORE_CRATE.0, 1.65);

    let mut standing_still = Run::on_the_ground_at(close_to_crate.0, close_to_crate.1);
    let pressed = standing_still.press(&facing(NORTH), |intent| intent.jump = true);
    assert_eq!(pressed.state.locomotion, Locomotion::Airborne);

    let mut oblique = Run::on_the_ground_at(close_to_crate.0, close_to_crate.1);
    let pressed = jump_forwards(&mut oblique, OBLIQUE);
    assert_eq!(pressed.state.locomotion, Locomotion::Airborne);

    let mut square = Run::on_the_ground_at(close_to_crate.0, close_to_crate.1);
    assert!(vault_of(&jump_forwards(&mut square, NORTH)).is_some());

    let mut out_of_reach = Run::on_the_ground_at(BEFORE_CRATE.0, 0.5);
    let pressed = jump_forwards(&mut out_of_reach, NORTH);
    assert_eq!(pressed.state.locomotion, Locomotion::Airborne);
}

#[test]
fn running_into_an_obstacle_never_climbs_it() {
    let mut run = Run::on_the_ground_at(BEFORE_CRATE.0, 0.0);
    let mut sprint = walking(NORTH);
    sprint.sprint = true;
    let steps = run.run(&sprint, 2.0);
    assert!(highest_ground(&steps) < 0.1);
    assert!(crate::common::stayed_grounded(&steps));
}

#[test]
fn a_vault_cannot_be_steered_or_cancelled() {
    let play = |during: &coriolis_sim::character::MovementIntent| {
        let mut run = Run::on_the_ground_at(BEFORE_CRATE.0, BEFORE_CRATE.1);
        jump_forwards(&mut run, NORTH);
        run.run(during, 0.3);
        run.press(during, |intent| {
            intent.jump = true;
            intent.toggle_crouch = true;
            intent.toggle_prone = true;
        });
        run.run(during, 0.2);
        run.state
    };
    let mut fighting = facing(EAST);
    fighting.forward = -1.0;
    fighting.right = 1.0;
    fighting.sprint = true;
    assert_eq!(play(&facing(NORTH)), play(&fighting));
}

#[test]
fn a_vault_never_passes_through_the_obstacle() {
    for (x, y) in [BEFORE_CRATE, BEFORE_CLIMBABLE_WALL, (BEFORE_CRATE.0, 1.65)] {
        let mut run = Run::on_the_ground_at(x, y);
        let first = jump_forwards(&mut run, NORTH);
        assert!(vault_of(&first).is_some());
        let capsule = run.tuning.capsule(Stance::Standing);
        let mut previous = first.state.position;
        while !run.is_grounded() {
            let position = run.step(&facing(NORTH)).state.position;
            assert!(!run.world.capsule_overlaps(capsule, position), "{position}");
            assert!(
                position.distance(previous) < 0.15,
                "{previous} to {position}"
            );
            previous = position;
        }
    }
}

#[test]
fn an_obstacle_with_no_room_to_stand_on_top_is_jumped_instead() {
    // Standing on a one-metre crate, facing the crate stacked next to it:
    // its top is two metres up, one metre under the ceiling.
    let mut run = Run::standing_at(2.25, -4.0, 1.0);
    run.run(&facing(EAST), 0.1);
    assert!(run.is_grounded());
    let pressed = jump_forwards(&mut run, EAST);
    assert_eq!(pressed.state.locomotion, Locomotion::Airborne);
}

#[test]
fn a_vault_ends_on_top_of_a_thin_parapet() {
    // On the terrace, facing its north parapet: 1.1 m high, 0.2 m thick.
    let mut run = Run::standing_at(0.0, 4.4, 3.2);
    let vault = vault_of(&jump_forwards(&mut run, NORTH)).expect("a vault starts");
    run.run(&facing(NORTH), vault.duration() + 0.1);
    let end: Vec3 = run.state.position;
    assert!(run.is_grounded());
    assert_near(end.z, 3.2 + 1.1 + SKIN, 0.05);
    assert!(end.y > 5.0 && end.y < 5.5, "{end}");
}
