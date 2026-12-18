//! A character moved through the world by intents.
//!
//! One step is a function of the previous state, the intent for that step,
//! the tuning values, the collision world and the volumes of the other
//! characters. The state is a small plain value: it can be copied, stored
//! and replayed, which is what client prediction needs.
//!
//! Characters block each other. Each one is moved against where the others
//! are at that moment and never moves them, so a character that stands still
//! is not pushed.

mod motion;
mod stance;
mod vault;

use coriolis_core::bytes::{ByteError, ByteReader, ByteWriter};
use coriolis_core::ecs::{Component, DenseStorage};
use coriolis_core::math::{Vec3, ViewAngles, WORLD_UP};

use self::motion::Mover;
pub use self::stance::{Stance, StanceState};
pub use self::vault::Vault;
use crate::collision::{Capsule, CollisionWorld, PlacedCapsule};
use crate::movement_tuning::MovementTuning;

/// Gap kept between a character and the world, in metres. Resting exactly
/// on a surface would leave every query at the mercy of rounding errors.
pub const SKIN: f32 = 0.01;

/// Farthest apart two positions can be, in metres, and still be the same
/// to a client that compares its prediction with the server's state. Two
/// machines that run the same step may round differently; anything beyond
/// that is a real disagreement.
const POSITION_TOLERANCE: f32 = 1e-4;
/// The same for two velocities, in metres per second.
const VELOCITY_TOLERANCE: f32 = 1e-3;
/// The same for how far a change of stance or a vault has gone.
const PROGRESS_TOLERANCE: f32 = 1e-4;

/// Bit of the sprint key in the flags of an intent in a packet.
const SPRINT_FLAG: u8 = 1 << 0;
/// Bit of a jump key press.
const JUMP_FLAG: u8 = 1 << 1;
/// Bit of a crouch key press.
const CROUCH_FLAG: u8 = 1 << 2;
/// Bit of a prone key press.
const PRONE_FLAG: u8 = 1 << 3;
/// Bit of the trigger being held.
const FIRE_FLAG: u8 = 1 << 4;
/// Bit of a fire-mode key press.
const FIRE_MODE_FLAG: u8 = 1 << 5;
/// Bit of a press of the key that lengthens the zeroing distance.
const ZEROING_UP_FLAG: u8 = 1 << 6;
/// Bit of a press of the key that shortens the zeroing distance.
const ZEROING_DOWN_FLAG: u8 = 1 << 7;

/// The byte that stands for a character on the ground in a packet.
const GROUNDED_CODE: u8 = 0;
/// The byte that stands for a character in the air.
const AIRBORNE_CODE: u8 = 1;
/// The byte that stands for a character that vaults.
const VAULTING_CODE: u8 = 2;

/// What a player asks of their character, and of the weapon it holds, during
/// one simulation step.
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
    /// Whether the trigger is held, or was pulled since the previous step.
    pub fire: bool,
    /// Whether the fire-mode key was pressed since the previous step.
    pub cycle_fire_mode: bool,
    /// Whether the key that lengthens the zeroing distance was pressed
    /// since the previous step.
    pub zeroing_up: bool,
    /// Whether the key that shortens the zeroing distance was pressed since
    /// the previous step.
    pub zeroing_down: bool,
    /// Direction the player looks in.
    pub view: ViewAngles,
}

impl MovementIntent {
    /// The same intent without its key presses: what a key that stays held
    /// keeps asking for.
    #[must_use]
    pub fn without_presses(self) -> Self {
        Self {
            jump: false,
            toggle_crouch: false,
            toggle_prone: false,
            cycle_fire_mode: false,
            zeroing_up: false,
            zeroing_down: false,
            ..self
        }
    }

    /// Writes the intent to a packet.
    pub fn encode(&self, writer: &mut ByteWriter) {
        let flag = |is_set: bool, bit: u8| if is_set { bit } else { 0 };
        writer.f32(self.forward);
        writer.f32(self.right);
        writer.u8(flag(self.sprint, SPRINT_FLAG)
            | flag(self.jump, JUMP_FLAG)
            | flag(self.toggle_crouch, CROUCH_FLAG)
            | flag(self.toggle_prone, PRONE_FLAG)
            | flag(self.fire, FIRE_FLAG)
            | flag(self.cycle_fire_mode, FIRE_MODE_FLAG)
            | flag(self.zeroing_up, ZEROING_UP_FLAG)
            | flag(self.zeroing_down, ZEROING_DOWN_FLAG));
        writer.view_angles(self.view);
    }

