//! Scenery that never moves, answering collision queries.

use coriolis_core::math::{Vec3, WORLD_UP};
use coriolis_core::solid::Solid;
use coriolis_sim::collision::{Capsule, CollisionWorld, PlacedCapsule, RayHit, SweepHit};
use rapier3d::parry::math::{Pose, Vector};
use rapier3d::parry::query::{self, Ray, RayCast, RayIntersection, ShapeCastOptions};
use rapier3d::parry::shape::{Capsule as CapsuleShape, Compound, Shape, SharedShape};
use thiserror::Error;

/// How much closer than asked a swept capsule may end up, in metres, before
/// the sweep is corrected.
const CLEARANCE_TOLERANCE: f32 = 1e-3;

/// Smallest share of a sweep that goes straight into a surface, when
/// working out how far back to bring a capsule that went too close. It
/// keeps a grazing sweep from being brought back a long way.
const MIN_APPROACH: f32 = 0.1;

/// Reason a collision world could not be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PhysicsError {
    /// There is no solid to collide against.
    #[error("a collision world needs at least one solid")]
    Empty,
    /// A solid has no volume.
    #[error("a solid of the collision world has no volume")]
    FlatSolid,
}

/// The static scenery of a scene, as one set of collision volumes.
pub struct StaticCollisionWorld {
    /// Every solid, placed in world space, behind a bounding volume tree.
    solids: Compound,
}

impl StaticCollisionWorld {
    /// Builds the collision volumes of a set of solids.
    ///
    /// # Errors
    ///
    /// Fails when there is no solid, or when one of them has no volume.
    pub fn new(solids: impl IntoIterator<Item = Solid>) -> Result<Self, PhysicsError> {
        let shapes = solids
            .into_iter()
            .map(placed_shape)
            .collect::<Result<Vec<_>, _>>()?;
        if shapes.is_empty() {
            return Err(PhysicsError::Empty);
        }
        Ok(Self {
            solids: Compound::new(shapes),
        })
    }
}

/// A capsule being swept and how.
#[derive(Clone, Copy)]
struct Sweep {
    capsule: Capsule,
    bottom: Vec3,
    direction: Vec3,
    clearance: f32,
}

impl Sweep {
    fn cast_options(self, max_distance: f32) -> ShapeCastOptions {
        ShapeCastOptions {
            max_time_of_impact: max_distance,
            target_distance: self.clearance,
            stop_at_penetration: false,
            compute_impact_geometry_on_penetration: true,
        }
    }

    /// Checks the outcome of the sweep against the closest points between
    /// the capsule, where the sweep left it, and the obstacle that stopped
    /// it. `swept` is in world space.
    ///
    /// The sweep is iterative and loses accuracy when it starts very close
    /// to what it hits; the closest points are a direct measure. They bring
    /// the capsule back when the sweep let it come closer than the clearance
    /// and, as long as the two do not touch, they give the point and the
    /// normal that are reported.
    fn refined(self, swept: SweepHit, obstacle_pose: &Pose, obstacle: &dyn Shape) -> SweepHit {
        let stopped_at = self.bottom + self.direction * swept.distance;
        let (pose, shape) = placed_capsule(self.capsule, stopped_at);
        let closest = query::contact(obstacle_pose, obstacle, &pose, &shape, f32::MAX);
        let Ok(Some(closest)) = closest else {
            return swept;
        };
        // Between shapes that touch, the closest points have no direction.
        let (point, normal) = if closest.dist > CLEARANCE_TOLERANCE {
            (from_physics(closest.point1), from_physics(closest.normal1))
        } else {
            (swept.point, swept.normal)
        };
        let shortfall = self.clearance - closest.dist;
        let distance = if shortfall > CLEARANCE_TOLERANCE {
            let approach = (-self.direction.dot(normal)).max(MIN_APPROACH);
            (swept.distance - shortfall / approach).max(0.0)
        } else {
            swept.distance
        };
        SweepHit {
            distance,
            point,
            normal,
        }
    }
}

/// The collision shape of a solid and where it sits in the world.
fn placed_shape(solid: Solid) -> Result<(Pose, SharedShape), PhysicsError> {
    match solid {
        Solid::Box(bounds) => {
            let half_size = bounds.size() / 2.0;
            if half_size.min_element() <= 0.0 {
                return Err(PhysicsError::FlatSolid);
            }
            Ok((
                Pose::from_translation(to_physics(bounds.center())),
                SharedShape::cuboid(half_size.x, half_size.y, half_size.z),
            ))
        }
        Solid::Wedge(wedge) => {
            let corners = wedge.corners().map(to_physics);
            SharedShape::convex_hull(&corners)
                .map(|shape| (Pose::identity(), shape))
                .ok_or(PhysicsError::FlatSolid)
        }
    }
}

