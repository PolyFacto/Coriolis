//! Projectiles: points that fly under gravity and air drag, go through
//! matter or bounce off it, and stop in what they cannot cross.
//!
//! Everything that is fired goes through here. A projectile is a position
//! and a velocity, advanced step by step; each step tests the whole stretch
//! travelled against the scenery and the hit zones of the characters, so
//! nothing is ever flown through unnoticed, whatever the speed. It is not a
//! physics body. A bullet and, later, a rocket differ by their values and
//! by what happens when they stop, not by how they fly.
//!
//! At each surface of the scenery a round bounces, goes through or stops,
//! by the laws of [`crate::penetration`], and flies what is left of the
//! step from where that leaves it. The first character it meets still
//! stops it: going through a body comes with the real body and its armour.
//!
//! Air drag is one value: a projectile is slowed by `drag × speed ×
//! velocity`, so on a flat shot its speed falls as `exp(-drag × distance)`.
//! Within a step the slowing is worked out exactly rather than by small
//! increments, which keeps a flight the same wherever step boundaries fall.

use coriolis_core::math::{Vec3, WORLD_UP};

use crate::collision::{CollisionWorld, SURFACE_SKIN, ShotHit};
use crate::hit_zones::{HitZone, HitZones};
use crate::penetration::{
    Crossed, Penetration, bounce, impact_angle, impact_draw, mirrored, sheet_path,
};
use crate::surface::{Crossing, Matter, SurfaceId, SurfaceTypes};

/// Shortest stretch of flight, in metres, that is tested for an impact.
/// Below it a direction cannot be told.
const MIN_TESTED_LENGTH: f32 = 1e-6;

/// Most surfaces of the scenery a round may go through or bounce off in
/// its life, both together; it stops on the next one. A row of panes costs
/// a round almost no speed: this is what bounds the cost of a step and the
/// number of events a round sends.
pub const MAX_SCENERY_IMPACTS: u8 = 12;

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

/// Everything that decides the flight of a round of one munition.
#[derive(Debug, Clone, Copy)]
pub struct Flight<'a> {
    /// What bends its flight.
    pub ballistics: Ballistics,
    /// When it is removed for having met nothing.
    pub limits: FlightLimits,
    /// What it brings to an impact.
    pub penetration: Penetration,
    /// Most times it may bounce.
    pub max_bounces: u8,
    /// What each surface type does to it.
    pub surfaces: &'a SurfaceTypes,
}

/// What a round went through since it was fired.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Encounters {
    /// Number of surfaces of the scenery it went through.
    pub crossings: u8,
    /// Number of times it bounced.
    pub bounces: u8,
    /// Speed it lost in matter and at bounces, in metres per second.
    pub speed_lost: f32,
}

impl Encounters {
    /// Number of surfaces of the scenery it went through or bounced off.
    #[must_use]
    pub fn impacts(self) -> u8 {
        self.crossings.saturating_add(self.bounces)
    }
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
    /// What it went through so far.
    pub encounters: Encounters,
    /// The seed of its draws, see [`crate::penetration::round_seed`].
    pub seed: u64,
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
            encounters: Encounters::default(),
            seed: 0,
        }
    }

    /// The same projectile with `seed` as the seed of its draws.
    #[must_use]
    pub fn with_seed(self, seed: u64) -> Self {
        Self { seed, ..self }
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
            position: self.position + direction * travelled,
            velocity: direction * (speed / slowing) + half_fall,
            flight_time: self.flight_time + seconds,
            ..*self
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
    /// Where it met what stopped it: for a round that stayed in matter,
    /// where it went in.
    pub point: Vec3,
    /// What stopped it.
    pub struck: Struck,
    /// Distance from where it was fired, in a straight line, in metres.
    pub distance: f32,
    /// Seconds it flew.
    pub flight_time: f32,
    /// Its speed when it stopped, in metres per second.
    pub speed: f32,
    /// How deep in the matter of the scenery it stopped, in metres; zero
    /// on a surface nothing goes through and in a character.
    pub depth: f32,
    /// What it went through before it stopped.
    pub encounters: Encounters,
}

