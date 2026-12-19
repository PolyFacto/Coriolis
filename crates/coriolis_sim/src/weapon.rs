//! A weapon: its trigger, its fire modes, its rate of fire, and where its
//! shots leave from.
//!
//! Like a character, a weapon is a small plain state advanced by a pure
//! function of the previous state, the intent of the step and the tuning
//! values, so that it can later be predicted on a client.
//!
//! A bullet leaves from the muzzle and goes where the barrel points. The
//! muzzle is placed from the eye by three values of the weapon; the barrel
//! is the view raised by the zeroing angle. Whatever stands between the eye
//! and the muzzle takes the bullet.

use std::f32::consts::TAU;

use coriolis_core::bytes::{ByteError, ByteReader, ByteWriter};
use coriolis_core::ecs::{Component, DenseStorage};
use coriolis_core::math::{Vec3, ViewAngles};

use crate::character::{CharacterState, MovementIntent};
use crate::prediction::Predictable;
use crate::projectile::{Encounters, Impact, Projectile, Surroundings};
use crate::shooting_tuning::{FireMode, Shooting, WeaponTuning};

/// Farthest apart the times two weapons wait before their next round can
/// be, in seconds, and still be the same to a client that compares its
/// prediction with the server's state.
const COOLDOWN_TOLERANCE: f32 = 1e-5;

/// Everything that describes a weapon between two simulation steps. By
/// default it has not fired and is on the first fire mode and the first
/// zeroing distance of its lists.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WeaponState {
    /// Where the fire mode in use is in the weapon's list.
    fire_mode: u8,
    /// Where the zeroing distance in use is in the weapon's list.
    zeroing: u8,
    /// Seconds until the next round may leave.
    cooldown: f32,
    /// Rounds still to leave of a burst that started.
    burst_left: u8,
    /// Number of rounds fired so far. The count wraps around.
    shots_fired: u32,
    /// Whether the trigger was held during the previous step.
    trigger_held: bool,
}

impl Component for WeaponState {
    type Storage = DenseStorage<Self>;
}

/// A round that leaves during a step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shot {
    /// Number of the round for its weapon: the first one is number 1.
    pub number: u32,
    /// When it leaves, as a share of the step: 0 at its start. The bullet
    /// flies the rest of the step at once.
    pub moment: f32,
}

impl Shot {
    /// Seconds the round flies during the step it leaves in, when a step
    /// lasts `step_seconds`.
    #[must_use]
    pub fn seconds_left(&self, step_seconds: f32) -> f32 {
        (1.0 - self.moment) * step_seconds
    }
}

/// Outcome of one simulation step of a weapon.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponStep {
    /// The weapon after the step.
    pub state: WeaponState,
    /// The rounds that leave during the step, in order.
    pub shots: Vec<Shot>,
}

/// The index after `index` in a list of `length` entries, back to the
/// start after the last.
fn next_in_cycle(index: u8, length: usize) -> u8 {
    let next = (usize::from(index) + 1) % length.max(1);
    u8::try_from(next).unwrap_or(0)
}

/// The last index of a list of `length` entries.
fn last_index(length: usize) -> u8 {
    u8::try_from(length.saturating_sub(1)).unwrap_or(u8::MAX)
}

impl WeaponState {
    /// A weapon that has not fired, in its first fire mode and on the
    /// zeroing distance it starts on.
    #[must_use]
    pub fn new(tuning: &WeaponTuning) -> Self {
        Self {
            fire_mode: 0,
            zeroing: tuning.zeroing.initial_index(),
            cooldown: 0.0,
            burst_left: 0,
            shots_fired: 0,
            trigger_held: false,
        }
    }

    /// Where the fire mode in use is in the weapon's list.
    #[must_use]
    pub fn fire_mode_index(&self) -> u8 {
        self.fire_mode
    }

    /// Where the zeroing distance in use is in the weapon's list.
    #[must_use]
    pub fn zeroing_index(&self) -> u8 {
        self.zeroing
    }

    /// Number of rounds fired so far.
    #[must_use]
    pub fn shots_fired(&self) -> u32 {
        self.shots_fired
    }