/// The physics shape of a capsule and where it sits when its lowest point
/// is at `bottom`.
fn placed_capsule(capsule: Capsule, bottom: Vec3) -> (Pose, CapsuleShape) {
    let half_height = capsule.height / 2.0;
    let half_segment = (half_height - capsule.radius).max(0.0);
    (
        Pose::from_translation(to_physics(bottom + WORLD_UP * half_height)),
        CapsuleShape::new_z(half_segment, capsule.radius),
    )
}

fn to_physics(vector: Vec3) -> Vector {
    Vector::from_array(vector.to_array())
}

fn from_physics(vector: Vector) -> Vec3 {
    Vec3::from_array(vector.to_array())
}

/// What the simulation is told of where a ray touches a shape.
fn ray_hit(hit: RayIntersection) -> RayHit {
    RayHit {
        distance: hit.time_of_impact,
        normal: from_physics(hit.normal),
    }
}

impl CollisionWorld for StaticCollisionWorld {
    fn sweep_capsule(
        &self,
        capsule: Capsule,
        bottom: Vec3,
        direction: Vec3,
        max_distance: f32,
        clearance: f32,
    ) -> Option<SweepHit> {
        let sweep = Sweep {
            capsule,
            bottom,
            direction,
            clearance,
        };
        let (pose, shape) = placed_capsule(capsule, bottom);
        // The scenery is the first shape and sits in world space, so the
        // point and the normal reported on it are in world space too.
        let hit = query::cast_shapes(
            &Pose::identity(),
            Vector::ZERO,
            &self.solids,
            &pose,
            to_physics(direction),
            &shape,
            sweep.cast_options(max_distance),
        );
        // The only failure is a pair of shapes the library cannot cast,
        // which a capsule against boxes and convex hulls never is.
        let hit = hit.ok().flatten()?;
        let swept = SweepHit {
            distance: hit.time_of_impact,
            point: from_physics(hit.witness1),
            normal: from_physics(hit.normal1),
        };
        let solid = usize::try_from(hit.subshape1)
            .ok()
            .and_then(|index| self.solids.shapes().get(index));
        Some(match solid {
            Some((solid_pose, solid_shape)) => {
                sweep.refined(swept, solid_pose, solid_shape.as_ref())
            }
            None => swept,
        })
    }

    fn sweep_capsule_against(
        &self,
        capsule: Capsule,
        bottom: Vec3,
        direction: Vec3,
        max_distance: f32,
        clearance: f32,
        obstacle: PlacedCapsule,
    ) -> Option<SweepHit> {
        let sweep = Sweep {
            capsule,
            bottom,
            direction,
            clearance,
        };
        let (pose, shape) = placed_capsule(capsule, bottom);
        let (obstacle_pose, obstacle_shape) = placed_capsule(obstacle.capsule, obstacle.bottom);
        let hit = query::cast_shapes(
            &obstacle_pose,
            Vector::ZERO,
            &obstacle_shape,
            &pose,
            to_physics(direction),
            &shape,
            sweep.cast_options(max_distance),
        );
        // Two capsules can always be cast against each other.
        let hit = hit.ok().flatten()?;
        // The point is reported in the obstacle's own space, which is only
        // moved, never turned: the normal needs no change.
        let swept = SweepHit {
            distance: hit.time_of_impact,
            point: from_physics(obstacle_pose.translation + hit.witness1),
            normal: from_physics(hit.normal1),
        };
        Some(sweep.refined(swept, &obstacle_pose, &obstacle_shape))
    }

    fn capsule_overlaps_capsule(
        &self,
        capsule: Capsule,
        bottom: Vec3,
        obstacle: PlacedCapsule,
    ) -> bool {
        let (pose, shape) = placed_capsule(capsule, bottom);
        let (obstacle_pose, obstacle_shape) = placed_capsule(obstacle.capsule, obstacle.bottom);
        // As above, this pair of shapes is always supported.
        query::intersection_test(&obstacle_pose, &obstacle_shape, &pose, &shape)
            .is_ok_and(|intersection| intersection.intersecting)
    }

    fn capsule_overlaps(&self, capsule: Capsule, bottom: Vec3) -> bool {
        let (pose, shape) = placed_capsule(capsule, bottom);
        // As above, this pair of shapes is always supported.
        query::intersection_test(&Pose::identity(), &self.solids, &pose, &shape)
            .is_ok_and(|intersection| intersection.intersecting)
    }