/// What a surface of the scenery did to a round that did not stop there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PassageKind {
    /// The round went through this much matter, in metres.
    Crossed {
        /// Matter crossed along the way of the round, in metres.
        thickness: f32,
    },
    /// The round bounced off the surface, which it met at this angle, in
    /// radians: 0 is grazing.
    Bounced {
        /// Angle between the round and the surface, in radians.
        angle: f32,
    },
}

/// A surface of the scenery a round went through or bounced off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Passage {
    /// What happened.
    pub kind: PassageKind,
    /// What the surface is made of.
    pub surface: SurfaceId,
    /// Where the round met the surface.
    pub entry: Vec3,
    /// Where it left the matter; where it met the surface, for a bounce
    /// and for a sheet.
    pub exit: Vec3,
    /// Its speed as it met the surface, in metres per second.
    pub speed_in: f32,
    /// Its velocity as it left, in metres per second.
    pub velocity_out: Vec3,
}

/// Outcome of one step of a projectile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ProjectileStep {
    /// It flies on.
    Flying(Projectile),
    /// It stopped.
    Stopped(Impact),
    /// It met nothing for too long, or left the scene.
    Expired,
}

/// What a round touches first on a stretch of its way.
#[derive(Clone, Copy)]
enum Touched {
    Scenery(ShotHit),
    Body { index: usize, zone: HitZone },
}

impl Surroundings<'_> {
    /// The first thing touched on the straight way from `from` to `to`:
    /// how far along that way, the unit vector of the way, and what. The
    /// scenery wins a tie.
    fn first_touched(&self, from: Vec3, to: Vec3) -> Option<(f32, Vec3, Touched)> {
        let way = to - from;
        let length = way.length();
        if length < MIN_TESTED_LENGTH {
            return None;
        }
        let direction = way / length;
        let mut nearest = self
            .world
            .cast_shot_ray(from, direction, length)
            .map(|shot| (shot.hit.distance, Touched::Scenery(shot)));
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
                    nearest = Some((hit.distance, Touched::Body { index, zone }));
                }
            }
        }
        nearest.map(|(distance, touched)| (distance / length, direction, touched))
    }

    /// The first thing met on the straight way from `from` to `to`, and
    /// how far along that way, as a share of it. The scenery wins a tie.
    #[must_use]
    pub fn first_met(&self, from: Vec3, to: Vec3) -> Option<(f32, Struck)> {
        self.first_touched(from, to).map(|(share, _, touched)| {
            let struck = match touched {
                Touched::Scenery(shot) => Struck::Scenery(shot.surface),
                Touched::Body { index, zone } => Struck::Body { index, zone },
            };
            (share, struck)
        })
    }
}

/// A round as it meets a surface of the scenery.
#[derive(Clone, Copy)]
struct Meeting {
    /// Where.
    point: Vec3,
    /// The unit vector it flies along.
    direction: Vec3,
    /// Its speed, in metres per second.
    speed: f32,
    /// The surface.
    shot: ShotHit,
}

/// What a surface of the scenery does to a round.
enum Met {
    /// The round flies on from `position`.
    Passed { passage: Passage, position: Vec3 },
    /// The round stops, this deep in the matter.
    Stopped { depth: f32 },
}

