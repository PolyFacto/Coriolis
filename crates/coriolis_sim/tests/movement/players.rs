//! Characters blocking each other: nobody passes through another player,
//! stands on one or vaults onto one, and a still player is not pushed.

use coriolis_core::math::Vec3;
use coriolis_physics::StaticCollisionWorld;
use coriolis_sim::MovementTuning;
use coriolis_sim::character::{
    CharacterState, Locomotion, MovementIntent, SKIN, Stance, StanceState, step_character,
};
use coriolis_sim::collision::PlacedCapsule;

use crate::common::{
    EAST, NORTH, SOUTH, STEP, WEST, assert_near, facing, shipped_tuning, test_ground_world, walking,
};

/// How much closer than touching two characters may be measured, in metres,
/// before it counts as passing through each other.
const OVERLAP_TOLERANCE: f32 = 1e-3;

/// X of a stretch of open ground west of the room, away from everything.
const OPEN_GROUND_X: f32 = -12.0;

/// Several characters on the test ground, stepped one after the other, each
/// against where the others are at that moment.
struct Crowd {
    world: StaticCollisionWorld,
    tuning: MovementTuning,
    states: Vec<CharacterState>,
}

impl Crowd {
    /// Characters standing on the ground at the given points.
    fn standing_at(points: &[(f32, f32)]) -> Self {
        Self {
            world: test_ground_world(),
            tuning: shipped_tuning(),
            states: points
                .iter()
                .map(|(x, y)| CharacterState::standing_at(Vec3::new(*x, *y, 0.0)))
                .collect(),
        }
    }

    fn others_of(&self, index: usize) -> Vec<PlacedCapsule> {
        self.states
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .map(|(_, state)| state.placed_capsule(&self.tuning))
            .collect()
    }

    /// Runs one step of every character, in order.
    fn step(&mut self, intents: &[MovementIntent]) {
        for (index, intent) in intents.iter().enumerate() {
            let others = self.others_of(index);
            self.states[index] = step_character(
                &self.states[index],
                intent,
                &self.tuning,
                &self.world,
                &others,
                STEP,
            )
            .state;
        }
    }

    /// Runs steps with the same intents for a duration, checking after each
    /// that no two characters share volume.
    fn run(&mut self, intents: &[MovementIntent], seconds: f32) {
        let mut elapsed = 0.0;
        while elapsed < seconds {
            self.step(intents);
            self.assert_nobody_overlaps();
            elapsed += STEP;
        }
    }

    /// Horizontal distance between the axes of two characters.
    fn gap(&self, first: usize, second: usize) -> f32 {
        let between = self.states[first].position - self.states[second].position;
        between.truncate().length()
    }

    /// Checks that no two characters share volume. Each volume is an upright
    /// capsule: the distance between two of them is the distance between
    /// their axes less their radii.
    #[track_caller]
    fn assert_nobody_overlaps(&self) {
        for first in 0..self.states.len() {
            for second in first + 1..self.states.len() {
                let (a, b) = (self.axis(first), self.axis(second));
                let vertical = (a.0 - b.1).max(b.0 - a.1).max(0.0);
                let distance = self.gap(first, second).hypot(vertical);
                assert!(
                    distance >= 2.0 * self.tuning.stances.radius - OVERLAP_TOLERANCE,
                    "characters {first} and {second} are {distance} m apart: {:?} and {:?}",
                    self.states[first].position,
                    self.states[second].position
                );
            }
        }
    }

    /// Heights of the two ends of the segment a character's capsule is built
    /// around.
    fn axis(&self, index: usize) -> (f32, f32) {
        let state = &self.states[index];
        let capsule = state.capsule(&self.tuning);
        (
            state.position.z + capsule.radius,
            state.position.z + capsule.height - capsule.radius,
        )
    }

    fn is_grounded(&self, index: usize) -> bool {
        self.states[index].locomotion == Locomotion::Grounded
    }
}

/// Checks that a character that was asked nothing was not moved by the
/// others. Its height is free to settle by a rounding error.
#[track_caller]
fn assert_not_pushed(before: &CharacterState, after: &CharacterState) {
    assert_eq!(after.position.truncate(), before.position.truncate());
    assert_near(after.position.z, before.position.z, 1e-4);
    assert_eq!(after.velocity, Vec3::ZERO);
    assert_eq!(after.locomotion, Locomotion::Grounded);
}

