//! Tuning values of shooting, read from a data file.
//!
//! What belongs to the munition (speed, drag, damage) is kept apart from
//! what belongs to the weapon (rate of fire, modes, spread, barrel
//! position), so that calibres and weapons can later be entries of their
//! own.

use std::fmt;

use coriolis_core::data::{InvalidValue, Record, require, require_not_negative, require_positive};
use serde::{Deserialize, Serialize};

use crate::penetration::Penetration;
use crate::projectile::{Ballistics, Flight, FlightLimits};
use crate::surface::SurfaceTypes;
use crate::zeroing;

/// Longest time a projectile may be left to fly, in seconds. With the rate
/// of fire it bounds how many projectiles a server simulates at once.
const MAX_FLIGHT_TIME: f32 = 10.0;

/// Highest rate of fire a weapon may have, in rounds per minute: one round
/// per step at the highest simulation rate under consideration, 120 steps
/// per second.
const MAX_ROUNDS_PER_MINUTE: f32 = 7200.0;

/// Widest spread a weapon may have, in degrees: beyond a right angle it
/// would fire backwards.
const MAX_SPREAD_DEGREES: f32 = 90.0;

/// Most fire modes or zeroing distances a weapon may list: the one in use
/// is told to clients as one byte.
const MAX_LIST_LENGTH: usize = 255;

/// Number of seconds in a minute.
const SECONDS_PER_MINUTE: f32 = 60.0;

/// Every value that shapes shooting.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShootingTuning {
    /// Downward acceleration of projectiles, in metres per second squared.
    pub gravity: f32,
    /// Seconds after which a projectile that met nothing is removed.
    pub max_flight_time: f32,
    /// Most times a round may bounce; one that has bounced that often
    /// goes through what it meets next, or stops there.
    pub max_bounces: u8,
    /// What is fired.
    pub munition: Munition,
    /// What fires it.
    pub weapon: WeaponTuning,
    /// Where a character can be hit.
    pub hit_zones: HitZonesTuning,
}

/// What belongs to the round that is fired.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Munition {
    /// Speed at the muzzle, in metres per second.
    pub muzzle_speed: f32,
    /// Air drag, per metre: the share of its speed a projectile loses over
    /// each metre flown. Zero keeps the speed.
    pub drag: f32,
    /// Damage of a hit before the multiplier of the zone.
    pub damage: f32,
    /// How well a round goes through matter: with twice the penetration
    /// it loses half as much speed in the same matter.
    pub penetration: f32,
    /// Speed, in metres per second, under which a round that crossed
    /// matter or bounced is spent: it stays where it is.
    pub spent_speed: f32,
}

/// What belongs to the weapon that fires.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WeaponTuning {
    /// Rate of fire, in rounds per minute.
    pub rounds_per_minute: f32,
    /// The fire modes the mode key cycles through; the first is the one a
    /// weapon starts in.
    pub fire_modes: Vec<FireMode>,
    /// Half angle of the cone shots are scattered in, in degrees.
    pub spread_degrees: f32,
    /// Where the muzzle is, from the eye.
    pub muzzle: MuzzleOffset,
    /// The distances the weapon can be zeroed at.
    pub zeroing: ZeroingTuning,
    /// One round in this many leaves a tracer.
    pub tracer_interval: u32,
    /// Whether the weapon fires while its holder sprints.
    pub fires_while_sprinting: bool,
    /// Whether the weapon fires while its holder vaults.
    pub fires_while_vaulting: bool,
}

/// How a weapon fires while its trigger is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum FireMode {
    /// One round per pull of the trigger.
    Single,
    /// This many rounds per pull, even when the trigger is released.
    Burst(u8),
    /// Rounds for as long as the trigger is held.
    Automatic,
}

impl fmt::Display for FireMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Single => f.write_str("single shot"),
            Self::Burst(rounds) => write!(f, "burst of {rounds}"),
            Self::Automatic => f.write_str("automatic"),
        }
    }
}

/// Where the muzzle is, from the eye and along the view, in metres.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MuzzleOffset {
    /// Below the eye.
    pub down: f32,
    /// To the right of the eye.
    pub right: f32,
    /// Ahead of the eye.
    pub forward: f32,
}

/// The distances a weapon can be zeroed at.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ZeroingTuning {
    /// The distances, in metres, shortest first. None gives a weapon with
    /// no zeroing, whose barrel is parallel to the view.
    pub distances: Vec<f32>,
    /// The distance a weapon starts on, which is one of the list. It means
    /// nothing while the list is empty.
    pub initial: f32,
}

