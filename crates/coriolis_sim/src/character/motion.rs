//! Moving a capsule through the world: sliding along what it touches,
//! climbing steps, staying on the ground and landing.

use coriolis_core::math::{Vec3, WORLD_FORWARD, WORLD_UP};

use super::{Locomotion, SKIN, horizontal};
use crate::collision::{Capsule, CollisionWorld, PlacedCapsule, SweepHit};
use crate::movement_tuning::MovementTuning;

/// Most surfaces a single move slides along before giving up.
const MAX_SLIDES: usize = 4;

/// Shortest move worth making, in metres.
const MIN_MOTION: f32 = 1e-5;

/// How much of the speed into a surface is removed when sliding along it.
/// Slightly more than all of it, so the capsule drifts off the surface
/// instead of scraping it.
const SLIDE_OVERCLIP: f32 = 1.001;

/// Smallest speed into a surface, in metres per second, that counts as
/// moving into it.
const INTO_SURFACE_TOLERANCE: f32 = 1e-4;

/// Closest the capsule may ever come to the world, in metres.
///
/// A move that is stopped ends a full skin away from what stopped it, but
/// collision queries only refuse to come closer than this. The difference is
/// room for rounding errors: a capsule resting a skin away from a wall or a
/// floor can move along it without the query mistaking it for an obstacle.
const CAST_CLEARANCE: f32 = SKIN / 2.0;

/// Smallest share of a move that goes straight into a surface, when working
/// out how far back to stop from it. It only guards a division: a move
/// stopped at a shallower angle simply does not advance.
const MIN_APPROACH: f32 = 1e-3;

/// Smallest horizontal part of a contact normal for the contact to act as a
/// wall on a horizontal move. Below it the contact is a floor or a ceiling.
const MIN_WALL_NORMAL: f32 = 0.01;

/// Smallest upward component of a contact normal for the contact to hold the
/// capsule up. Lower contacts are on the side of the capsule.
const MIN_SUPPORT_NORMAL_Z: f32 = 0.1;

/// How far from a contact point, away from the capsule's axis, the surface
/// under it is probed. It takes the probe off the edge the capsule may be
/// resting on, and is larger than the few millimetres by which a contact
/// point can be off.
const PROBE_NUDGE: f32 = 0.005;

/// How far above a contact point the probe of the surface starts, and how
/// far below it ends.
const PROBE_LIFT: f32 = 0.01;

/// Least extra distance climbing a step must gain over sliding, in metres.
const MIN_STEP_GAIN: f32 = 1e-4;

/// What stopped a move: the scenery or another character.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Contact {
    /// Where the move was stopped.
    pub(super) hit: SweepHit,
    /// Lowest point of the character that was met, when it was one.
    pub(super) character: Option<Vec3>,
}

/// How far beyond touching a character still counts as resting on it, in
/// metres, when looking for everyone a character came down on. A character
/// that bounces between two others is within this of both.
const SUPPORT_SLACK: f32 = 0.05;

/// Smallest length of the mean of the directions away from the characters
/// one rests on for that mean to be the way off them. Below it the directions
/// cancel out, as between two characters side by side.
const MIN_AGREEMENT: f32 = 0.5;

/// How a slide treats the surfaces it meets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlideKind {
    /// Every surface acts as a vertical wall: the move stays horizontal.
    Horizontal,
    /// Surfaces deflect the move as they are, and ground ends it.
    Free,
}

/// Outcome of sliding through the world.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Slide {
    position: Vec3,
    velocity: Vec3,
    /// Whether anything was touched.
    was_obstructed: bool,
    /// Whether the slide ended on ground that can be stood on.
    has_landed: bool,
    /// Whether the slide came down on another character.
    came_down_on_a_character: bool,
}

/// Outcome of moving a character for one step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Moved {
    pub(super) position: Vec3,
    pub(super) velocity: Vec3,
    pub(super) locomotion: Locomotion,
    /// Downward speed at the moment of landing, when the move ended a fall.
    pub(super) landing_speed: Option<f32>,
}

