//! Tuning values of character movement, read from a data file.

use coriolis_core::data::{InvalidValue, Record, require, require_not_negative, require_positive};
use serde::{Deserialize, Serialize};

use crate::character::Stance;
use crate::collision::Capsule;

/// Steepest slope angle that makes sense, in degrees: a vertical wall.
const VERTICAL_DEGREES: f32 = 90.0;

/// Every value that shapes how a character moves.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MovementTuning {
    /// Top speeds on the ground.
    pub speeds: Speeds,
    /// How fast the speed changes.
    pub inertia: Inertia,
    /// Downward acceleration while airborne, in metres per second squared.
    pub gravity: f32,
    /// Height a jump rises, in metres.
    pub jump_height: f32,
    /// Sideways speed given to a character that comes down on another one,
    /// in metres per second.
    pub slide_off_speed: f32,
    /// Volume and eye height in each stance, and how long changing takes.
    pub stances: Stances,
    /// What the character can walk on.
    pub ground: Ground,
    /// Climbing onto obstacles.
    pub vault: VaultTuning,
}

/// Top speeds on the ground, in metres per second.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Speeds {
    /// Standing.
    pub walk: f32,
    /// Standing, moving forwards with the sprint key held.
    pub sprint: f32,
    /// Crouched.
    pub crouched: f32,
    /// Prone.
    pub prone: f32,
}

/// How fast the speed changes, in metres per second squared.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Inertia {
    /// On the ground, towards the direction asked for.
    pub acceleration: f32,
    /// On the ground, when no direction is asked for.
    pub deceleration: f32,
    /// While airborne, towards the direction asked for.
    pub air_acceleration: f32,
}

/// Volume and eye height in each stance.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Stances {
    /// Radius of the character's capsule in every stance, in metres.
    pub radius: f32,
    /// Standing.
    pub standing: StanceShape,
    /// Crouched.
    pub crouched: StanceShape,
    /// Prone.
    pub prone: StanceShape,
    /// Seconds to go between standing and crouched.
    pub crouch_time: f32,
    /// Seconds to go prone or to get up from prone.
    pub prone_time: f32,
}

/// Size of the character in one stance, in metres.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StanceShape {
    /// Height of the capsule.
    pub height: f32,
    /// Height of the eyes above the feet.
    pub eye_height: f32,
}

/// What the character can walk on.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Ground {
    /// Tallest step climbed without jumping, in metres.
    pub step_height: f32,
    /// Steepest slope that can be walked on, in degrees.
    pub max_slope_degrees: f32,
}

/// Climbing onto obstacles with the jump key.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VaultTuning {
    /// How far ahead an obstacle can be, in metres.
    pub reach: f32,
    /// Lowest obstacle that is vaulted; lower ones are jumped. In metres.
    pub min_height: f32,
    /// Tallest obstacle passed quickly; taller ones are climbed. In metres.
    pub low_max_height: f32,
    /// Tallest obstacle that can be climbed, in metres.
    pub max_height: f32,
    /// Seconds a quick pass takes.
    pub low_time: f32,
    /// Seconds a climb takes.
    pub high_time: f32,
    /// Share of a vault spent rising, the rest being spent moving onto the
    /// obstacle; between 0 and 1.
    pub rise_share: f32,
    /// Widest angle between the view and the obstacle's face, in degrees: 0
    /// only accepts facing it squarely.
    pub max_facing_angle_degrees: f32,
}

impl MovementTuning {
    /// The character's capsule in a stance.
    #[must_use]
    pub fn capsule(&self, stance: Stance) -> Capsule {
        Capsule {
            radius: self.stances.radius,
            height: self.stances.shape(stance).height,
        }
    }

    /// Top speed on the ground in a stance, without sprinting.
    #[must_use]
    pub fn speed(&self, stance: Stance) -> f32 {
        match stance {
            Stance::Standing => self.speeds.walk,
            Stance::Crouched => self.speeds.crouched,
            Stance::Prone => self.speeds.prone,
        }
    }

    /// Upward speed at the start of a jump, in metres per second.
    #[must_use]
    pub fn jump_speed(&self) -> f32 {
        (2.0 * self.gravity * self.jump_height).sqrt()
    }
}

impl Stances {
    /// Size of the character in a stance.
    #[must_use]
    pub fn shape(&self, stance: Stance) -> &StanceShape {
        match stance {
            Stance::Standing => &self.standing,
            Stance::Crouched => &self.crouched,
            Stance::Prone => &self.prone,
        }
    }