    fn cast_ray(&self, origin: Vec3, direction: Vec3, max_distance: f32) -> Option<RayHit> {
        let ray = Ray::new(to_physics(origin), to_physics(direction));
        self.solids
            .cast_ray_and_get_normal(&Pose::identity(), &ray, max_distance, true)
            .map(ray_hit)
    }

    fn cast_ray_against(
        &self,
        origin: Vec3,
        direction: Vec3,
        max_distance: f32,
        obstacle: PlacedCapsule,
    ) -> Option<RayHit> {
        let ray = Ray::new(to_physics(origin), to_physics(direction));
        let (pose, shape) = placed_capsule(obstacle.capsule, obstacle.bottom);
        shape
            .cast_ray_and_get_normal(&pose, &ray, max_distance, true)
            .map(ray_hit)
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::Aabb;
    use coriolis_core::solid::{Heading, Wedge};

    use super::*;

    const TOLERANCE: f32 = 1e-3;
    /// Contact points on a flat face are only found to a few millimetres.
    const POINT_TOLERANCE: f32 = 5e-3;
    const CAPSULE: Capsule = Capsule {
        radius: 0.3,
        height: 1.8,
    };

    /// A floor whose top is at height 0, a wall whose near face is at Y = 2
    /// and a ramp that climbs eastwards from X = 5 to a height of 2 at X = 7.
    fn world() -> StaticCollisionWorld {
        let floor = Aabb::from_corners(Vec3::new(-10.0, -10.0, -1.0), Vec3::new(10.0, 10.0, 0.0));
        let wall = Aabb::from_corners(Vec3::new(-2.0, 2.0, 0.0), Vec3::new(2.0, 3.0, 3.0));
        let ramp = Aabb::from_corners(Vec3::new(5.0, -1.0, 0.0), Vec3::new(7.0, 1.0, 2.0));
        StaticCollisionWorld::new([
            Solid::Box(floor),
            Solid::Box(wall),
            Solid::Wedge(Wedge::new(ramp, Heading::East)),
        ])
        .unwrap()
    }

    #[test]
    fn a_world_needs_solids_with_a_volume() {
        assert_eq!(
            StaticCollisionWorld::new([]).err(),
            Some(PhysicsError::Empty)
        );
        let flat = Aabb::from_corners(Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0));
        assert_eq!(
            StaticCollisionWorld::new([Solid::Box(flat)]).err(),
            Some(PhysicsError::FlatSolid)
        );
    }

    #[test]
    fn a_capsule_swept_at_a_wall_stops_a_radius_short_of_it() {
        let start = Vec3::new(0.0, 0.0, 0.5);
        let hit = world()
            .sweep_capsule(CAPSULE, start, Vec3::Y, 5.0, 0.0)
            .unwrap();
        assert!((hit.distance - (2.0 - CAPSULE.radius)).abs() < TOLERANCE);
        assert!(hit.normal.abs_diff_eq(Vec3::NEG_Y, TOLERANCE));
        assert!((hit.point.y - 2.0).abs() < TOLERANCE);
        assert!(
            world()
                .sweep_capsule(CAPSULE, start, Vec3::Y, 1.0, 0.0)
                .is_none()
        );
    }

    #[test]
    fn a_capsule_dropped_on_the_floor_lands_on_its_lowest_point() {
        let start = Vec3::new(5.0, 5.0, 1.0);
        let hit = world()
            .sweep_capsule(CAPSULE, start, Vec3::NEG_Z, 5.0, 0.0)
            .unwrap();
        assert!((hit.distance - 1.0).abs() < TOLERANCE);
        assert!(hit.normal.abs_diff_eq(Vec3::Z, TOLERANCE));
        assert!(
            hit.point
                .abs_diff_eq(Vec3::new(5.0, 5.0, 0.0), POINT_TOLERANCE),
            "{}",
            hit.point
        );
    }

    #[test]
    fn a_capsule_dropped_on_a_ramp_reports_the_slope() {
        let start = Vec3::new(6.0, 0.0, 3.0);
        let hit = world()
            .sweep_capsule(CAPSULE, start, Vec3::NEG_Z, 5.0, 0.0)
            .unwrap();
        let slope = Vec3::new(-1.0, 0.0, 1.0).normalize();
        assert!(hit.normal.abs_diff_eq(slope, TOLERANCE), "{}", hit.normal);
    }