    /// Writes the weapon to a packet.
    pub fn encode(&self, writer: &mut ByteWriter) {
        writer.u8(self.fire_mode);
        writer.u8(self.zeroing);
        writer.f32(self.cooldown);
        writer.u8(self.burst_left);
        writer.u32(self.shots_fired);
        writer.bool(self.trigger_held);
    }

    /// Reads a weapon from a packet.
    ///
    /// # Errors
    ///
    /// Fails when the packet is too short or holds a value no weapon can
    /// have.
    pub fn decode(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        let (fire_mode, zeroing) = (reader.u8()?, reader.u8()?);
        let cooldown = reader.f32()?;
        if cooldown < 0.0 {
            return Err(ByteError::Invalid("weapon cooldown"));
        }
        Ok(Self {
            fire_mode,
            zeroing,
            cooldown,
            burst_left: reader.u8()?,
            shots_fired: reader.u32()?,
            trigger_held: reader.bool()?,
        })
    }
}

impl Predictable for WeaponState {
    fn is_close_to(&self, other: &Self) -> bool {
        (self.cooldown - other.cooldown).abs() <= COOLDOWN_TOLERANCE
            && Self {
                cooldown: other.cooldown,
                ..*self
            } == *other
    }
}

impl WeaponTuning {
    /// The fire mode at `index` of the list, or the last one when the list
    /// became shorter than that.
    #[must_use]
    pub fn fire_mode(&self, index: u8) -> Option<FireMode> {
        self.fire_modes
            .get(usize::from(index))
            .or(self.fire_modes.last())
            .copied()
    }

    /// The zeroing distance at `index` of the list, or the last one when
    /// the list became shorter than that; nothing for a weapon with no
    /// zeroing.
    #[must_use]
    pub fn zeroing_distance(&self, index: u8) -> Option<f32> {
        let distances = &self.zeroing.distances;
        distances
            .get(usize::from(index))
            .or(distances.last())
            .copied()
    }

    /// Whether the weapon can fire in the hands of `holder`, who is asked
    /// `intent`: by default not while sprinting nor while vaulting.
    #[must_use]
    pub fn fires_for(&self, holder: &CharacterState, intent: &MovementIntent) -> bool {
        (self.fires_while_sprinting || !holder.is_sprinting(intent))
            && (self.fires_while_vaulting || !holder.is_vaulting())
    }
}

/// Advances a weapon by one simulation step of `seconds`. `may_fire` says
/// whether its holder is in a state to fire, see [`WeaponTuning::fires_for`].
///
/// The weapon keeps time finer than a step: a rate of fire that does not
/// divide a step evenly is exact on average, and each round says when
/// within the step it leaves. Whatever the intents ask, rounds never leave
/// faster than the weapon's rate.
#[must_use]
pub fn step_weapon(
    state: &WeaponState,
    intent: &MovementIntent,
    may_fire: bool,
    tuning: &WeaponTuning,
    seconds: f32,
) -> WeaponStep {
    let mut next = *state;
    let last_mode = last_index(tuning.fire_modes.len());
    let last_zeroing = last_index(tuning.zeroing.distances.len());
    next.fire_mode = next.fire_mode.min(last_mode);
    next.zeroing = next.zeroing.min(last_zeroing);
    if intent.cycle_fire_mode {
        next.fire_mode = next_in_cycle(next.fire_mode, tuning.fire_modes.len());
    }
    if intent.zeroing_up && next.zeroing < last_zeroing {
        next.zeroing += 1;
    }
    if intent.zeroing_down {
        next.zeroing = next.zeroing.saturating_sub(1);
    }
    let is_pulled = intent.fire && !state.trigger_held;
    next.trigger_held = intent.fire;

    let mut shots = Vec::new();
    let Some(mode) = tuning.fire_mode(next.fire_mode).filter(|_| may_fire) else {
        next.burst_left = 0;
        next.cooldown = (next.cooldown - seconds).max(0.0);
        return WeaponStep { state: next, shots };
    };
    match mode {
        FireMode::Burst(rounds) if is_pulled && next.burst_left == 0 => next.burst_left = rounds,
        FireMode::Burst(_) => {}
        FireMode::Single | FireMode::Automatic => next.burst_left = 0,
    }
    let mut single_is_due = is_pulled;
    // When, from the start of the step, the next round may leave.
    let mut time = next.cooldown;
    while time < seconds {
        let is_due = match mode {
            FireMode::Single => single_is_due,
            FireMode::Burst(_) => next.burst_left > 0,
            FireMode::Automatic => intent.fire,
        };
        if !is_due {
            break;
        }
        single_is_due = false;
        next.burst_left = next.burst_left.saturating_sub(1);
        next.shots_fired = next.shots_fired.wrapping_add(1);
        shots.push(Shot {
            number: next.shots_fired,
            moment: time / seconds,
        });
        time += tuning.shot_interval();
    }
    next.cooldown = (time - seconds).max(0.0);
    WeaponStep { state: next, shots }
}