/// Where a character can be hit: three zones, each an upright capsule on
/// the axis of the character.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HitZonesTuning {
    /// The head.
    pub head: HitZoneShape,
    /// The torso.
    pub torso: HitZoneShape,
    /// The legs.
    pub legs: HitZoneShape,
}

/// One hit zone.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HitZoneShape {
    /// Where the zone starts, as a share of the height of the body: 0 is
    /// the feet.
    pub from: f32,
    /// Where the zone ends, as a share of the height of the body: 1 is the
    /// top of the head.
    pub to: f32,
    /// Radius of the zone, in metres. It is brought down to the radius of
    /// the character's volume, and to half the height of the zone, when it
    /// is larger: a zone never sticks out of the character.
    pub radius: f32,
    /// What the damage of a munition is multiplied by in this zone.
    pub damage_multiplier: f32,
}

impl ShootingTuning {
    /// What bends the flight of the weapon's munition.
    #[must_use]
    pub fn ballistics(&self) -> Ballistics {
        Ballistics {
            gravity: self.gravity,
            drag: self.munition.drag,
        }
    }

    /// Everything that decides the flight of a round of the weapon's
    /// munition, in a scene whose lowest useful height is `fall_limit` and
    /// whose surface types are `surfaces`.
    #[must_use]
    pub fn flight<'a>(&self, fall_limit: f32, surfaces: &'a SurfaceTypes) -> Flight<'a> {
        Flight {
            ballistics: self.ballistics(),
            limits: self.flight_limits(fall_limit),
            penetration: self.penetration(),
            max_bounces: self.max_bounces,
            surfaces,
        }
    }

    /// What the weapon's munition brings to an impact.
    #[must_use]
    pub fn penetration(&self) -> Penetration {
        Penetration {
            power: self.munition.penetration,
            spent_speed: self.munition.spent_speed,
        }
    }

    /// When a projectile that met nothing is removed, in a scene whose
    /// lowest useful height is `fall_limit`.
    #[must_use]
    pub fn flight_limits(&self, fall_limit: f32) -> FlightLimits {
        FlightLimits {
            max_flight_time: self.max_flight_time,
            fall_limit,
        }
    }
}

impl WeaponTuning {
    /// Seconds between two rounds.
    #[must_use]
    pub fn shot_interval(&self) -> f32 {
        SECONDS_PER_MINUTE / self.rounds_per_minute
    }

    /// Half angle of the cone shots are scattered in, in radians.
    #[must_use]
    pub fn spread(&self) -> f32 {
        self.spread_degrees.to_radians()
    }

    /// Whether round number `shot` of a weapon leaves a tracer.
    #[must_use]
    pub fn leaves_tracer(&self, shot: u32) -> bool {
        shot.is_multiple_of(self.tracer_interval)
    }
}

impl ZeroingTuning {
    /// Where the distance a weapon starts on is in the list; the start of
    /// the list when there is no such distance.
    #[must_use]
    pub fn initial_index(&self) -> u8 {
        let index = self
            .distances
            .iter()
            .position(|distance| is_same_distance(*distance, self.initial));
        u8::try_from(index.unwrap_or(0)).unwrap_or(0)
    }
}

/// Whether two distances of a data file are the same one.
fn is_same_distance(a: f32, b: f32) -> bool {
    (a - b).abs() <= f32::EPSILON * a.abs().max(b.abs())
}

