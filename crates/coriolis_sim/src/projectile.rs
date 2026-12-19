//! Projectiles: points that fly under gravity and air drag, and stop at the
//! first thing they meet.
//!
//! Everything that is fired goes through here. A projectile is a position
//! and a velocity, advanced step by step; each step tests the whole stretch
//! travelled against the scenery and the hit zones of the characters, so
//! nothing is ever flown through, whatever the speed. It is not a physics
//! body. A bullet and, later, a rocket differ by their values and by what
//! happens when they stop, not by how they fly.
//!
//! Air drag is one value: a projectile is slowed by `drag × speed ×
//! velocity`, so on a flat shot its speed falls as `exp(-drag × distance)`.
//! Within a step the slowing is worked out exactly rather than by small
//! increments, which keeps a flight the same wherever step boundaries fall.

use coriolis_core::math::{Vec3, WORLD_UP};

use crate::collision::CollisionWorld;
use crate::hit_zones::{HitZone, HitZones};
use crate::surface::SurfaceId;

/// Shortest stretch of flight, in metres, that is tested for an impact.
/// Below it a direction cannot be told.
const MIN_TESTED_LENGTH: f32 = 1e-6;

/// What bends the flight of a projectile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ballistics {
    /// Downward acceleration, in metres per second squared.
    pub gravity: f32,
    /// Air drag, per metre.
    pub drag: f32,
}

/// When a projectile that met nothing is removed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlightLimits {
    /// Seconds after which it is removed.
    pub max_flight_time: f32,
    /// Height below which it has left the scene.
    pub fall_limit: f32,
}

/// A projectile in flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projectile {
    /// Where it was fired from.
    pub origin: Vec3,
    /// Where it is.
    pub position: Vec3,
    /// Its velocity, in metres per second.
    pub velocity: Vec3,
    /// Seconds since it was fired.
    pub flight_time: f32,
}

impl Projectile {
    /// A projectile that leaves `origin` at `velocity`.
    #[must_use]
    pub fn fired(origin: Vec3, velocity: Vec3) -> Self {
        Self {
            origin,
            position: origin,
            velocity,
            flight_time: 0.0,
        }
    }

    /// The projectile after `seconds` more of free flight.
    #[must_use]
    pub fn advanced(&self, ballistics: Ballistics, seconds: f32) -> Self {
        // Half of what gravity adds to the velocity comes before the drag
        // and half after it, which keeps the two in balance over the step.
        let half_fall = WORLD_UP * (-ballistics.gravity * seconds / 2.0);
        let falling = self.velocity + half_fall;
        let speed = falling.length();
        let direction = falling.normalize_or_zero();
        // Drag alone, exactly: the speed is divided by `slowing`.
        let slowing = 1.0 + ballistics.drag * speed * seconds;
        let travelled = if ballistics.drag > 0.0 {
            (ballistics.drag * speed * seconds).ln_1p() / ballistics.drag
        } else {
            speed * seconds
        };
        Self {
            origin: self.origin,
            position: self.position + direction * travelled,
            velocity: direction * (speed / slowing) + half_fall,
            flight_time: self.flight_time + seconds,
        }
    }

    /// Where a flight of `seconds` takes the projectile nearest to
    /// `place`, and when. Its path is taken for a straight line flown at a
    /// steady speed, which is off by far less than a character moves.
    ///
    /// A character moves while a projectile flies through a step. Whoever
    /// judges the projectile against a character looks that character up
    /// [`Passing::time_left`] before the end of the step: it is then found
    /// where it was when the projectile went by, not where it stood once
    /// the step was over.
    #[must_use]
    pub fn passing(&self, place: Vec3, seconds: f32) -> Passing {
        let path = self.velocity * seconds;
        let length_squared = path.length_squared();
        let share = if length_squared > 0.0 {
            ((place - self.position).dot(path) / length_squared).clamp(0.0, 1.0)
        } else {
            1.0
        };
        Passing {
            time_left: (1.0 - share) * seconds,
            distance: place.distance(self.position + path * share),
        }
    }
}

/// When and how near a projectile passes a place during a flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Passing {
    /// Seconds left of the flight when the projectile is at its nearest:
    /// the whole flight when that is as it starts, 0 when it only gets
    /// there as the flight ends.
    pub time_left: f32,
    /// How near it gets, in metres.
    pub distance: f32,
}

/// What a projectile can meet.
#[derive(Clone, Copy)]
pub struct Surroundings<'a> {
    /// The scenery.
    pub world: &'a dyn CollisionWorld,
    /// The hit zones of every character.
    pub bodies: &'a [HitZones],
    /// Where the shooter is in `bodies`, if it is there: a shooter is never
    /// hit by its own projectile.
    pub shooter: Option<usize>,
}