/// Advances the weapon `holder` holds by one simulation step of `seconds`,
/// `holder` being the character as it is once it has moved for that step.
/// This is the one way a held weapon advances, on a server and in a
/// client's prediction alike.
#[must_use]
pub fn step_held_weapon(
    state: &WeaponState,
    holder: &CharacterState,
    intent: &MovementIntent,
    tuning: &WeaponTuning,
    seconds: f32,
) -> WeaponStep {
    step_weapon(
        state,
        intent,
        tuning.fires_for(holder, intent),
        tuning,
        seconds,
    )
}

/// Where a shot leaves from and where it goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aim {
    /// Where the shooter sees from.
    pub eye: Vec3,
    /// Where the bullet leaves the barrel.
    pub muzzle: Vec3,
    /// Unit vector the bullet leaves along.
    pub direction: Vec3,
}

/// Works out a shot from where the shooter sees from and looks.
///
/// The barrel is the view raised by `zeroing_angle` around the view's
/// right axis, so it stays parallel to the view sideways. The shot is then
/// scattered around the barrel within the weapon's spread: `scatter` is two
/// numbers from 0 to 1 that say where in the cone, the first how far from
/// its axis and the second which way around it. Whoever calls draws them.
#[must_use]
pub fn aim(
    eye: Vec3,
    view: ViewAngles,
    tuning: &WeaponTuning,
    zeroing_angle: f32,
    scatter: [f32; 2],
) -> Aim {
    let (forward, right) = (view.forward(), view.right());
    let up = right.cross(forward);
    let offset = &tuning.muzzle;
    let (raise_sin, raise_cos) = zeroing_angle.sin_cos();
    let barrel = forward * raise_cos + up * raise_sin;
    let barrel_up = right.cross(barrel);
    // The square root spreads shots evenly over the disc the cone cuts.
    let (off_axis_sin, off_axis_cos) = (tuning.spread() * scatter[0].sqrt()).sin_cos();
    let (around_sin, around_cos) = (TAU * scatter[1]).sin_cos();
    Aim {
        eye,
        muzzle: eye + forward * offset.forward + right * offset.right - up * offset.down,
        direction: barrel * off_axis_cos
            + (right * around_cos + barrel_up * around_sin) * off_axis_sin,
    }
}

/// A bullet as it leaves a weapon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Launch {
    /// The bullet at the moment it is fired.
    pub projectile: Projectile,
    /// What stood between the eye and the muzzle and took the bullet at
    /// once, if anything did. The bullet then counts as fired from the eye
    /// towards the muzzle.
    pub obstruction: Option<Impact>,
}

/// Fires a bullet at `muzzle_speed` along an aim.
#[must_use]
pub fn launch(aim: &Aim, muzzle_speed: f32, surroundings: &Surroundings<'_>) -> Launch {
    let Some((share, struck)) = surroundings.first_met(aim.eye, aim.muzzle) else {
        return Launch {
            projectile: Projectile::fired(aim.muzzle, aim.direction * muzzle_speed),
            obstruction: None,
        };
    };
    let towards_muzzle = (aim.muzzle - aim.eye).normalize_or_zero();
    let point = aim.eye.lerp(aim.muzzle, share);
    Launch {
        projectile: Projectile::fired(aim.eye, towards_muzzle * muzzle_speed),
        obstruction: Some(Impact {
            point,
            struck,
            distance: point.distance(aim.eye),
            flight_time: 0.0,
            speed: muzzle_speed,
            depth: 0.0,
            encounters: Encounters::default(),
        }),
    }
}

