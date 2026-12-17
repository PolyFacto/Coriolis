//! A character moved through the world by intents.
//!
//! One step is a function of the previous state, the intent for that step,
//! the tuning values and the collision world. The state is a small plain
//! value: it can be copied, stored and replayed, which is what client
//! prediction needs.

mod motion;
mod stance;
mod vault;

use coriolis_core::math::{Vec3, ViewAngles, WORLD_UP};

use self::motion::Mover;
pub use self::stance::{Stance, StanceState};
pub use self::vault::Vault;
use crate::collision::{Capsule, CollisionWorld};
use crate::movement_tuning::MovementTuning;

/// Gap kept between a character and the world, in metres. Resting exactly
/// on a surface would leave every query at the mercy of rounding errors.
pub const SKIN: f32 = 0.01;

/// What a player asks of their character during one simulation step.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a key of its own; none of them excludes another"
)]
pub struct MovementIntent {
    /// Along the view direction: 1 forwards, -1 backwards.
    pub forward: f32,
    /// Sideways: 1 to the right, -1 to the left.
    pub right: f32,
    /// Whether the sprint key is held.
    pub sprint: bool,
    /// Whether the jump key was pressed since the previous step.
    pub jump: bool,
    /// Whether the crouch key was pressed since the previous step.
    pub toggle_crouch: bool,
    /// Whether the prone key was pressed since the previous step.
    pub toggle_prone: bool,
    /// Direction the player looks in.
    pub view: ViewAngles,
}

impl MovementIntent {
    /// Whether sprinting is asked for: it only works forwards.
    #[must_use]
    pub fn wants_sprint(&self) -> bool {
        self.sprint && self.forward > 0.0
    }

    /// Horizontal unit vector the player looks along.
    #[must_use]
    pub fn facing(&self) -> Vec3 {
        ViewAngles::new(self.view.yaw(), 0.0).forward()
    }

    /// Horizontal direction the player asks to move in, at most one long.
    fn wish_direction(&self) -> Vec3 {
        (self.facing() * self.forward + self.view.right() * self.right).clamp_length_max(1.0)
    }
}

/// How a character currently relates to the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Locomotion {
    /// Standing or moving on ground it can walk on.
    Grounded,
    /// In the air, or sliding down a slope too steep to stand on.
    Airborne,
    /// Climbing onto an obstacle.
    Vaulting(Vault),
}

/// Everything that describes a character between two simulation steps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CharacterState {
    /// Lowest point of the character's volume, about a [`SKIN`] above the
    /// ground it stands on.
    pub position: Vec3,
    /// Velocity in metres per second.
    pub velocity: Vec3,
    /// Standing, crouched or prone, or on the way from one to another.
    pub stance: StanceState,
    /// Whether the character is on the ground, in the air or vaulting.
    pub locomotion: Locomotion,
}

impl CharacterState {
    /// A character standing still on the floor at `floor_position`.
    #[must_use]
    pub fn standing_at(floor_position: Vec3) -> Self {
        Self {
            position: floor_position + WORLD_UP * SKIN,
            velocity: Vec3::ZERO,
            stance: StanceState::settled(Stance::Standing),
            locomotion: Locomotion::Grounded,
        }
    }

    /// The volume that collides with the world.
    #[must_use]
    pub fn capsule(&self, tuning: &MovementTuning) -> Capsule {
        tuning.capsule(self.stance.collision_stance())
    }

    /// Where the eyes are.
    #[must_use]
    pub fn eye_position(&self, tuning: &MovementTuning) -> Vec3 {
        self.position + WORLD_UP * self.stance.eye_height(tuning)
    }

    /// Speed over the ground, ignoring any vertical motion.
    #[must_use]
    pub fn horizontal_speed(&self) -> f32 {
        horizontal(self.velocity).length()
    }
}

/// Outcome of one simulation step of a character.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CharacterStep {
    /// The character after the step.
    pub state: CharacterState,
    /// Downward speed, in metres per second, at which the character landed
    /// during this step, if it did. The engine applies no fall damage; a
    /// game can base its own on this.
    pub landing_speed: Option<f32>,
}

/// Advances a character by one simulation step of `seconds`.
#[must_use]
pub fn step_character(
    state: &CharacterState,
    intent: &MovementIntent,
    tuning: &MovementTuning,
    world: &dyn CollisionWorld,
    seconds: f32,
) -> CharacterStep {
    if let Locomotion::Vaulting(vault) = state.locomotion {
        return CharacterStep {
            state: vault::advance(vault, tuning, seconds),
            landing_speed: None,
        };
    }
    let is_grounded = state.locomotion == Locomotion::Grounded;
    let mover_for = |stance: Stance| Mover {
        world,
        capsule: tuning.capsule(stance),
        tuning,
    };

    let mut stance = state.stance;
    if is_grounded && let Some(goal) = stance::requested(stance, intent) {
        stance = stance.heading_for(goal, |raised| {
            !world.capsule_overlaps(tuning.capsule(raised), state.position)
        });
    }
    let stance = stance.advanced(tuning, seconds);

    let top_speed = if intent.wants_sprint() && stance.is_standing() {
        tuning.speeds.sprint
    } else {
        stance.speed(tuning)
    };
    let wish = intent.wish_direction() * top_speed;
    let has_wish = wish != Vec3::ZERO;
    let rate = match (is_grounded, has_wish) {
        (true, true) => tuning.inertia.acceleration,
        (true, false) => tuning.inertia.deceleration,
        (false, true) => tuning.inertia.air_acceleration,
        (false, false) => 0.0,
    };
    let mut velocity =
        horizontal(state.velocity).move_towards(wish, rate * seconds) + WORLD_UP * state.velocity.z;

    let mut is_airborne = !is_grounded;
    if is_grounded && intent.jump && state.stance.allows_jump() {
        let standing = mover_for(Stance::Standing);
        if intent.forward > 0.0
            && let Some(vault) = vault::find(&standing, state.position, intent.facing())
        {
            return CharacterStep {
                state: CharacterState {
                    position: state.position,
                    velocity: Vec3::ZERO,
                    stance: StanceState::settled(Stance::Standing),
                    locomotion: Locomotion::Vaulting(vault),
                },
                landing_speed: None,
            };
        }
        velocity.z = tuning.jump_speed();
        is_airborne = true;
    }

    let mover = mover_for(stance.collision_stance());
    let outcome = if is_airborne {
        mover.move_airborne(state.position, velocity, seconds)
    } else {
        mover.move_grounded(state.position, horizontal(velocity), seconds)
    };
    CharacterStep {
        state: CharacterState {
            position: outcome.position,
            velocity: outcome.velocity,
            stance,
            locomotion: outcome.locomotion,
        },
        landing_speed: outcome.landing_speed,
    }
}

/// The horizontal part of a vector.
fn horizontal(vector: Vec3) -> Vec3 {
    vector - WORLD_UP * vector.dot(WORLD_UP)
}

/// Eases a progress from 0 to 1 so that it starts and ends gently. Values
/// outside that range are brought back into it.
fn smoothstep(progress: f32) -> f32 {
    let progress = progress.clamp(0.0, 1.0);
    progress * progress * (3.0 - 2.0 * progress)
}
