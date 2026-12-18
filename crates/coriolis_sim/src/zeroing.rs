//! Zeroing: the small angle a barrel is raised by so that the bullet
//! crosses the line of sight at a chosen distance.
//!
//! The angle makes up for both the height between the eye and the muzzle
//! and the drop of the munition at that distance. It is the angle of a
//! level shot, as on a real rifle, and it is worked out once when tuning
//! values load, by flying the munition with the function every projectile
//! flies with.

use coriolis_core::data::InvalidValue;
use coriolis_core::math::{Vec3, ViewAngles, WORLD_FORWARD, WORLD_UP};

use crate::projectile::Projectile;
use crate::shooting_tuning::ShootingTuning;
use crate::weapon::aim;

/// Steepest angle a barrel can be raised or lowered by for zeroing, in
/// radians. A distance that takes more is out of reach.
const MAX_ANGLE: f32 = 10.0_f32.to_radians();

/// Step the munition is flown with to find an angle, in seconds. Flights
/// hardly depend on their step; this one is short so that the point where
/// the bullet passes the distance is found between two close positions.
const FLIGHT_STEP: f32 = 1.0 / 240.0;

/// Number of times the range of angles is halved: the angle is then known
/// to a few billionths of a radian.
const HALVINGS: u32 = 32;

/// Where a level shot is, above the line of sight, when it is `distance`
/// ahead of the eye with the barrel raised by `angle`. Nothing when the
/// munition never gets that far.
fn height_at(tuning: &ShootingTuning, angle: f32, distance: f32) -> Option<f32> {
    let aim = aim(
        Vec3::ZERO,
        ViewAngles::default(),
        &tuning.weapon,
        angle,
        [0.0; 2],
    );
    let ballistics = tuning.ballistics();
    let ahead = |projectile: &Projectile| projectile.position.dot(WORLD_FORWARD);
    let mut bullet = Projectile::fired(aim.muzzle, aim.direction * tuning.munition.muzzle_speed);
    while bullet.flight_time < tuning.max_flight_time {
        let next = bullet.advanced(ballistics, FLIGHT_STEP);
        let (before, after) = (ahead(&bullet), ahead(&next));
        if after <= before {
            return None;
        }
        if after >= distance {
            let share = (distance - before) / (after - before);
            return Some(bullet.position.lerp(next.position, share).dot(WORLD_UP));
        }
        bullet = next;
    }
    None
}

/// The angle that makes a level shot cross the line of sight at
/// `distance`, when there is one.
fn angle_for(tuning: &ShootingTuning, distance: f32) -> Option<f32> {
    let (mut low, mut high) = (-MAX_ANGLE, MAX_ANGLE);
    if height_at(tuning, low, distance)? > 0.0 || height_at(tuning, high, distance)? < 0.0 {
        return None;
    }
    for _ in 0..HALVINGS {
        let middle = f32::midpoint(low, high);
        if height_at(tuning, middle, distance)? < 0.0 {
            low = middle;
        } else {
            high = middle;
        }
    }
    Some(f32::midpoint(low, high))
}

/// The angle for each zeroing distance of the weapon, in radians.
pub(crate) fn angles(tuning: &ShootingTuning) -> Result<Vec<f32>, InvalidValue> {
    tuning
        .weapon
        .zeroing
        .distances
        .iter()
        .map(|distance| {
            angle_for(tuning, *distance).ok_or_else(|| {
                InvalidValue::new(
                    "weapon.zeroing.distances",
                    format!(
                        "only list distances the munition reaches: it does not reach {distance} m"
                    ),
                )
            })
        })
        .collect()
}