impl Shooting {
    /// Fires a round of `weapon` for a shooter who sees from `eye` and
    /// looks along `view`: the barrel is raised by the zeroing in use, and
    /// `scatter` says where in the spread the round goes, see [`aim`].
    #[must_use]
    pub fn fire(
        &self,
        eye: Vec3,
        view: ViewAngles,
        weapon: &WeaponState,
        scatter: [f32; 2],
        surroundings: &Surroundings<'_>,
    ) -> Launch {
        let tuning = self.tuning();
        let zeroing_angle = self.zeroing_angle(weapon.zeroing_index());
        let aim = aim(eye, view, &tuning.weapon, zeroing_angle, scatter);
        launch(&aim, tuning.munition.muzzle_speed, surroundings)
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::parse_record;

    use super::*;
    use crate::shooting_tuning::ShootingTuning;

    const STEP: f32 = 1.0 / 60.0;

    fn tuning() -> ShootingTuning {
        parse_record(include_str!("../../../data/shooting.ron")).unwrap()
    }

    /// A weapon that fired on automatic for a few steps.
    fn used(tuning: &WeaponTuning) -> WeaponState {
        let mut state = WeaponState::new(tuning);
        let firing = MovementIntent {
            fire: true,
            cycle_fire_mode: true,
            ..MovementIntent::default()
        };
        for _ in 0..7 {
            state = step_weapon(&state, &firing, true, tuning, STEP).state;
        }
        state
    }

    #[test]
    fn a_weapon_survives_a_packet_and_an_impossible_one_is_refused() {
        let tuning = tuning();
        let state = used(&tuning.weapon);
        assert!(state.shots_fired() > 0);
        let mut writer = ByteWriter::new();
        state.encode(&mut writer);
        let bytes = writer.into_bytes();
        assert_eq!(WeaponState::decode(&mut ByteReader::new(&bytes)), Ok(state));
        assert!(WeaponState::decode(&mut ByteReader::new(&bytes[..bytes.len() - 1])).is_err());

        let mut writer = ByteWriter::new();
        WeaponState {
            cooldown: -1.0,
            ..state
        }
        .encode(&mut writer);
        assert!(WeaponState::decode(&mut ByteReader::new(&writer.into_bytes())).is_err());
    }

    #[test]
    fn two_weapons_are_the_same_within_what_rounding_explains_only() {
        let tuning = tuning();
        let state = used(&tuning.weapon);
        let rounded = WeaponState {
            cooldown: state.cooldown + COOLDOWN_TOLERANCE / 2.0,
            ..state
        };
        assert!(state.is_close_to(&rounded));
        let later = WeaponState {
            cooldown: state.cooldown + 0.01,
            ..state
        };
        assert!(!state.is_close_to(&later));
        let one_more = WeaponState {
            shots_fired: state.shots_fired + 1,
            ..state
        };
        assert!(!state.is_close_to(&one_more));
    }

    #[test]
    fn a_held_weapon_does_not_fire_while_its_holder_sprints() {
        let tuning = tuning();
        let holder = CharacterState::standing_at(Vec3::ZERO);
        let state = WeaponState::new(&tuning.weapon);
        let firing = MovementIntent {
            fire: true,
            ..MovementIntent::default()
        };
        let sprinting = MovementIntent {
            forward: 1.0,
            sprint: true,
            ..firing
        };
        let fired = step_held_weapon(&state, &holder, &firing, &tuning.weapon, STEP);
        assert_eq!(fired.shots.len(), 1);
        assert!((fired.shots[0].seconds_left(STEP) - STEP).abs() < f32::EPSILON);
        let held = step_held_weapon(&state, &holder, &sprinting, &tuning.weapon, STEP);
        assert!(held.shots.is_empty());
    }
}