    #[test]
    fn a_touching_capsule_is_free_to_move_away() {
        let against_wall = Vec3::new(0.0, 2.0 - CAPSULE.radius, 0.5);
        let world = world();
        assert!(
            world
                .sweep_capsule(CAPSULE, against_wall, Vec3::NEG_Y, 1.0, 0.0)
                .is_none()
        );
        let on_floor = Vec3::new(5.0, 5.0, 0.0);
        assert!(
            world
                .sweep_capsule(CAPSULE, on_floor, Vec3::Z, 1.0, 0.0)
                .is_none()
        );
    }

    #[test]
    fn a_sweep_with_clearance_stops_that_far_from_the_world() {
        const CLEARANCE: f32 = 0.01;
        let world = world();
        let start = Vec3::new(0.0, 0.0, 0.5);
        let hit = world
            .sweep_capsule(CAPSULE, start, Vec3::Y, 5.0, CLEARANCE)
            .unwrap();
        assert!((hit.distance - (2.0 - CAPSULE.radius - CLEARANCE)).abs() < TOLERANCE);
        assert!((hit.point.y - 2.0).abs() < TOLERANCE);

        // Resting at the clearance: stopped at once going in, free along
        // the wall and away from it.
        let resting = start + Vec3::Y * hit.distance;
        let into = world
            .sweep_capsule(CAPSULE, resting, Vec3::Y, 1.0, CLEARANCE)
            .unwrap();
        assert!(into.distance < TOLERANCE);
        assert!(into.normal.abs_diff_eq(Vec3::NEG_Y, TOLERANCE));
        for free in [Vec3::X, Vec3::NEG_X, Vec3::NEG_Y] {
            assert!(
                world
                    .sweep_capsule(CAPSULE, resting, free, 1.0, CLEARANCE)
                    .is_none()
            );
        }
    }

    #[test]
    fn overlap_tells_inside_from_beside() {
        let world = world();
        assert!(world.capsule_overlaps(CAPSULE, Vec3::new(0.0, 1.9, 0.5)));
        assert!(!world.capsule_overlaps(CAPSULE, Vec3::new(0.0, 1.0, 0.5)));
        assert!(world.capsule_overlaps(CAPSULE, Vec3::new(5.0, 5.0, -0.1)));
    }

    #[test]
    fn a_ray_meets_a_capsule_on_its_surface_and_at_once_from_inside() {
        let world = world();
        let obstacle = PlacedCapsule {
            capsule: CAPSULE,
            bottom: Vec3::new(0.0, 0.0, 0.0),
        };
        let from_the_south = Vec3::new(0.0, -5.0, 0.9);
        let hit = world
            .cast_ray_against(from_the_south, Vec3::Y, 10.0, obstacle)
            .unwrap();
        assert!((hit.distance - (5.0 - CAPSULE.radius)).abs() < TOLERANCE);
        assert!(hit.normal.abs_diff_eq(Vec3::NEG_Y, TOLERANCE));
        // Too short, beside it and over its rounded top: nothing.
        assert!(
            world
                .cast_ray_against(from_the_south, Vec3::Y, 4.0, obstacle)
                .is_none()
        );
        let beside = from_the_south + Vec3::X * (CAPSULE.radius + 0.01);
        assert!(
            world
                .cast_ray_against(beside, Vec3::Y, 10.0, obstacle)
                .is_none()
        );
        let over_the_shoulder = Vec3::new(CAPSULE.radius - 0.02, -5.0, CAPSULE.height - 0.02);
        assert!(
            world
                .cast_ray_against(over_the_shoulder, Vec3::Y, 10.0, obstacle)
                .is_none()
        );
        let inside = world
            .cast_ray_against(Vec3::new(0.0, 0.0, 0.9), Vec3::Y, 10.0, obstacle)
            .unwrap();
        assert!(inside.distance.abs() < TOLERANCE);
    }

    #[test]
    fn a_ray_reports_the_face_it_meets() {
        let world = world();
        let down = world
            .cast_ray(Vec3::new(6.0, 0.0, 5.0), Vec3::NEG_Z, 10.0)
            .unwrap();
        assert!((down.distance - 4.0).abs() < TOLERANCE);
        let slope = Vec3::new(-1.0, 0.0, 1.0).normalize();
        assert!(down.normal.abs_diff_eq(slope, TOLERANCE));
        assert!(
            world
                .cast_ray(Vec3::new(6.0, 0.0, 5.0), Vec3::NEG_Z, 1.0)
                .is_none()
        );
    }
}