/// Moves one capsule through the world, among other characters.
#[derive(Clone, Copy)]
pub(super) struct Mover<'a> {
    pub(super) world: &'a dyn CollisionWorld,
    /// The volumes of the other characters, which block like the scenery
    /// but are never ground.
    pub(super) others: &'a [PlacedCapsule],
    pub(super) capsule: Capsule,
    pub(super) tuning: &'a MovementTuning,
}

impl Mover<'_> {
    /// What stops the capsule within `max_distance` from `bottom` along
    /// `direction`. The distance reported leaves the capsule a skin away
    /// from the obstacle, or where it is when it is already closer.
    pub(super) fn sweep(
        &self,
        bottom: Vec3,
        direction: Vec3,
        max_distance: f32,
    ) -> Option<Contact> {
        let scenery = self
            .world
            .sweep_capsule(
                self.capsule,
                bottom,
                direction,
                max_distance,
                CAST_CLEARANCE,
            )
            .map(|hit| Contact {
                hit,
                character: None,
            });
        let characters = self
            .others
            .iter()
            .filter(|other| self.is_within_reach(bottom, max_distance, other))
            .filter_map(|other| {
                let hit = self.world.sweep_capsule_against(
                    self.capsule,
                    bottom,
                    direction,
                    max_distance,
                    CAST_CLEARANCE,
                    *other,
                )?;
                Some(Contact {
                    hit,
                    character: Some(other.bottom),
                })
            });
        // When the scenery and a character stop the move at the same place,
        // the scenery is what is reported.
        let nearest = scenery
            .into_iter()
            .chain(characters)
            .min_by(|a, b| a.hit.distance.total_cmp(&b.hit.distance))?;
        let approach = (-direction.dot(nearest.hit.normal)).max(MIN_APPROACH);
        let back_off = (SKIN - CAST_CLEARANCE) / approach;
        Some(Contact {
            hit: SweepHit {
                distance: (nearest.hit.distance - back_off).max(0.0),
                ..nearest.hit
            },
            ..nearest
        })
    }

    /// Whether a move of `max_distance` from `bottom` could come anywhere
    /// near another character. Every point of a capsule is within its height
    /// of its lowest point, which gives a cheap test that spares most of the
    /// exact ones.
    fn is_within_reach(&self, bottom: Vec3, max_distance: f32, other: &PlacedCapsule) -> bool {
        let reach = max_distance + SKIN + self.capsule.height + other.capsule.height;
        bottom.distance_squared(other.bottom) <= reach * reach
    }

    /// Whether the capsule placed at `bottom` shares volume with the scenery
    /// or with another character.
    pub(super) fn overlaps(&self, bottom: Vec3) -> bool {
        self.world.capsule_overlaps(self.capsule, bottom)
            || self.others.iter().any(|other| {
                self.world
                    .capsule_overlaps_capsule(self.capsule, bottom, *other)
            })
    }

    /// How far the capsule can go from `bottom` along `direction`, up to
    /// `max_distance`, while staying a skin away from the world.
    pub(super) fn free_distance(&self, bottom: Vec3, direction: Vec3, max_distance: f32) -> f32 {
        self.sweep(bottom, direction, max_distance)
            .map_or(max_distance, |contact| contact.hit.distance)
    }

    /// Whether the capsule can go `distance` along `direction` while staying
    /// a skin away from the world.
    pub(super) fn is_free(&self, bottom: Vec3, direction: Vec3, distance: f32) -> bool {
        self.sweep(bottom, direction, distance).is_none()
    }

    /// Whether a contact holds the capsule up on a surface it can walk on.
    /// `bottom` is where the capsule is when stopped by the contact. Another
    /// character is never ground.
    fn is_ground(&self, contact: &Contact, bottom: Vec3) -> bool {
        let hit = &contact.hit;
        contact.character.is_none()
            && hit.normal.z >= MIN_SUPPORT_NORMAL_Z
            && self.surface_normal(hit, bottom).z >= self.tuning.ground.min_walkable_normal_z()
    }

    /// Normal of the surface under a contact point.
    ///
    /// The normal of a contact on an edge, such as the nose of a stair, is
    /// tilted and says nothing about the slope of the surface behind the
    /// edge. A short ray, aimed down just beyond the contact point, finds
    /// that surface.
    fn surface_normal(&self, hit: &SweepHit, bottom: Vec3) -> Vec3 {
        let outward = horizontal(hit.point - bottom).normalize_or_zero();
        let origin = hit.point + outward * PROBE_NUDGE + WORLD_UP * PROBE_LIFT;
        self.world
            .cast_movement_ray(origin, -WORLD_UP, 2.0 * PROBE_LIFT)
            .map_or(hit.normal, |surface| surface.normal)
    }

    /// Moves at `velocity` for `seconds`, sliding along what is met.
    fn slide(&self, start: Vec3, velocity: Vec3, seconds: f32, kind: SlideKind) -> Slide {
        let mut slide = Slide {
            position: start,
            velocity,
            was_obstructed: false,
            has_landed: false,
            came_down_on_a_character: false,
        };
        let mut time_left = seconds;
        let mut planes = [Vec3::ZERO; MAX_SLIDES];
        for plane_count in 1..=MAX_SLIDES {
            let speed = slide.velocity.length();
            let distance = speed * time_left;
            if distance < MIN_MOTION {
                break;
            }
            let direction = slide.velocity / speed;
            let Some(contact) = self.sweep(slide.position, direction, distance) else {
                slide.position += direction * distance;
                break;
            };
            let hit = contact.hit;
            slide.was_obstructed = true;
            slide.position += direction * hit.distance;
            time_left *= 1.0 - hit.distance / distance;

            let plane = match kind {
                SlideKind::Horizontal => wall_plane(hit.normal),
                SlideKind::Free => hit.normal,
            };
            if kind == SlideKind::Free && slide.velocity.dot(hit.normal) < 0.0 {
                if self.is_ground(&contact, slide.position) {
                    slide.has_landed = true;
                    break;
                }
                if contact.character.is_some() && hit.normal.z >= MIN_SUPPORT_NORMAL_Z {
                    slide.came_down_on_a_character = true;
                }
            }
            if plane == Vec3::ZERO {
                slide.velocity = Vec3::ZERO;
                break;
            }
            planes[plane_count - 1] = plane;
            slide.velocity = clip_velocity(slide.velocity, &planes[..plane_count]);
        }
        slide
    }

    /// Moves a character that walks on the ground: horizontally, over steps
    /// and slopes, then back down onto the ground. `velocity` is horizontal.
    pub(super) fn move_grounded(&self, position: Vec3, velocity: Vec3, seconds: f32) -> Moved {
        let slide = self.slide(position, velocity, seconds, SlideKind::Horizontal);
        let grounded = |position: Vec3, velocity: Vec3| Moved {
            position,
            velocity,
            locomotion: Locomotion::Grounded,
            landing_speed: None,
        };
        if slide.was_obstructed
            && let Some(stepped) = self.over_a_step(position, velocity, seconds)
        {
            let direction = velocity.normalize_or_zero();
            if (stepped.position - slide.position).dot(direction) > MIN_STEP_GAIN {
                return grounded(stepped.position, stepped.velocity);
            }
        }
        let settled = self
            .over_a_step(slide.position, Vec3::ZERO, 0.0)
            .map(|settled| settled.position)
            .or_else(|| {
                self.stands_on_ground(slide.position)
                    .then_some(slide.position)
            });
        match settled {
            Some(settled) => grounded(settled, slide.velocity),
            None => Moved {
                position: slide.position,
                velocity: slide.velocity,
                locomotion: Locomotion::Airborne,
                landing_speed: None,
            },
        }
    }

    /// The horizontal move made one step higher, then brought back down
    /// onto the ground, at most one step below the start.
    ///
    /// It succeeds when it ends on ground that can be walked on and is no
    /// higher than a step above the start. That is how stairs and walkable
    /// slopes are climbed and descended; with no velocity, it is how a
    /// character finds the ground it stands on. Without ground that close,
    /// the character has left an edge.
    ///
    /// Looking for the ground from a step higher, rather than from where
    /// the capsule rests, keeps the query well away from the surfaces it
    /// measures, where it is most accurate.
    fn over_a_step(&self, position: Vec3, velocity: Vec3, seconds: f32) -> Option<Slide> {
        let step_height = self.tuning.ground.step_height;
        let rise = self.free_distance(position, WORLD_UP, step_height);
        let raised = position + WORLD_UP * rise;
        let slide = self.slide(raised, velocity, seconds, SlideKind::Horizontal);
        let (landing, support) = self.landing_below(slide.position, rise + step_height + SKIN)?;
        let is_low_enough = support.z - position.z <= step_height + SKIN;
        is_low_enough.then_some(Slide {
            position: landing,
            ..slide
        })
    }

    /// Whether there is ground to walk on right under the capsule's lowest
    /// point.
    ///
    /// At the foot of a slope too steep to stand on, a capsule brought down
    /// from above meets the slope a hair before the ground; this looks
    /// straight under the capsule instead.
    fn stands_on_ground(&self, position: Vec3) -> bool {
        let origin = position + WORLD_UP * PROBE_LIFT;
        self.world
            .cast_movement_ray(origin, -WORLD_UP, PROBE_LIFT + 2.0 * SKIN)
            .is_some_and(|surface| surface.normal.z >= self.tuning.ground.min_walkable_normal_z())
    }

    /// Moves a character that is in the air or sliding down a slope too
    /// steep to stand on.
    ///
    /// Gravity is applied half before the move and half after it, which
    /// makes a jump rise to the same height whatever the step duration.
    pub(super) fn move_airborne(&self, position: Vec3, velocity: Vec3, seconds: f32) -> Moved {
        let half_fall = WORLD_UP * (self.tuning.gravity * seconds / 2.0);
        let mut slide = self.slide(position, velocity - half_fall, seconds, SlideKind::Free);
        if !slide.has_landed {
            slide.velocity -= half_fall;
            if slide.came_down_on_a_character
                && let Some(way_off) = self.way_off_characters(slide.position)
            {
                slide.velocity =
                    way_off * self.tuning.slide_off_speed + WORLD_UP * slide.velocity.z;
            }
        }
        if slide.has_landed {
            Moved {
                position: slide.position,
                velocity: horizontal(slide.velocity),
                locomotion: Locomotion::Grounded,
                landing_speed: Some((-slide.velocity.z).max(0.0)),
            }
        } else {
            Moved {
                position: slide.position,
                velocity: slide.velocity,
                locomotion: Locomotion::Airborne,
                landing_speed: None,
            }
        }
    }

    /// The horizontal direction that takes a capsule at `position` off the
    /// characters it rests on, so that nobody stays on someone's head; none
    /// when it rests on nobody.
    ///
    /// It points away from them. When that leads nowhere, as between two
    /// characters side by side, it points along the gap between them
    /// instead. A capsule exactly above a character is sent forwards along
    /// the world's axis, as good a way as any.
    fn way_off_characters(&self, position: Vec3) -> Option<Vec3> {
        let feet = position + WORLD_UP * self.capsule.radius;
        let mut sum = Vec3::ZERO;
        let mut count = 0.0;
        let mut nearest: Option<(f32, Vec3)> = None;
        for other in self.others {
            let head_height =
                (other.capsule.height - other.capsule.radius).max(other.capsule.radius);
            let above = feet - (other.bottom + WORLD_UP * head_height);
            let distance = above.length();
            let reach = self.capsule.radius + other.capsule.radius + SUPPORT_SLACK;
            if distance > reach || above.z < distance * MIN_SUPPORT_NORMAL_Z {
                continue;
            }
            let away = horizontal(above).try_normalize().unwrap_or(WORLD_FORWARD);
            sum += away;
            count += 1.0;
            if nearest.is_none_or(|(closest, _)| distance < closest) {
                nearest = Some((distance, away));
            }
        }
        let (_, away_from_nearest) = nearest?;
        if sum.length() >= MIN_AGREEMENT * count {
            return Some(sum.normalize());
        }
        let along_the_gap = WORLD_UP.cross(away_from_nearest);
        Some(if along_the_gap.dot(sum) < 0.0 {
            -along_the_gap
        } else {
            along_the_gap
        })
    }

    /// Where a capsule dropped from `position` comes to rest on ground it
    /// can stand on, within `max_drop`; the second value is the point of the
    /// world it rests on.
    pub(super) fn landing_below(&self, position: Vec3, max_drop: f32) -> Option<(Vec3, Vec3)> {
        let contact = self.sweep(position, -WORLD_UP, max_drop)?;
        let landing = position - WORLD_UP * contact.hit.distance;
        self.is_ground(&contact, landing)
            .then_some((landing, contact.hit.point))
    }
}