    /// Reads an intent from a packet, which may come from anyone.
    ///
    /// # Errors
    ///
    /// Fails when the packet is too short or holds what no key can ask for:
    /// more than full speed along an axis.
    pub fn decode(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        let mut axis = || {
            let value = reader.f32()?;
            if (-1.0..=1.0).contains(&value) {
                Ok(value)
            } else {
                Err(ByteError::Invalid("movement axis"))
            }
        };
        let (forward, right) = (axis()?, axis()?);
        let flags = reader.u8()?;
        Ok(Self {
            forward,
            right,
            sprint: flags & SPRINT_FLAG != 0,
            jump: flags & JUMP_FLAG != 0,
            toggle_crouch: flags & CROUCH_FLAG != 0,
            toggle_prone: flags & PRONE_FLAG != 0,
            fire: flags & FIRE_FLAG != 0,
            cycle_fire_mode: flags & FIRE_MODE_FLAG != 0,
            zeroing_up: flags & ZEROING_UP_FLAG != 0,
            zeroing_down: flags & ZEROING_DOWN_FLAG != 0,
            view: reader.view_angles()?,
        })
    }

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

impl Component for CharacterState {
    type Storage = DenseStorage<Self>;
}

impl CharacterState {
    /// Writes the character to a packet.
    pub fn encode(&self, writer: &mut ByteWriter) {
        writer.vec3(self.position);
        writer.vec3(self.velocity);
        self.stance.encode(writer);
        match self.locomotion {
            Locomotion::Grounded => writer.u8(GROUNDED_CODE),
            Locomotion::Airborne => writer.u8(AIRBORNE_CODE),
            Locomotion::Vaulting(vault) => {
                writer.u8(VAULTING_CODE);
                vault.encode(writer);
            }
        }
    }

    /// Reads a character from a packet.
    ///
    /// # Errors
    ///
    /// Fails when the packet is too short or holds a value no character can
    /// have.
    pub fn decode(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        Ok(Self {
            position: reader.vec3()?,
            velocity: reader.vec3()?,
            stance: StanceState::decode(reader)?,
            locomotion: match reader.u8()? {
                GROUNDED_CODE => Locomotion::Grounded,
                AIRBORNE_CODE => Locomotion::Airborne,
                VAULTING_CODE => Locomotion::Vaulting(Vault::decode(reader)?),
                _ => return Err(ByteError::Invalid("locomotion")),
            },
        })
    }

    /// Whether another state describes the same character at the same
    /// moment, within what two machines may compute differently. This is
    /// how a predicted state is compared with the server's.
    #[must_use]
    pub fn is_close_to(&self, other: &Self) -> bool {
        let same_locomotion = match (self.locomotion, other.locomotion) {
            (Locomotion::Vaulting(vault), Locomotion::Vaulting(other)) => vault.is_close_to(other),
            (locomotion, other) => locomotion == other,
        };
        same_locomotion
            && self.stance.is_close_to(other.stance)
            && self
                .position
                .abs_diff_eq(other.position, POSITION_TOLERANCE)
            && self
                .velocity
                .abs_diff_eq(other.velocity, VELOCITY_TOLERANCE)
    }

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

    /// The volume as another character collides with it.
    #[must_use]
    pub fn placed_capsule(&self, tuning: &MovementTuning) -> PlacedCapsule {
        PlacedCapsule {
            capsule: self.capsule(tuning),
            bottom: self.position,
        }
    }

    /// Where the eyes are.
    #[must_use]
    pub fn eye_position(&self, tuning: &MovementTuning) -> Vec3 {
        self.position + WORLD_UP * self.stance.eye_height(tuning)
    }

    /// Whether the character sprints when asked `intent`: sprinting takes
    /// standing, with no change of stance under way.
    #[must_use]
    pub fn is_sprinting(&self, intent: &MovementIntent) -> bool {
        sprints(self.stance, intent)
    }