    /// Seconds it takes to go from one stance to another.
    #[must_use]
    pub fn transition_time(&self, from: Stance, to: Stance) -> f32 {
        if from == Stance::Prone || to == Stance::Prone {
            self.prone_time
        } else {
            self.crouch_time
        }
    }
}

impl Ground {
    /// Smallest upward component of the normal of a surface that can be
    /// walked on.
    #[must_use]
    pub fn min_walkable_normal_z(&self) -> f32 {
        self.max_slope_degrees.to_radians().cos()
    }
}

impl VaultTuning {
    /// Smallest cosine of the angle between the view and the direction into
    /// the obstacle.
    #[must_use]
    pub fn min_facing_cosine(&self) -> f32 {
        self.max_facing_angle_degrees.to_radians().cos()
    }
}

fn require_angle(value: f32, field: &'static str) -> Result<(), InvalidValue> {
    require(
        value > 0.0 && value < VERTICAL_DEGREES,
        field,
        "be between 0 and 90 degrees",
    )
}

impl StanceShape {
    fn validate(
        &self,
        radius: f32,
        height_field: &'static str,
        eye_field: &'static str,
    ) -> Result<(), InvalidValue> {
        require(
            self.height.is_finite() && self.height >= 2.0 * radius,
            height_field,
            "be at least twice stances.radius",
        )?;
        require(
            self.eye_height > 0.0 && self.eye_height <= self.height,
            eye_field,
            "be above the feet and no higher than the stance's height",
        )
    }
}

impl Record for MovementTuning {
    fn validate(&self) -> Result<(), InvalidValue> {
        require_positive(self.speeds.walk, "speeds.walk")?;
        require_positive(self.speeds.sprint, "speeds.sprint")?;
        require_positive(self.speeds.crouched, "speeds.crouched")?;
        require_positive(self.speeds.prone, "speeds.prone")?;
        require_positive(self.inertia.acceleration, "inertia.acceleration")?;
        require_positive(self.inertia.deceleration, "inertia.deceleration")?;
        require_not_negative(self.inertia.air_acceleration, "inertia.air_acceleration")?;
        require_positive(self.gravity, "gravity")?;
        require_not_negative(self.jump_height, "jump_height")?;
        require_positive(self.slide_off_speed, "slide_off_speed")?;

        let stances = &self.stances;
        require_positive(stances.radius, "stances.radius")?;
        stances.standing.validate(
            stances.radius,
            "stances.standing.height",
            "stances.standing.eye_height",
        )?;
        stances.crouched.validate(
            stances.radius,
            "stances.crouched.height",
            "stances.crouched.eye_height",
        )?;
        stances.prone.validate(
            stances.radius,
            "stances.prone.height",
            "stances.prone.eye_height",
        )?;
        require(
            stances.crouched.height < stances.standing.height,
            "stances.crouched.height",
            "be lower than stances.standing.height",
        )?;
        require(
            stances.prone.height < stances.crouched.height,
            "stances.prone.height",
            "be lower than stances.crouched.height",
        )?;
        require_positive(stances.crouch_time, "stances.crouch_time")?;
        require_positive(stances.prone_time, "stances.prone_time")?;

        require_not_negative(self.ground.step_height, "ground.step_height")?;
        require_angle(self.ground.max_slope_degrees, "ground.max_slope_degrees")?;

        let vault = &self.vault;
        require_positive(vault.reach, "vault.reach")?;
        require_not_negative(vault.min_height, "vault.min_height")?;
        require(
            vault.low_max_height.is_finite() && vault.low_max_height >= vault.min_height,
            "vault.low_max_height",
            "be at least vault.min_height",
        )?;
        require(
            vault.max_height.is_finite() && vault.max_height >= vault.low_max_height,
            "vault.max_height",
            "be at least vault.low_max_height",
        )?;
        require_positive(vault.low_time, "vault.low_time")?;
        require_positive(vault.high_time, "vault.high_time")?;
        require(
            vault.rise_share > 0.0 && vault.rise_share < 1.0,
            "vault.rise_share",
            "be between 0 and 1, both excluded",
        )?;
        require_angle(
            vault.max_facing_angle_degrees,
            "vault.max_facing_angle_degrees",
        )
    }
}