impl Flight<'_> {
    /// What the surface a round meets does to it: it bounces when the
    /// angle, the bounces it has left and its draw allow; otherwise it
    /// goes through when the matter ends within what it can still cross;
    /// otherwise it stops.
    fn meet(&self, round: &Projectile, meeting: Meeting, world: &dyn CollisionWorld) -> Met {
        let Meeting {
            point,
            direction,
            speed,
            shot,
        } = meeting;
        let impacts = round.encounters.impacts();
        if impacts >= MAX_SCENERY_IMPACTS {
            return Met::Stopped { depth: 0.0 };
        }
        let surface = self.surfaces.get(shot.surface);
        // The side of the surface the round comes from.
        let normal = if shot.hit.normal.dot(direction) > 0.0 {
            -shot.hit.normal
        } else {
            shot.hit.normal
        };
        let passed = |kind, exit: Vec3, velocity_out, position| Met::Passed {
            passage: Passage {
                kind,
                surface: shot.surface,
                entry: point,
                exit,
                speed_in: speed,
                velocity_out,
            },
            position,
        };

        if round.encounters.bounces < self.max_bounces {
            let angle = impact_angle(direction, normal);
            let draw = impact_draw(round.seed, impacts);
            if let Some(speed_kept) = bounce(surface.ricochet, angle, draw)
                && speed * speed_kept >= self.penetration.spent_speed
            {
                return passed(
                    PassageKind::Bounced { angle },
                    point,
                    mirrored(direction, normal) * (speed * speed_kept),
                    point + normal * SURFACE_SKIN,
                );
            }
        }

        let (Crossing::SpeedLossPerCm(loss), Some(reach)) = (
            surface.crossing,
            self.penetration.reach(surface.crossing, speed),
        ) else {
            return Met::Stopped { depth: 0.0 };
        };
        let (thickness, exit) = match shot.matter {
            // A sheet has no other side to find: the round leaves from
            // where it met it.
            Matter::Sheet { thickness } => (sheet_path(thickness, direction, normal), point),
            Matter::Solid => {
                let is_crossed = |id: SurfaceId| self.surfaces.get(id).crossing != Crossing::Never;
                match world.solid_exit(point, direction, reach, &is_crossed) {
                    Some(thickness) => (thickness, point + direction * thickness),
                    None => return Met::Stopped { depth: reach },
                }
            }
        };
        match self.penetration.crossed(loss, speed, thickness) {
            Crossed::Through(speed_out) => passed(
                PassageKind::Crossed { thickness },
                exit,
                direction * speed_out,
                exit + direction * SURFACE_SKIN,
            ),
            Crossed::Stuck(depth) => Met::Stopped { depth },
        }
    }
}

/// Advances a projectile by one simulation step of `seconds`: it flies,
/// and the whole stretch it travelled is tested. A round that goes through
/// a surface of the scenery or bounces off it flies what is left of the
/// step from there, and may do so several times in one step; each time is
/// added to `passages`, in order.
#[must_use]
pub fn step_projectile(
    projectile: &Projectile,
    flight: &Flight<'_>,
    surroundings: &Surroundings<'_>,
    seconds: f32,
    passages: &mut Vec<Passage>,
) -> ProjectileStep {
    let mut round = *projectile;
    let mut seconds_left = seconds;
    loop {
        let next = round.advanced(flight.ballistics, seconds_left);
        let Some((share, direction, touched)) =
            surroundings.first_touched(round.position, next.position)
        else {
            let limits = flight.limits;
            return if next.flight_time >= limits.max_flight_time
                || next.position.z < limits.fall_limit
            {
                ProjectileStep::Expired
            } else {
                ProjectileStep::Flying(next)
            };
        };
        let point = round.position.lerp(next.position, share);
        let (speed_before, speed_after) = (round.velocity.length(), next.velocity.length());
        let speed = speed_before + (speed_after - speed_before) * share;
        let flight_time = round.flight_time + seconds_left * share;
        let stopped = |struck, depth| {
            ProjectileStep::Stopped(Impact {
                point,
                struck,
                distance: point.distance(round.origin),
                flight_time,
                speed,
                depth,
                encounters: round.encounters,
            })
        };
        let shot = match touched {
            Touched::Body { index, zone } => return stopped(Struck::Body { index, zone }, 0.0),
            Touched::Scenery(shot) => shot,
        };
        let meeting = Meeting {
            point,
            direction,
            speed,
            shot,
        };
        match flight.meet(&round, meeting, surroundings.world) {
            Met::Stopped { depth } => return stopped(Struck::Scenery(shot.surface), depth),
            Met::Passed { passage, position } => {
                let encounters = &mut round.encounters;
                match passage.kind {
                    PassageKind::Crossed { .. } => encounters.crossings += 1,
                    PassageKind::Bounced { .. } => encounters.bounces += 1,
                }
                encounters.speed_lost += speed - passage.velocity_out.length();
                round.position = position;
                round.velocity = passage.velocity_out;
                // The time spent in matter is not counted.
                round.flight_time = flight_time;
                seconds_left *= 1.0 - share;
                passages.push(passage);
            }
        }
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