impl HitZoneShape {
    fn validate(&self, fields: [&'static str; 4]) -> Result<(), InvalidValue> {
        let [from, to, radius, multiplier] = fields;
        require(
            (0.0..1.0).contains(&self.from),
            from,
            "be between 0 and 1, 1 excluded",
        )?;
        require(
            self.to > self.from && self.to <= 1.0,
            to,
            "be above the start of the zone and at most 1",
        )?;
        require_positive(self.radius, radius)?;
        require_not_negative(self.damage_multiplier, multiplier)
    }
}

impl Record for ShootingTuning {
    fn validate(&self) -> Result<(), InvalidValue> {
        require_not_negative(self.gravity, "gravity")?;
        require(
            self.max_flight_time > 0.0 && self.max_flight_time <= MAX_FLIGHT_TIME,
            "max_flight_time",
            "be greater than zero and at most 10 seconds",
        )?;
        require_positive(self.munition.muzzle_speed, "munition.muzzle_speed")?;
        require_not_negative(self.munition.drag, "munition.drag")?;
        require_not_negative(self.munition.damage, "munition.damage")?;
        require_positive(self.munition.penetration, "munition.penetration")?;
        require(
            self.munition.spent_speed >= 0.0
                && self.munition.spent_speed < self.munition.muzzle_speed,
            "munition.spent_speed",
            "be zero or more and under the muzzle speed",
        )?;

        let weapon = &self.weapon;
        require(
            weapon.rounds_per_minute > 0.0 && weapon.rounds_per_minute <= MAX_ROUNDS_PER_MINUTE,
            "weapon.rounds_per_minute",
            "be greater than zero and at most 7200",
        )?;
        require(
            (1..=MAX_LIST_LENGTH).contains(&weapon.fire_modes.len())
                && !weapon.fire_modes.contains(&FireMode::Burst(0)),
            "weapon.fire_modes",
            "list between 1 and 255 modes, and no burst of zero rounds",
        )?;
        require(
            (0.0..MAX_SPREAD_DEGREES).contains(&weapon.spread_degrees),
            "weapon.spread_degrees",
            "be between 0 and 90 degrees, 90 excluded",
        )?;
        let muzzle = &weapon.muzzle;
        require(muzzle.down.is_finite(), "weapon.muzzle.down", "be a number")?;
        require(
            muzzle.right.is_finite(),
            "weapon.muzzle.right",
            "be a number",
        )?;
        require_not_negative(muzzle.forward, "weapon.muzzle.forward")?;
        require(
            weapon.tracer_interval >= 1,
            "weapon.tracer_interval",
            "be at least 1",
        )?;

        let distances = &weapon.zeroing.distances;
        require(
            distances.len() <= MAX_LIST_LENGTH
                && distances
                    .iter()
                    .all(|distance| distance.is_finite() && *distance > muzzle.forward)
                && distances.is_sorted_by(|nearer, farther| nearer < farther),
            "weapon.zeroing.distances",
            "list at most 255 distances beyond the muzzle, shortest first",
        )?;
        require(
            distances.is_empty()
                || distances
                    .iter()
                    .any(|distance| is_same_distance(*distance, weapon.zeroing.initial)),
            "weapon.zeroing.initial",
            "be one of weapon.zeroing.distances",
        )?;

        let zones = &self.hit_zones;
        zones.head.validate([
            "hit_zones.head.from",
            "hit_zones.head.to",
            "hit_zones.head.radius",
            "hit_zones.head.damage_multiplier",
        ])?;
        zones.torso.validate([
            "hit_zones.torso.from",
            "hit_zones.torso.to",
            "hit_zones.torso.radius",
            "hit_zones.torso.damage_multiplier",
        ])?;
        zones.legs.validate([
            "hit_zones.legs.from",
            "hit_zones.legs.to",
            "hit_zones.legs.radius",
            "hit_zones.legs.damage_multiplier",
        ])?;

        // Last, because it flies the munition and so needs every other
        // value to be usable.
        zeroing::angles(self).map(|_| ())
    }
}

/// The shooting values as they are used: the tuning, and what is worked out
/// from it once instead of at every shot.
#[derive(Debug, Clone, PartialEq)]
pub struct Shooting {
    tuning: ShootingTuning,
    /// The angle the barrel is raised by for each zeroing distance, in
    /// radians.
    zeroing_angles: Vec<f32>,
}

impl Shooting {
    /// Prepares tuning values for use. The server and its clients get the
    /// same angles from the same values.
    ///
    /// # Errors
    ///
    /// Fails when the munition cannot reach one of the zeroing distances,
    /// which the checks of the data file refuse already.
    pub fn new(tuning: ShootingTuning) -> Result<Self, InvalidValue> {
        let zeroing_angles = zeroing::angles(&tuning)?;
        Ok(Self {
            tuning,
            zeroing_angles,
        })
    }

    /// The tuning values.
    #[must_use]
    pub fn tuning(&self) -> &ShootingTuning {
        &self.tuning
    }

    /// The angle the barrel is raised by, in radians, for the zeroing
    /// distance at `index` of the weapon's list. A weapon with no zeroing
    /// has its barrel parallel to the view.
    #[must_use]
    pub fn zeroing_angle(&self, index: u8) -> f32 {
        self.zeroing_angles
            .get(usize::from(index))
            .or(self.zeroing_angles.last())
            .copied()
            .unwrap_or(0.0)
    }
}