/// The vertical wall a contact acts as on a horizontal move, as the unit
/// vector pointing out of it; zero when the contact is a floor or a ceiling.
fn wall_plane(normal: Vec3) -> Vec3 {
    let wall = horizontal(normal);
    if wall.length() < MIN_WALL_NORMAL {
        Vec3::ZERO
    } else {
        wall.normalize()
    }
}

/// Removes from `velocity` what goes into `plane`.
fn clip(velocity: Vec3, plane: Vec3) -> Vec3 {
    let into = velocity.dot(plane);
    if into < 0.0 {
        velocity - plane * into * SLIDE_OVERCLIP
    } else {
        velocity
    }
}

/// Turns `velocity` so that it goes into none of `planes`, the last of which
/// was just met: along the last plane when that suits the others, else
/// along the crease it forms with one of them, else nowhere.
fn clip_velocity(velocity: Vec3, planes: &[Vec3]) -> Vec3 {
    let Some((&latest, earlier)) = planes.split_last() else {
        return velocity;
    };
    let suits_all = |candidate: Vec3| {
        planes
            .iter()
            .all(|plane| candidate.dot(*plane) >= -INTO_SURFACE_TOLERANCE)
    };
    let clipped = clip(velocity, latest);
    if suits_all(clipped) {
        return clipped;
    }
    earlier
        .iter()
        .rev()
        .map(|plane| {
            let crease = latest.cross(*plane).normalize_or_zero();
            crease * crease.dot(velocity)
        })
        .find(|candidate| suits_all(*candidate))
        .unwrap_or(Vec3::ZERO)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f32 = 1e-3;

    #[test]
    fn sliding_keeps_only_the_speed_along_the_surface() {
        let clipped = clip_velocity(Vec3::new(3.0, -4.0, 0.0), &[Vec3::Y]);
        assert!((clipped.x - 3.0).abs() < TOLERANCE);
        assert!(clipped.y >= 0.0 && clipped.y < 0.01);
    }

    #[test]
    fn moving_away_from_a_surface_is_left_alone() {
        let velocity = Vec3::new(1.0, 2.0, 0.0);
        assert_eq!(clip_velocity(velocity, &[Vec3::Y]), velocity);
    }

    #[test]
    fn a_corner_between_two_walls_stops_a_horizontal_move() {
        let into_corner = Vec3::new(-1.0, -1.0, 0.0);
        let clipped = clip_velocity(into_corner, &[Vec3::X, Vec3::Y]);
        assert!(clipped.length() < TOLERANCE);
    }

    #[test]
    fn a_crease_between_two_slopes_lets_the_move_follow_it() {
        let left = Vec3::new(1.0, 0.0, 1.0).normalize();
        let right = Vec3::new(-1.0, 0.0, 1.0).normalize();
        let velocity = Vec3::new(0.5, 2.0, -3.0);
        let clipped = clip_velocity(clip(velocity, left), &[left, right]);
        for plane in [left, right] {
            let away = clipped.dot(plane);
            assert!((-TOLERANCE..0.01).contains(&away), "{away}");
        }
        assert!((clipped.y - 2.0).abs() < TOLERANCE);
    }
}