    /// Whether the character is climbing onto an obstacle.
    #[must_use]
    pub fn is_vaulting(&self) -> bool {
        matches!(self.locomotion, Locomotion::Vaulting(_))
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
///
/// `others` are the volumes of the other characters, where they are at that
/// moment: the character cannot pass through them, stand on them or vault
/// onto them, and does not rise where it would overlap one.
#[must_use]
pub fn step_character(
    state: &CharacterState,
    intent: &MovementIntent,
    tuning: &MovementTuning,
    world: &dyn CollisionWorld,
    others: &[PlacedCapsule],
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
        others,
        capsule: tuning.capsule(stance),
        tuning,
    };

    let mut stance = state.stance;
    if is_grounded && let Some(goal) = stance::requested(stance, intent) {
        stance = stance.heading_for(goal, |raised| !mover_for(raised).overlaps(state.position));
    }
    let stance = stance.advanced(tuning, seconds);

    let top_speed = if sprints(stance, intent) {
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

/// Whether a character in `stance` sprints when asked `intent`.
fn sprints(stance: StanceState, intent: &MovementIntent) -> bool {
    intent.wants_sprint() && stance.is_standing()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn through_a_packet(state: &CharacterState) -> Result<CharacterState, ByteError> {
        let mut writer = ByteWriter::new();
        state.encode(&mut writer);
        let bytes = writer.into_bytes();
        let mut reader = ByteReader::new(&bytes);
        let decoded = CharacterState::decode(&mut reader)?;
        reader.finish()?;
        Ok(decoded)
    }

    #[test]
    fn a_character_survives_a_packet() {
        let mut state = CharacterState::standing_at(Vec3::new(1.0, -2.0, 0.5));
        state.velocity = Vec3::new(0.5, 4.0, -1.0);
        assert_eq!(through_a_packet(&state), Ok(state));
        state.locomotion = Locomotion::Airborne;
        state.stance = StanceState::settled(Stance::Crouched);
        assert_eq!(through_a_packet(&state), Ok(state));
    }

    #[test]
    fn states_are_compared_within_what_machines_round_differently() {
        let state = CharacterState::standing_at(Vec3::new(1.0, -2.0, 0.5));
        let mut rounded = state;
        rounded.position.x += POSITION_TOLERANCE / 2.0;
        rounded.velocity.y += VELOCITY_TOLERANCE / 2.0;
        assert!(state.is_close_to(&rounded));

        let mut moved = state;
        moved.position.x += 10.0 * POSITION_TOLERANCE;
        assert!(!state.is_close_to(&moved));
        let mut faster = state;
        faster.velocity.z -= 10.0 * VELOCITY_TOLERANCE;
        assert!(!state.is_close_to(&faster));
        let mut airborne = state;
        airborne.locomotion = Locomotion::Airborne;
        assert!(!state.is_close_to(&airborne));
        let mut crouched = state;
        crouched.stance = StanceState::settled(Stance::Crouched);
        assert!(!state.is_close_to(&crouched));
    }

    #[test]
    fn an_impossible_character_is_refused() {
        let mut state = CharacterState::standing_at(Vec3::ZERO);
        state.position.x = f32::NAN;
        assert!(through_a_packet(&state).is_err());

        let mut writer = ByteWriter::new();
        CharacterState::standing_at(Vec3::ZERO).encode(&mut writer);
        let mut bytes = writer.into_bytes();
        if let Some(locomotion) = bytes.last_mut() {
            *locomotion = 9;
        }
        assert!(CharacterState::decode(&mut ByteReader::new(&bytes)).is_err());
        assert!(CharacterState::decode(&mut ByteReader::new(&bytes[..10])).is_err());
    }

    #[test]
    fn an_intent_survives_a_packet() {
        let intent = MovementIntent {
            forward: 1.0,
            right: -1.0,
            sprint: true,
            jump: false,
            toggle_crouch: true,
            toggle_prone: false,
            fire: true,
            cycle_fire_mode: false,
            zeroing_up: true,
            zeroing_down: false,
            view: ViewAngles::new(1.0, -0.5),
        };
        let mut writer = ByteWriter::new();
        intent.encode(&mut writer);
        let bytes = writer.into_bytes();
        assert_eq!(
            MovementIntent::decode(&mut ByteReader::new(&bytes)),
            Ok(intent)
        );
    }

    #[test]
    fn an_intent_no_key_can_ask_for_is_refused() {
        let encoded = |intent: MovementIntent| {
            let mut writer = ByteWriter::new();
            intent.encode(&mut writer);
            writer.into_bytes()
        };
        let too_fast = encoded(MovementIntent {
            forward: 2.0,
            ..MovementIntent::default()
        });
        assert!(MovementIntent::decode(&mut ByteReader::new(&too_fast)).is_err());
        let not_a_number = encoded(MovementIntent {
            right: f32::NAN,
            ..MovementIntent::default()
        });
        assert!(MovementIntent::decode(&mut ByteReader::new(&not_a_number)).is_err());
    }

    #[test]
    fn a_held_key_keeps_asking_but_a_press_does_not() {
        let intent = MovementIntent {
            forward: 1.0,
            sprint: true,
            jump: true,
            toggle_crouch: true,
            toggle_prone: true,
            fire: true,
            cycle_fire_mode: true,
            zeroing_up: true,
            zeroing_down: true,
            ..MovementIntent::default()
        };
        assert_eq!(
            intent.without_presses(),
            MovementIntent {
                forward: 1.0,
                sprint: true,
                fire: true,
                ..MovementIntent::default()
            }
        );
    }
}