/// A character in the air above a point of the ground.
fn falling_from(x: f32, y: f32, height: f32) -> CharacterState {
    CharacterState {
        position: Vec3::new(x, y, height),
        velocity: Vec3::ZERO,
        stance: StanceState::settled(Stance::Standing),
        locomotion: Locomotion::Airborne,
    }
}

#[test]
fn two_players_walking_at_each_other_stop_face_to_face() {
    let mut crowd = Crowd::standing_at(&[(0.0, -3.5), (0.0, -0.5)]);
    crowd.run(&[walking(NORTH), walking(SOUTH)], 2.0);
    assert!(crowd.states[0].position.y < crowd.states[1].position.y);
    assert_near(crowd.gap(0, 1), 2.0 * crowd.tuning.stances.radius, 0.05);
    for state in &crowd.states {
        assert!(state.horizontal_speed() < 0.05, "{}", state.velocity);
    }
    assert!(crowd.is_grounded(0) && crowd.is_grounded(1));
}

#[test]
fn a_still_player_blocks_and_is_not_pushed() {
    let mut crowd = Crowd::standing_at(&[(0.0, -3.5), (0.0, -1.5)]);
    let still = crowd.states[1];
    crowd.run(&[walking(NORTH), facing(SOUTH)], 2.0);
    assert_not_pushed(&still, &crowd.states[1]);
    assert_near(
        crowd.states[0].position.y,
        still.position.y - 2.0 * crowd.tuning.stances.radius - SKIN,
        0.02,
    );
    assert!(crowd.is_grounded(0));
}

#[test]
fn walking_into_a_still_player_off_centre_slides_around_them() {
    let mut crowd = Crowd::standing_at(&[(0.2, -3.5), (0.0, -1.5)]);
    let still = crowd.states[1];
    crowd.run(&[walking(NORTH), facing(SOUTH)], 3.0);
    assert_not_pushed(&still, &crowd.states[1]);
    let walker = crowd.states[0].position;
    assert!(walker.y > still.position.y + 1.0, "{walker}");
    assert!(walker.x > 0.2, "{walker}");
    assert!(crowd.is_grounded(0));
}

#[test]
fn a_player_in_a_doorway_blocks_it() {
    for offset in [0.0, 0.15, -0.15] {
        let mut crowd = Crowd::standing_at(&[(3.0, offset), (5.1, 0.0)]);
        let in_the_door = crowd.states[1];
        crowd.run(&[walking(EAST), facing(WEST)], 3.0);
        assert_not_pushed(&in_the_door, &crowd.states[1]);
        // The walker stays inside the room, whose east wall is at X = 5.
        let walker = crowd.states[0].position;
        assert!(walker.x < 5.0 - crowd.tuning.stances.radius, "{walker}");
    }
}

#[test]
fn two_players_go_through_a_door_one_behind_the_other() {
    let mut crowd = Crowd::standing_at(&[(3.5, 0.0), (2.5, 0.05)]);
    crowd.run(&[walking(EAST), walking(EAST)], 3.0);
    for state in &crowd.states {
        assert!(state.position.x > 6.0, "{}", state.position);
    }
    assert!(crowd.states[0].position.x > crowd.states[1].position.x);
}

#[test]
fn a_player_who_comes_down_on_another_slides_off() {
    for offset in [0.0, 0.02, 0.25] {
        let mut crowd = Crowd::standing_at(&[(OPEN_GROUND_X, 0.0)]);
        crowd
            .states
            .push(falling_from(OPEN_GROUND_X + offset, 0.0, 2.5));
        let below = crowd.states[0];
        crowd.run(&[facing(NORTH), facing(NORTH)], 3.0);
        assert_not_pushed(&below, &crowd.states[0]);
        assert!(crowd.is_grounded(1), "offset {offset}");
        assert_near(crowd.states[1].position.z, SKIN, 0.01);
        assert!(crowd.gap(0, 1) >= 2.0 * crowd.tuning.stances.radius);
    }
}

