//! A character on the real test ground, with the real collision queries and
//! the tuning file shipped with the engine.

use std::path::Path;

use coriolis_core::data::load_record;
use coriolis_core::math::{Vec3, ViewAngles};
use coriolis_physics::StaticCollisionWorld;
use coriolis_samples::TestGround;
use coriolis_sim::MovementTuning;
use coriolis_sim::character::{
    CharacterState, CharacterStep, Locomotion, MovementIntent, step_character,
};

/// Duration of one simulation step, in seconds.
pub(crate) const STEP: f32 = 1.0 / 60.0;

/// Yaw that faces +Y, in degrees.
pub(crate) const NORTH: f32 = 0.0;
/// Yaw that faces -X, in degrees.
pub(crate) const WEST: f32 = 90.0;
/// Yaw that faces -Y, in degrees.
pub(crate) const SOUTH: f32 = 180.0;
/// Yaw that faces +X, in degrees.
pub(crate) const EAST: f32 = -90.0;

/// The tuning file shipped with the engine.
pub(crate) fn shipped_tuning() -> MovementTuning {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/movement.ron");
    load_record(&path).unwrap()
}

/// The collision volumes of the test ground.
pub(crate) fn test_ground_world() -> StaticCollisionWorld {
    StaticCollisionWorld::new(TestGround::generate().solids()).unwrap()
}

/// An intent that only looks in a direction.
pub(crate) fn facing(yaw_degrees: f32) -> MovementIntent {
    MovementIntent {
        view: ViewAngles::new(yaw_degrees.to_radians(), 0.0),
        ..MovementIntent::default()
    }
}

/// An intent that walks forwards in a direction.
pub(crate) fn walking(yaw_degrees: f32) -> MovementIntent {
    MovementIntent {
        forward: 1.0,
        ..facing(yaw_degrees)
    }
}

/// A character being simulated on the test ground.
pub(crate) struct Run {
    pub(crate) world: StaticCollisionWorld,
    pub(crate) tuning: MovementTuning,
    pub(crate) state: CharacterState,
}

impl Run {
    /// A character standing on a floor of the test ground at the given
    /// point.
    pub(crate) fn standing_at(x: f32, y: f32, floor_height: f32) -> Self {
        Self::standing_in(test_ground_world(), Vec3::new(x, y, floor_height))
    }

    /// A character standing on a floor of `world` at the given point.
    pub(crate) fn standing_in(world: StaticCollisionWorld, position: Vec3) -> Self {
        Self {
            world,
            tuning: shipped_tuning(),
            state: CharacterState::standing_at(position),
        }
    }

    /// A character standing on the ground at the given point.
    pub(crate) fn on_the_ground_at(x: f32, y: f32) -> Self {
        Self::standing_at(x, y, 0.0)
    }

    /// Runs one step.
    pub(crate) fn step(&mut self, intent: &MovementIntent) -> CharacterStep {
        let step = step_character(&self.state, intent, &self.tuning, &self.world, &[], STEP);
        self.state = step.state;
        step
    }

    /// Runs steps with the same intent for a duration; returns each of them.
    pub(crate) fn run(&mut self, intent: &MovementIntent, seconds: f32) -> Vec<CharacterStep> {
        let mut steps = Vec::new();
        let mut elapsed = 0.0;
        while elapsed < seconds {
            steps.push(self.step(intent));
            elapsed += STEP;
        }
        steps
    }

    /// Presses a key for one step: the intent with one change applied.
    pub(crate) fn press(
        &mut self,
        intent: &MovementIntent,
        change: fn(&mut MovementIntent),
    ) -> CharacterStep {
        let mut pressed = *intent;
        change(&mut pressed);
        self.step(&pressed)
    }

    pub(crate) fn is_grounded(&self) -> bool {
        self.state.locomotion == Locomotion::Grounded
    }

    pub(crate) fn eye_height(&self) -> f32 {
        self.state.stance.eye_height(&self.tuning)
    }
}

/// Whether every step of a trace was spent on the ground.
pub(crate) fn stayed_grounded(steps: &[CharacterStep]) -> bool {
    steps
        .iter()
        .all(|step| step.state.locomotion == Locomotion::Grounded)
}

/// Asserts that two lengths are within a tolerance of each other.
#[track_caller]
pub(crate) fn assert_near(actual: f32, expected: f32, tolerance: f32) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} is not within {tolerance} of {expected}"
    );
}