/// What stopped a projectile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Struck {
    /// The scenery, on a surface of this type.
    Scenery(SurfaceId),
    /// A character.
    Body {
        /// Where the character is in [`Surroundings::bodies`].
        index: usize,
        /// The zone that was hit.
        zone: HitZone,
    },
}

/// Where and how a projectile stopped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Impact {
    /// Where it stopped.
    pub point: Vec3,
    /// What stopped it.
    pub struck: Struck,
    /// Distance from where it was fired, in a straight line, in metres.
    pub distance: f32,
    /// Seconds it flew.
    pub flight_time: f32,
    /// Its speed when it stopped, in metres per second.
    pub speed: f32,
}

/// Outcome of one step of a projectile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ProjectileStep {
    /// It met nothing and flies on.
    Flying(Projectile),
    /// It stopped.
    Stopped(Impact),
    /// It met nothing for too long, or left the scene.
    Expired,
}

impl Surroundings<'_> {
    /// The first thing met on the straight way from `from` to `to`, and
    /// how far along that way, as a share of it. The scenery wins a tie.
    #[must_use]
    pub fn first_met(&self, from: Vec3, to: Vec3) -> Option<(f32, Struck)> {
        let way = to - from;
        let length = way.length();
        if length < MIN_TESTED_LENGTH {
            return None;
        }
        let direction = way / length;
        let mut nearest = self
            .world
            .cast_shot_ray(from, direction, length)
            .map(|shot| (shot.hit.distance, Struck::Scenery(shot.surface)));
        for (index, body) in self.bodies.iter().enumerate() {
            if self.shooter == Some(index) || !body.may_be_crossed(from, direction, length) {
                continue;
            }
            for zone in HitZone::ALL {
                let reach = nearest.map_or(length, |(distance, _)| distance);
                let hit = self
                    .world
                    .cast_ray_against(from, direction, reach, body.zone(zone));
                if let Some(hit) = hit
                    && hit.distance < reach
                {
                    nearest = Some((hit.distance, Struck::Body { index, zone }));
                }
            }
        }
        nearest.map(|(distance, struck)| (distance / length, struck))
    }
}