#[test]
fn a_player_who_jumps_at_another_does_not_vault_onto_them() {
    let mut crowd = Crowd::standing_at(&[(OPEN_GROUND_X, 0.0), (OPEN_GROUND_X, 0.7)]);
    let jump = MovementIntent {
        jump: true,
        ..walking(NORTH)
    };
    crowd.step(&[jump, facing(SOUTH)]);
    assert_eq!(crowd.states[0].locomotion, Locomotion::Airborne);
    crowd.run(&[walking(NORTH), facing(SOUTH)], 2.0);
    assert!(crowd.is_grounded(0));
    assert_near(crowd.states[0].position.z, SKIN, 0.01);
    assert!(crowd.states[0].position.y < crowd.states[1].position.y);
}

#[test]
fn a_player_on_top_of_an_obstacle_prevents_vaulting_onto_it() {
    // The climbable wall of the movement course: 1.5 m high, its south face
    // at Y = 4, from X = 8 to X = 11.
    let mut crowd = Crowd::standing_at(&[(9.5, 3.5)]);
    crowd
        .states
        .push(CharacterState::standing_at(Vec3::new(9.5, 4.2, 1.5)));
    let jump = MovementIntent {
        jump: true,
        ..walking(NORTH)
    };
    crowd.run(&[walking(NORTH), facing(SOUTH)], 0.5);
    crowd.step(&[jump, facing(SOUTH)]);
    assert_eq!(crowd.states[0].locomotion, Locomotion::Airborne);

    let mut alone = Crowd::standing_at(&[(9.5, 3.5)]);
    alone.run(&[walking(NORTH)], 0.5);
    alone.step(&[jump]);
    assert!(matches!(
        alone.states[0].locomotion,
        Locomotion::Vaulting(_)
    ));
}

#[test]
fn a_player_does_not_rise_into_another() {
    let mut crowd = Crowd::standing_at(&[(OPEN_GROUND_X, 0.0)]);
    let prone = MovementIntent {
        toggle_prone: true,
        ..facing(NORTH)
    };
    crowd.step(&[prone]);
    crowd.run(&[facing(NORTH)], 1.2);
    assert_eq!(crowd.states[0].stance.goal(), Stance::Prone);
    assert!(crowd.states[0].stance.is_settled());

    // Someone in the air just above the prone player, as at the top of a
    // jump: there is no room to rise, even to a crouch.
    let above = crowd.tuning.stances.prone.height + 0.1;
    crowd.states.push(falling_from(OPEN_GROUND_X, 0.0, above));
    let others = crowd.others_of(0);
    let blocked = step_character(
        &crowd.states[0],
        &prone,
        &crowd.tuning,
        &crowd.world,
        &others,
        STEP,
    )
    .state;
    assert_eq!(blocked.stance, crowd.states[0].stance);

    crowd.states.pop();
    crowd.step(&[prone]);
    assert_eq!(crowd.states[0].stance.goal(), Stance::Standing);
}

#[test]
fn players_pressed_together_in_a_corner_never_share_volume() {
    // Four players all walking into the south-west corner of the room.
    let mut crowd = Crowd::standing_at(&[(-3.0, -3.5), (-2.0, -3.5), (-3.0, -2.5), (-2.0, -2.5)]);
    let into_the_corner = walking(135.0);
    crowd.run(&[into_the_corner; 4], 5.0);
    for (index, state) in crowd.states.iter().enumerate() {
        assert!(crowd.is_grounded(index));
        assert!(state.position.x > -5.0 && state.position.y > -5.0);
    }
}

#[test]
fn a_player_who_lands_between_two_others_ends_on_the_ground() {
    let mut crowd = Crowd::standing_at(&[(OPEN_GROUND_X - 0.35, 0.0), (OPEN_GROUND_X + 0.35, 0.0)]);
    crowd.states.push(falling_from(OPEN_GROUND_X, 0.0, 2.5));
    let intents = [facing(NORTH); 3];
    crowd.run(&intents, 4.0);
    assert!(crowd.is_grounded(2), "{:?}", crowd.states[2]);
    assert_near(crowd.states[2].position.z, SKIN, 0.01);
}
