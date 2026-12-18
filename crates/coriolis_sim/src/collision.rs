//! The collision queries the simulation needs from the world.
//!
//! The simulation never depends on a physics library: it asks its questions
//! through [`CollisionWorld`], and an engine module answers them. The
//! questions are about the static scenery and about other characters, each
//! of which is a capsule placed somewhere.

use coriolis_core::math::Vec3;

/// An upright capsule: a cylinder closed by two half spheres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Capsule {
    /// Radius of the cylinder and of the half spheres.
    pub radius: f32,
    /// Height from the lowest point to the highest, at least twice the radius.
    pub height: f32,
}

/// A capsule somewhere in the world: the volume of another character.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedCapsule {
    /// Its size.
    pub capsule: Capsule,
    /// Its lowest point.
    pub bottom: Vec3,
}

/// Where a moving capsule is stopped by the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SweepHit {
    /// Distance travelled before being stopped.
    pub distance: f32,
    /// Point of the world the capsule is then closest to.
    pub point: Vec3,
    /// Unit vector pointing from that point towards the capsule. On an edge
    /// or a corner it is not the normal of any face.
    pub normal: Vec3,
}

/// Where a ray first touches the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayHit {
    /// Distance travelled before touching.
    pub distance: f32,
    /// Unit vector pointing out of the surface that is touched.
    pub normal: Vec3,
}

/// The static scenery and the other characters, as seen by what moves among
/// them.
///
/// A capsule is placed by its lowest point.
pub trait CollisionWorld {
    /// Moves a capsule from `bottom` along the unit vector `direction` and
    /// reports where, within `max_distance`, it first comes as close as
    /// `clearance` to the world.
    ///
    /// A capsule that starts closer than that is stopped at once by what it
    /// moves towards, and not at all by what it moves along or away from.
    fn sweep_capsule(
        &self,
        capsule: Capsule,
        bottom: Vec3,
        direction: Vec3,
        max_distance: f32,
        clearance: f32,
    ) -> Option<SweepHit>;

    /// Whether a capsule placed at `bottom` shares volume with the world.
    fn capsule_overlaps(&self, capsule: Capsule, bottom: Vec3) -> bool;

    /// The same question as [`CollisionWorld::sweep_capsule`], asked about
    /// one other capsule instead of the scenery.
    fn sweep_capsule_against(
        &self,
        capsule: Capsule,
        bottom: Vec3,
        direction: Vec3,
        max_distance: f32,
        clearance: f32,
        obstacle: PlacedCapsule,
    ) -> Option<SweepHit>;

    /// Whether a capsule placed at `bottom` shares volume with another one.
    fn capsule_overlaps_capsule(
        &self,
        capsule: Capsule,
        bottom: Vec3,
        obstacle: PlacedCapsule,
    ) -> bool;

    /// Follows a ray from `origin` along the unit vector `direction` and
    /// reports the first surface within `max_distance`.
    fn cast_ray(&self, origin: Vec3, direction: Vec3, max_distance: f32) -> Option<RayHit>;

    /// The same question as [`CollisionWorld::cast_ray`], asked about one
    /// capsule instead of the scenery. A ray that starts inside the capsule
    /// touches it at once.
    fn cast_ray_against(
        &self,
        origin: Vec3,
        direction: Vec3,
        max_distance: f32,
        obstacle: PlacedCapsule,
    ) -> Option<RayHit>;
}