/// Advances a projectile by one simulation step of `seconds`: it flies,
/// then the whole stretch it travelled is tested.
#[must_use]
pub fn step_projectile(
    projectile: &Projectile,
    ballistics: Ballistics,
    limits: FlightLimits,
    surroundings: &Surroundings<'_>,
    seconds: f32,
) -> ProjectileStep {
    let next = projectile.advanced(ballistics, seconds);
    if let Some((share, struck)) = surroundings.first_met(projectile.position, next.position) {
        let point = projectile.position.lerp(next.position, share);
        let (speed_before, speed_after) = (projectile.velocity.length(), next.velocity.length());
        return ProjectileStep::Stopped(Impact {
            point,
            struck,
            distance: point.distance(projectile.origin),
            flight_time: projectile.flight_time + seconds * share,
            speed: speed_before + (speed_after - speed_before) * share,
        });
    }
    if next.flight_time >= limits.max_flight_time || next.position.z < limits.fall_limit {
        ProjectileStep::Expired
    } else {
        ProjectileStep::Flying(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: f32 = 1.0 / 60.0;
    const MUZZLE_SPEED: f32 = 900.0;
    const GRAVITY: f32 = 9.81;
    const DRAG: f32 = 0.00135;

    /// A level shot along +Y after `seconds`, flown in steps of `step` and
    /// a last shorter one.
    fn flown(ballistics: Ballistics, seconds: f32, step: f32) -> Projectile {
        let mut projectile = Projectile::fired(Vec3::ZERO, Vec3::Y * MUZZLE_SPEED);
        while projectile.flight_time + step < seconds {
            projectile = projectile.advanced(ballistics, step);
        }
        projectile.advanced(ballistics, seconds - projectile.flight_time)
    }

    /// Time a level shot takes to be `distance` away, from the closed form
    /// of a flight slowed by drag.
    fn time_to(distance: f32) -> f32 {
        ((DRAG * distance).exp() - 1.0) / (DRAG * MUZZLE_SPEED)
    }

    #[test]
    fn a_projectile_says_when_and_how_near_it_passes_a_place_during_a_step() {
        let projectile = Projectile::fired(Vec3::ZERO, Vec3::Y * MUZZLE_SPEED);
        let reach = MUZZLE_SPEED * STEP;
        let passing = |y: f32| projectile.passing(Vec3::new(2.0, y, 0.0), STEP);
        // A third of the way: two thirds of the step are left.
        assert!((passing(reach / 3.0).time_left - STEP * 2.0 / 3.0).abs() < 1e-6);
        assert!((passing(reach / 3.0).distance - 2.0).abs() < 1e-5);
        // Behind it or beyond its reach: the start and the end of the step.
        assert!((passing(-5.0).time_left - STEP).abs() < 1e-6);
        assert!((passing(-5.0).distance - 29.0_f32.sqrt()).abs() < 1e-5);
        assert!(passing(reach * 2.0).time_left.abs() < 1e-6);
        assert!((passing(reach + 3.0).distance - 13.0_f32.sqrt()).abs() < 1e-4);
        // A projectile that does not move stays where it is.
        let still = Projectile::fired(Vec3::ZERO, Vec3::ZERO).passing(Vec3::Y, STEP);
        assert!(still.time_left.abs() < 1e-6 && (still.distance - 1.0).abs() < 1e-6);
    }

    #[test]
    fn without_drag_a_bullet_follows_the_textbook_parabola() {
        let ballistics = Ballistics {
            gravity: GRAVITY,
            drag: 0.0,
        };
        for seconds in [0.1_f32, 0.33, 1.0] {
            let bullet = flown(ballistics, seconds, STEP);
            let expected = Vec3::new(
                0.0,
                MUZZLE_SPEED * seconds,
                -GRAVITY * seconds * seconds / 2.0,
            );
            assert!(
                bullet.position.abs_diff_eq(expected, 2e-3),
                "{}",
                bullet.position
            );
            assert!((bullet.velocity.y - MUZZLE_SPEED).abs() < 1e-3);
            assert!((bullet.velocity.z + GRAVITY * seconds).abs() < 1e-3);
        }
    }

    #[test]
    fn with_drag_speed_and_drop_match_the_closed_form() {
        /// Tolerance on the speed, in metres per second.
        const SPEED_TOLERANCE: f32 = 0.5;
        /// Tolerance on the drop, in metres.
        const DROP_TOLERANCE: f32 = 0.005;
        let ballistics = Ballistics {
            gravity: GRAVITY,
            drag: DRAG,
        };
        let slowing = DRAG * MUZZLE_SPEED;
        for distance in [100.0_f32, 200.0, 300.0] {
            let seconds = time_to(distance);
            let bullet = flown(ballistics, seconds, STEP);
            assert!((bullet.position.y - distance).abs() < 0.01, "{distance}");
            let speed = MUZZLE_SPEED * (-DRAG * distance).exp();
            assert!(
                (bullet.velocity.y - speed).abs() < SPEED_TOLERANCE,
                "{} at {distance}",
                bullet.velocity.y
            );
            let drop = GRAVITY
                * (seconds * seconds / 4.0 + seconds / (2.0 * slowing)
                    - (slowing * seconds).ln_1p() / (2.0 * slowing * slowing));
            assert!(
                (bullet.position.z + drop).abs() < DROP_TOLERANCE,
                "{} against {drop} at {distance}",
                -bullet.position.z
            );
        }
        // The starting values of the data file: about 600 m/s left at
        // 300 m, after about 0.4 s and 0.7 m of drop.
        let far = flown(ballistics, time_to(300.0), STEP);
        assert!((far.velocity.y - 600.0).abs() < 2.0);
        assert!((time_to(300.0) - 0.41).abs() < 0.01);
        assert!((far.position.z + 0.73).abs() < 0.01);
    }

    #[test]
    fn a_flight_does_not_depend_on_where_step_boundaries_fall() {
        let ballistics = Ballistics {
            gravity: GRAVITY,
            drag: DRAG,
        };
        let seconds = time_to(300.0);
        let reference = flown(ballistics, seconds, STEP);
        // From seven times shorter than a simulation step to twice longer.
        for step in [STEP / 7.0, STEP * 0.6, STEP * 1.3, STEP * 2.0] {
            let other = flown(ballistics, seconds, step);
            assert!(
                other.position.abs_diff_eq(reference.position, 2e-3),
                "{} against {} with steps of {step}",
                other.position,
                reference.position
            );
            assert!(other.velocity.abs_diff_eq(reference.velocity, 0.05));
        }
    }

    #[test]
    fn a_projectile_at_rest_only_falls() {
        let ballistics = Ballistics {
            gravity: GRAVITY,
            drag: DRAG,
        };
        let dropped = Projectile::fired(Vec3::ZERO, Vec3::ZERO).advanced(ballistics, 1.0);
        assert!(dropped.position.z < 0.0);
        assert!(dropped.position.truncate().length() < f32::EPSILON);
        assert!(dropped.position.is_finite() && dropped.velocity.is_finite());
    }
}
