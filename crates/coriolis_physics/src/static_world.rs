//! Scenery that never moves, answering collision queries.

use std::sync::Arc;

use coriolis_core::content::{CollisionMesh, MovementShape, PlacedCollision};
use coriolis_core::math::{Mat4, Vec3, WORLD_UP};
use coriolis_core::solid::{Solid, SurfacedSolid};
use coriolis_sim::collision::{
    Capsule, CollisionWorld, PlacedCapsule, RayHit, SURFACE_SKIN, ShotHit, SweepHit,
};
use coriolis_sim::surface::{MaterialSurface, Matter, SurfaceId};
use rapier3d::parry::math::{Pose, Vector};
use rapier3d::parry::partitioning::BvhNode;
use rapier3d::parry::query::{self, Ray, RayCast, RayIntersection, ShapeCastOptions};
use rapier3d::parry::shape::{Capsule as CapsuleShape, Compound, Shape, SharedShape, TriMesh};
use thiserror::Error;

/// How much closer than asked a swept capsule may end up, in metres, before
/// the sweep is corrected.
const CLEARANCE_TOLERANCE: f32 = 1e-3;

/// Smallest share of a sweep that goes straight into a surface, when
/// working out how far back to bring a capsule that went too close. It
/// keeps a grazing sweep from being brought back a long way.
const MIN_APPROACH: f32 = 0.1;

/// Most faces of solid matter that are counted along the way of a round
/// through it. A way that meets more is taken for one with no way out.
const MAX_COUNTED_FACES: usize = 64;

/// How far outside a triangle, as a share of its sides, a ray is still
/// taken to meet it: a ray that passes through the edge two triangles
/// share must meet at least one of them.
const TRIANGLE_EDGE_MARGIN: f32 = 1e-5;

/// How close together, in metres, a ray must meet two triangles that share
/// a corner for the two to be one face met on its edge.
const SHARED_EDGE_TOLERANCE: f32 = 1e-4;

/// Reason a collision world could not be built.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PhysicsError {
    /// There is no solid to collide against.
    #[error("a collision world needs at least one solid")]
    Empty,
    /// A solid has no volume.
    #[error("a solid of the collision world has no volume")]
    FlatSolid,
    /// A simple collision volume of a placed model encloses nothing.
    #[error("a simple collision volume of the model \"{0}\" encloses nothing where it is placed")]
    FlatVolume(String),
    /// The triangles of the placed models cannot be collided against.
    #[error("the triangles of the placed models cannot be collided against: {0}")]
    Triangles(String),
}

/// A face of solid matter met along the way of a round.
#[derive(Clone, Copy)]
struct Face {
    /// How far along the way.
    distance: f32,
    /// Whether the round goes into matter there, or out of it.
    enters: bool,
    /// What the matter behind the face is made of.
    surface: SurfaceId,
    /// The corners of the triangle, when the face is one.
    corners: Option<[u32; 3]>,
}

/// The faces of solid matter met along the way of a round, in any order.
struct Faces {
    met: [Face; MAX_COUNTED_FACES],
    count: usize,
    /// Whether more faces were met than can be counted.
    overflowed: bool,
}

impl Faces {
    fn new() -> Self {
        let none = Face {
            distance: 0.0,
            enters: false,
            surface: SurfaceId::DEFAULT,
            corners: None,
        };
        Self {
            met: [none; MAX_COUNTED_FACES],
            count: 0,
            overflowed: false,
        }
    }

    fn push(&mut self, face: Face) {
        // Two triangles that share a corner and are met at one place from
        // the same side are one face, met on the edge they share.
        let is_met_already = face.corners.is_some_and(|corners| {
            self.met[..self.count].iter().any(|other| {
                other.enters == face.enters
                    && (other.distance - face.distance).abs() <= SHARED_EDGE_TOLERANCE
                    && other
                        .corners
                        .is_some_and(|others| corners.iter().any(|corner| others.contains(corner)))
            })
        });
        if is_met_already {
            return;
        }
        match self.met.get_mut(self.count) {
            Some(slot) => {
                *slot = face;
                self.count += 1;
            }
            None => self.overflowed = true,
        }
    }

    /// How far along the way the round is out of all matter, the way
    /// starting [`SURFACE_SKIN`] before the face it enters by.
    fn way_out(&mut self, is_crossed: &dyn Fn(SurfaceId) -> bool) -> Option<f32> {
        if self.overflowed {
            return None;
        }
        let faces = &mut self.met[..self.count];
        faces.sort_unstable_by(|a, b| a.distance.total_cmp(&b.distance));
        // The way starts on the face the round enters by.
        if faces.first()?.distance > 2.0 * SURFACE_SKIN {
            return None;
        }
        let mut depth = 0_i32;
        let mut remaining = &*faces;
        while let Some(first) = remaining.first() {
            // Faces that touch are one place: the round is asked where it
            // stands only once it is past all of them.
            let together =
                remaining.partition_point(|face| face.distance <= first.distance + SURFACE_SKIN);
            let (place, rest) = remaining.split_at(together);
            for face in place {
                if face.enters {
                    if !is_crossed(face.surface) {
                        return None;
                    }
                    depth += 1;
                } else {
                    depth -= 1;
                }
            }
            if depth < 0 {
                return None;
            }
            if depth == 0 {
                return place.last().map(|face| face.distance);
            }
            remaining = rest;
        }
        None
    }
}

/// Where a ray crosses the plane of a triangle inside it, and whether it
/// meets the triangle from its front. The front is the side its corners
/// turn anticlockwise on. The library tells neither reliably, and a round
/// that counts faces needs both.
fn triangle_crossing(origin: Vec3, direction: Vec3, corners: [Vec3; 3]) -> Option<(f32, bool)> {
    let [a, b, c] = corners;
    let (side_b, side_c) = (b - a, c - a);
    let across = direction.cross(side_c);
    // Minus the normal against the direction, times twice the area.
    let facing = side_b.dot(across);
    if !facing.is_normal() {
        return None;
    }
    let inside = -TRIANGLE_EDGE_MARGIN..=1.0 + TRIANGLE_EDGE_MARGIN;
    let from_a = origin - a;
    let towards_b = from_a.dot(across) / facing;
    let along = from_a.cross(side_b);
    let towards_c = direction.dot(along) / facing;
    (inside.contains(&towards_b)
        && inside.contains(&towards_c)
        && inside.contains(&(towards_b + towards_c)))
    .then(|| (side_c.dot(along) / facing, facing > 0.0))
}

/// Triangles in world space, each with what its surface is made of.
#[derive(Clone)]
struct SurfacedMesh {
    mesh: TriMesh,
    /// Runs of triangles of one material, in the order of the triangles:
    /// where each run ends, and what the material is for a round.
    runs: Vec<(u32, MaterialSurface)>,
}

impl SurfacedMesh {
    /// What the material of a triangle is for a round.
    fn material_of(&self, triangle: u32) -> MaterialSurface {
        let run = self.runs.partition_point(|(end, _)| *end <= triangle);
        self.runs
            .get(run)
            .map_or_else(MaterialSurface::default, |(_, material)| *material)
    }

    /// Adds to `faces` the triangles of solid materials a ray meets within
    /// `length`.
    fn gather_faces(&self, origin: Vec3, direction: Vec3, length: f32, faces: &mut Faces) {
        let ray = Ray::new(to_physics(origin), to_physics(direction));
        let (vertices, triangles) = (self.mesh.vertices(), self.mesh.indices());
        let near = |node: &BvhNode| node.cast_ray(&ray, length) < f32::MAX;
        for triangle in self.mesh.bvh().leaves(near) {
            let material = self.material_of(triangle);
            let corners = usize::try_from(triangle)
                .ok()
                .and_then(|index| triangles.get(index));
            let (Matter::Solid, Some(corners)) = (material.matter, corners) else {
                continue;
            };
            let Some(places) = corner_places(vertices, *corners) else {
                continue;
            };
            if let Some((distance, enters)) = triangle_crossing(origin, direction, places)
                && (0.0..=length).contains(&distance)
            {
                faces.push(Face {
                    distance,
                    enters,
                    surface: material.surface,
                    corners: Some(*corners),
                });
            }
        }
    }
}

/// Where the corners of a triangle are.
fn corner_places(vertices: &[Vector], corners: [u32; 3]) -> Option<[Vec3; 3]> {
    let place = |corner: u32| {
        usize::try_from(corner)
            .ok()
            .and_then(|index| vertices.get(index))
            .map(|vertex| from_physics(*vertex))
    };
    let [a, b, c] = corners;
    Some([place(a)?, place(b)?, place(c)?])
}

/// The scenery generated by code: its solids behind a bounding volume
/// tree, and each as it was described.
struct GeneratedScenery {
    compound: Compound,
    /// The solids, in the order of the shapes of the compound.
    solids: Vec<SurfacedSolid>,
}

impl GeneratedScenery {
    /// Adds to `faces` where a ray enters and leaves each solid within
    /// `length`; `surfaces` gives the surface type of each solid.
    fn gather_faces(
        &self,
        origin: Vec3,
        direction: Vec3,
        length: f32,
        surfaces: &[SurfaceId],
        faces: &mut Faces,
    ) {
        let ray = Ray::new(to_physics(origin), to_physics(direction));
        let near = |node: &BvhNode| node.cast_ray(&ray, length) < f32::MAX;
        for part in self.compound.bvh().leaves(near) {
            let Ok(index) = usize::try_from(part) else {
                continue;
            };
            let (Some(described), Some(surface)) = (self.solids.get(index), surfaces.get(index))
            else {
                continue;
            };
            let Some((enters_at, leaves_at)) = described.solid.line_span(origin, direction) else {
                continue;
            };
            for (distance, enters) in [(enters_at, true), (leaves_at, false)] {
                if (0.0..=length).contains(&distance) {
                    faces.push(Face {
                        distance,
                        enters,
                        surface: *surface,
                        corners: None,
                    });
                }
            }
        }
    }
}

/// The triangles of several placed models, gathered in world space.
#[derive(Default)]
struct MeshBuilder {
    vertices: Vec<Vector>,
    triangles: Vec<[u32; 3]>,
    runs: Vec<(u32, MaterialSurface)>,
}

impl MeshBuilder {
    /// Adds the triangles of a model placed by `world_from_local`.
    fn push(
        &mut self,
        mesh: &CollisionMesh,
        world_from_local: Mat4,
        surface_of: &dyn Fn(&str) -> MaterialSurface,
    ) -> Result<(), PhysicsError> {
        let too_many = || PhysicsError::Triangles("there are too many".to_owned());
        let first = u32::try_from(self.vertices.len()).map_err(|_| too_many())?;
        self.vertices.extend(
            mesh.vertices()
                .iter()
                .map(|vertex| to_physics(world_from_local.transform_point3(*vertex))),
        );
        u32::try_from(self.vertices.len()).map_err(|_| too_many())?;
        // A placement that mirrors a model turns its triangles inside out:
        // their corners are taken the other way round, so that the front
        // of a triangle stays the side matter is not on.
        let is_mirrored = world_from_local.determinant() < 0.0;
        self.triangles
            .extend(mesh.triangles().iter().map(|triangle| {
                let [a, b, c] = triangle.map(|index| first + index);
                if is_mirrored { [a, c, b] } else { [a, b, c] }
            }));
        let mut end = self.runs.last().map_or(0, |(end, _)| *end);
        for run in mesh.materials() {
            end = end.checked_add(run.triangle_count).ok_or_else(too_many)?;
            self.runs.push((end, surface_of(&run.material)));
        }
        Ok(())
    }

    /// The mesh to collide against, or none when no triangle was added.
    fn build(self) -> Result<Option<SurfacedMesh>, PhysicsError> {
        if self.triangles.is_empty() {
            return Ok(None);
        }
        // No flag: the triangles must keep their order, which is what
        // tells the surface type of each.
        let mesh = TriMesh::new(self.vertices, self.triangles)
            .map_err(|error| PhysicsError::Triangles(error.to_string()))?;
        Ok(Some(SurfacedMesh {
            mesh,
            runs: self.runs,
        }))
    }
}

/// The static scenery of a scene, as what stops movement and what stops
/// shots.
///
/// Scenery generated by code stops both. A placed model stops movement
/// with its simple volumes, or with its triangles when it has none, and
/// stops shots with its triangles, each as its settings say.
#[derive(Clone)]
pub struct StaticCollisionWorld {
    /// Every solid of the generated scenery, placed in world space.
    /// Shared by the worlds made from this one when the placed models or
    /// the surface types change.
    generated: Arc<GeneratedScenery>,
    /// The surface type of each solid of the generated scenery.
    solid_surfaces: Arc<[SurfaceId]>,
    /// The simple volumes of the placed models.
    hulls: Option<Compound>,
    /// The triangles of the placed models that stop movement for want of
    /// simple volumes.
    movement_mesh: Option<TriMesh>,
    /// The triangles of the placed models that stop shots.
    shot_mesh: Option<SurfacedMesh>,
}

/// One of the shapes a channel is made of.
#[derive(Clone, Copy)]
enum Part<'a> {
    Convex(&'a Compound),
    Triangles(&'a TriMesh),
}

impl Part<'_> {
    fn shape(&self) -> &dyn Shape {
        match self {
            Self::Convex(compound) => *compound,
            Self::Triangles(mesh) => *mesh,
        }
    }

    fn cast_ray(&self, ray: &Ray, max_distance: f32) -> Option<RayIntersection> {
        let pose = Pose::identity();
        match self {
            Self::Convex(compound) => {
                compound.cast_ray_and_get_normal(&pose, ray, max_distance, true)
            }
            Self::Triangles(mesh) => mesh.cast_ray_and_get_normal(&pose, ray, max_distance, true),
        }
    }
}

impl StaticCollisionWorld {
    /// Builds the collision volumes of a set of solids. Each has the
    /// default surface type until [`Self::with_solid_surfaces`] gives the
    /// solids that name one theirs.
    ///
    /// # Errors
    ///
    /// Fails when there is no solid, or when one of them has no volume.
    pub fn new(
        solids: impl IntoIterator<Item = impl Into<SurfacedSolid>>,
    ) -> Result<Self, PhysicsError> {
        let solids: Vec<SurfacedSolid> = solids.into_iter().map(Into::into).collect();
        let shapes = solids
            .iter()
            .map(|described| placed_shape(described.solid))
            .collect::<Result<Vec<_>, _>>()?;
        if shapes.is_empty() {
            return Err(PhysicsError::Empty);
        }
        Ok(Self {
            solid_surfaces: vec![SurfaceId::DEFAULT; solids.len()].into(),
            generated: Arc::new(GeneratedScenery {
                compound: Compound::new(shapes),
                solids,
            }),
            hulls: None,
            movement_mesh: None,
            shot_mesh: None,
        })
    }

    /// The names of the surface types the generated scenery is made of,
    /// each once, in the order of the names.
    #[must_use]
    pub fn solid_surface_names(&self) -> Vec<&'static str> {
        let mut names: Vec<&'static str> = self
            .generated
            .solids
            .iter()
            .filter_map(|described| described.surface)
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// The same world, in which each solid of the generated scenery that
    /// names a surface type has the one `surface_named` gives for that
    /// name. Nothing else is rebuilt.
    #[must_use]
    pub fn with_solid_surfaces(&self, surface_named: &dyn Fn(&str) -> SurfaceId) -> Self {
        Self {
            solid_surfaces: self
                .generated
                .solids
                .iter()
                .map(|described| described.surface.map_or(SurfaceId::DEFAULT, surface_named))
                .collect(),
            ..self.clone()
        }
    }

    /// The same generated scenery with `placed` as its placed models, in
    /// place of those it had. `surface_of` says what a material is for a
    /// round, by its name.
    ///
    /// # Errors
    ///
    /// Fails when a simple volume encloses nothing where it is placed, or
    /// when the triangles cannot be collided against.
    pub fn with_models(
        &self,
        placed: &[PlacedCollision],
        surface_of: &dyn Fn(&str) -> MaterialSurface,
    ) -> Result<Self, PhysicsError> {
        let mut hulls = Vec::new();
        let mut movement = MeshBuilder::default();
        let mut shots = MeshBuilder::default();
        for object in placed {
            let place = |point: &Vec3| to_physics(object.world_from_local.transform_point3(*point));
            match object.collision.movement_shape() {
                MovementShape::Nothing => {}
                MovementShape::Hulls(volumes) => {
                    let flat = || PhysicsError::FlatVolume(object.model.to_string());
                    // A placement that squashes space along a direction
                    // leaves no volume to any hull.
                    if !object.world_from_local.determinant().is_normal() {
                        return Err(flat());
                    }
                    for volume in volumes {
                        let points: Vec<Vector> = volume.iter().map(place).collect();
                        let hull = SharedShape::convex_hull(&points).ok_or_else(flat)?;
                        hulls.push((Pose::identity(), hull));
                    }
                }
                MovementShape::Triangles(mesh) => {
                    movement.push(mesh, object.world_from_local, surface_of)?;
                }
            }
            if let Some(mesh) = object.collision.shot_mesh() {
                shots.push(mesh, object.world_from_local, surface_of)?;
            }
        }
        Ok(Self {
            generated: Arc::clone(&self.generated),
            solid_surfaces: Arc::clone(&self.solid_surfaces),
            hulls: (!hulls.is_empty()).then(|| Compound::new(hulls)),
            movement_mesh: movement.build()?.map(|surfaced| surfaced.mesh),
            shot_mesh: shots.build()?,
        })
    }

    /// The shapes that stop movement.
    fn movement_parts(&self) -> impl Iterator<Item = Part<'_>> {
        [
            Some(Part::Convex(&self.generated.compound)),
            self.hulls.as_ref().map(Part::Convex),
            self.movement_mesh.as_ref().map(Part::Triangles),
        ]
        .into_iter()
        .flatten()
    }

    /// Sweeps a capsule against one of the shapes that stop movement.
    fn sweep_part(sweep: Sweep, part: Part<'_>, max_distance: f32) -> Option<SweepHit> {
        let (pose, shape) = placed_capsule(sweep.capsule, sweep.bottom);
        // The scenery is the first shape and sits in world space, so the
        // point and the normal reported on it are in world space too.
        let hit = query::cast_shapes(
            &Pose::identity(),
            Vector::ZERO,
            part.shape(),
            &pose,
            to_physics(sweep.direction),
            &shape,
            sweep.cast_options(max_distance),
        );
        // The only failure is a pair of shapes the library cannot cast,
        // which a capsule against boxes, convex hulls and triangles never
        // is.
        let hit = hit.ok().flatten()?;
        let swept = SweepHit {
            distance: hit.time_of_impact,
            point: from_physics(hit.witness1),
            normal: from_physics(hit.normal1),
        };
        Some(match part {
            Part::Convex(compound) => {
                let solid = usize::try_from(hit.subshape1)
                    .ok()
                    .and_then(|index| compound.shapes().get(index));
                match solid {
                    Some((solid_pose, solid_shape)) => {
                        sweep.refined(swept, solid_pose, solid_shape.as_ref())
                    }
                    None => swept,
                }
            }
            Part::Triangles(mesh) => {
                let is_known =
                    usize::try_from(hit.subshape1).is_ok_and(|index| index < mesh.num_triangles());
                if is_known {
                    let triangle = mesh.triangle(hit.subshape1);
                    sweep.refined(swept, &Pose::identity(), &triangle)
                } else {
                    swept
                }
            }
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
        self.movement_parts()
            .filter_map(|part| Self::sweep_part(sweep, part, max_distance))
            .min_by(|a, b| a.distance.total_cmp(&b.distance))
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
        // As above, these pairs of shapes are always supported.
        self.movement_parts().any(|part| {
            query::intersection_test(&Pose::identity(), part.shape(), &pose, &shape)
                .is_ok_and(|intersection| intersection.intersecting)
        })
    }

    fn cast_movement_ray(
        &self,
        origin: Vec3,
        direction: Vec3,
        max_distance: f32,
    ) -> Option<RayHit> {
        let ray = Ray::new(to_physics(origin), to_physics(direction));
        self.movement_parts()
            .filter_map(|part| part.cast_ray(&ray, max_distance))
            .map(ray_hit)
            .min_by(|a, b| a.distance.total_cmp(&b.distance))
    }

    fn cast_shot_ray(&self, origin: Vec3, direction: Vec3, max_distance: f32) -> Option<ShotHit> {
        let ray = Ray::new(to_physics(origin), to_physics(direction));
        let on_solids = Part::Convex(&self.generated.compound)
            .cast_ray(&ray, max_distance)
            .map(|hit| ShotHit {
                hit: ray_hit(hit),
                surface: usize::try_from(hit.subshape)
                    .ok()
                    .and_then(|solid| self.solid_surfaces.get(solid))
                    .copied()
                    .unwrap_or_default(),
                matter: Matter::Solid,
            });
        let on_models = self.shot_mesh.as_ref().and_then(|surfaced| {
            Part::Triangles(&surfaced.mesh)
                .cast_ray(&ray, max_distance)
                .map(|hit| {
                    let material = surfaced.material_of(hit.subshape);
                    ShotHit {
                        hit: ray_hit(hit),
                        surface: material.surface,
                        matter: material.matter,
                    }
                })
        });
        [on_solids, on_models]
            .into_iter()
            .flatten()
            .min_by(|a, b| a.hit.distance.total_cmp(&b.hit.distance))
    }

    fn solid_exit(
        &self,
        entry: Vec3,
        direction: Vec3,
        reach: f32,
        is_crossed: &dyn Fn(SurfaceId) -> bool,
    ) -> Option<f32> {
        // The way starts just before the face the round enters by, so that
        // this face and those that touch it are counted like the others.
        let start = entry - direction * SURFACE_SKIN;
        let length = reach + 2.0 * SURFACE_SKIN;
        let mut faces = Faces::new();
        self.generated
            .gather_faces(start, direction, length, &self.solid_surfaces, &mut faces);
        if let Some(surfaced) = &self.shot_mesh {
            surfaced.gather_faces(start, direction, length, &mut faces);
        }
        faces
            .way_out(is_crossed)
            .map(|distance| (distance - SURFACE_SKIN).max(0.0))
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
    use coriolis_core::content::{
        ChannelResponse, CollisionSettings, ContentPath, Disappearance, MaterialRun, ModelCollision,
    };
    use coriolis_core::fingerprint::Fingerprint;
    use coriolis_core::math::Aabb;
    use coriolis_core::solid::{Heading, Wedge};
    use coriolis_sim::surface::{Crossing, Ricochet, SurfaceType, SurfaceTypes};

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

    /// The surface type the tests give the material "steel": any but the
    /// default one.
    fn steel() -> SurfaceId {
        let colour = (0.5, 0.5, 0.5);
        let named = |name: &str| SurfaceType {
            name: name.to_owned(),
            colour,
            crossing: Crossing::Never,
            ricochet: Ricochet::Never,
        };
        let types = SurfaceTypes {
            default: named("default"),
            types: vec![named("steel")],
        };
        types.id_of("steel").unwrap()
    }

    /// Where the sheet of the tests stands, along Y.
    const SHEET_Y: f32 = -4.0;

    /// A model made of `quads`, each with its material, and of volumes.
    fn model(
        quads: &[([Vec3; 4], &str)],
        hulls: Vec<Vec<Vec3>>,
        settings: CollisionSettings,
    ) -> ModelCollision {
        let vertices = quads.iter().flat_map(|(corners, _)| *corners).collect();
        let triangles = (0..quads.len())
            .flat_map(|quad| {
                let first = u32::try_from(quad * 4).unwrap();
                [[first, first + 1, first + 2], [first, first + 2, first + 3]]
            })
            .collect();
        let materials = quads
            .iter()
            .map(|(_, material)| MaterialRun {
                material: (*material).to_owned(),
                triangle_count: 2,
            })
            .collect();
        let mesh = CollisionMesh::new(vertices, triangles, materials).unwrap();
        ModelCollision::new(hulls, mesh, settings).unwrap()
    }

    /// A quad standing on the plane Y = 0, from `low` to `high` in X and Z.
    fn standing_quad(low: (f32, f32), high: (f32, f32)) -> [Vec3; 4] {
        [
            Vec3::new(low.0, 0.0, low.1),
            Vec3::new(high.0, 0.0, low.1),
            Vec3::new(high.0, 0.0, high.1),
            Vec3::new(low.0, 0.0, high.1),
        ]
    }

    /// A sheet 4 m wide and 3 m high with no volume: wood west of its
    /// middle, steel east of it.
    fn sheet(settings: CollisionSettings) -> ModelCollision {
        model(
            &[
                (standing_quad((-2.0, 0.0), (0.0, 3.0)), "wood"),
                (standing_quad((0.0, 0.0), (2.0, 3.0)), "steel"),
            ],
            Vec::new(),
            settings,
        )
    }

    /// The corners of a box around the origin, 1 m to each side.
    fn box_corners() -> Vec<Vec3> {
        (0..8)
            .map(|corner| {
                let side = |bit: u32| if corner & bit == 0 { -1.0 } else { 1.0 };
                Vec3::new(side(1), side(2), side(4))
            })
            .collect()
    }

    fn placed(collision: ModelCollision, world_from_local: Mat4) -> PlacedCollision {
        PlacedCollision {
            model: ContentPath::new("props/model").unwrap(),
            world_from_local,
            collision: Arc::new(collision),
            identity: Fingerprint::of(b"model"),
            disappears: Disappearance::Auto,
        }
    }

    /// Thickness of the material "plank" of the tests, a sheet.
    const PLANK_THICKNESS: f32 = 0.02;

    /// What the materials of the tests are: "steel" is solid steel,
    /// "plank" a sheet of the default type, anything else is solid and of
    /// the default type.
    fn material_surface(material: &str) -> MaterialSurface {
        match material {
            "steel" => MaterialSurface::solid(steel()),
            "plank" => MaterialSurface {
                surface: SurfaceId::DEFAULT,
                matter: Matter::Sheet {
                    thickness: PLANK_THICKNESS,
                },
            },
            _ => MaterialSurface::default(),
        }
    }

    /// The world of the tests with one model placed in it.
    fn world_with(collision: ModelCollision, world_from_local: Mat4) -> StaticCollisionWorld {
        world()
            .with_models(&[placed(collision, world_from_local)], &material_surface)
            .unwrap()
    }

    fn sheet_world(settings: CollisionSettings) -> StaticCollisionWorld {
        world_with(
            sheet(settings),
            Mat4::from_translation(Vec3::new(0.0, SHEET_Y, 0.0)),
        )
    }

    #[test]
    fn a_capsule_stops_a_radius_short_of_placed_triangles_from_either_side() {
        let world = sheet_world(CollisionSettings::default());
        for (start_y, direction) in [(0.0, Vec3::NEG_Y), (2.0 * SHEET_Y, Vec3::Y)] {
            let start = Vec3::new(0.5, start_y, 0.5);
            let hit = world
                .sweep_capsule(CAPSULE, start, direction, 10.0, 0.0)
                .unwrap();
            assert!(
                (hit.distance - (SHEET_Y.abs() - CAPSULE.radius)).abs() < TOLERANCE,
                "{hit:?}"
            );
            assert!(hit.normal.abs_diff_eq(-direction, TOLERANCE), "{hit:?}");
            assert!((hit.point.y - SHEET_Y).abs() < POINT_TOLERANCE, "{hit:?}");
            // With a clearance, that much earlier.
            let kept = world
                .sweep_capsule(CAPSULE, start, direction, 10.0, 0.05)
                .unwrap();
            assert!((hit.distance - kept.distance - 0.05).abs() < TOLERANCE);
        }
        assert!(world.capsule_overlaps(CAPSULE, Vec3::new(0.5, SHEET_Y, 0.5)));
        assert!(!world.capsule_overlaps(CAPSULE, Vec3::new(0.5, SHEET_Y + 1.0, 0.5)));
        // The world it was made from has no sheet.
        assert!(!self::world().capsule_overlaps(CAPSULE, Vec3::new(0.5, SHEET_Y, 0.5)));
    }

    #[test]
    fn a_capsule_lands_on_placed_triangles() {
        // The sheet laid flat towards -Y, 1 m above the floor.
        let lying = Mat4::from_translation(Vec3::new(0.0, SHEET_Y, 1.0))
            * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let world = world_with(sheet(CollisionSettings::default()), lying);
        let hit = world
            .sweep_capsule(
                CAPSULE,
                Vec3::new(0.5, SHEET_Y - 1.0, 3.0),
                Vec3::NEG_Z,
                10.0,
                0.0,
            )
            .unwrap();
        assert!((hit.distance - 2.0).abs() < TOLERANCE, "{hit:?}");
        assert!(hit.normal.abs_diff_eq(WORLD_UP, TOLERANCE), "{hit:?}");
    }

    #[test]
    fn a_shot_names_the_surface_of_the_triangle_it_meets() {
        let world = sheet_world(CollisionSettings::default());
        let surface_at = |x: f32, direction: Vec3| {
            let origin = Vec3::new(x, SHEET_Y - direction.y * 2.0, 1.0);
            let shot = world.cast_shot_ray(origin, direction, 10.0).unwrap();
            assert!((shot.hit.distance - 2.0).abs() < TOLERANCE, "{shot:?}");
            assert!(
                shot.hit.normal.abs_diff_eq(-direction, TOLERANCE),
                "{shot:?}"
            );
            shot.surface
        };
        // From the front and from the back: a triangle has two sides.
        for direction in [Vec3::Y, Vec3::NEG_Y] {
            assert_eq!(surface_at(-1.0, direction), SurfaceId::DEFAULT);
            assert_eq!(surface_at(1.0, direction), steel());
        }
        // The generated scenery has the default type.
        let floor = world
            .cast_shot_ray(Vec3::new(8.0, 8.0, 1.0), Vec3::NEG_Z, 5.0)
            .unwrap();
        assert_eq!(floor.surface, SurfaceId::DEFAULT);
        assert!((floor.hit.distance - 1.0).abs() < TOLERANCE);
    }

    #[test]
    fn each_channel_meets_its_own_shape_or_nothing() {
        let origin = Vec3::new(0.5, 0.0, 1.0);
        let block = |settings| {
            let quads = [(standing_quad((-2.0, 0.0), (2.0, 3.0)), "steel")];
            let collision = model(&quads, vec![box_corners()], settings);
            world_with(
                collision,
                Mat4::from_translation(Vec3::new(0.0, SHEET_Y, 1.0)),
            )
        };
        let distances = |world: &StaticCollisionWorld| {
            (
                world
                    .cast_movement_ray(origin, Vec3::NEG_Y, 6.0)
                    .map(|hit| hit.distance),
                world
                    .cast_shot_ray(origin, Vec3::NEG_Y, 6.0)
                    .map(|shot| shot.hit.distance),
            )
        };
        let near = |found: Option<f32>, expected: f32| {
            found.is_some_and(|distance| (distance - expected).abs() < TOLERANCE)
        };
        // Movement meets the volume, 1 m before the triangles shots meet.
        let (movement, shots) = distances(&block(CollisionSettings::default()));
        assert!(
            near(movement, 3.0) && near(shots, 4.0),
            "{movement:?} {shots:?}"
        );
        // Without a volume, movement meets the triangles too.
        let (movement, shots) = distances(&sheet_world(CollisionSettings::default()));
        assert!(
            near(movement, 4.0) && near(shots, 4.0),
            "{movement:?} {shots:?}"
        );

        let ignores_movement = CollisionSettings {
            movement: ChannelResponse::Ignore,
            ..CollisionSettings::default()
        };
        let ignores_shots = CollisionSettings {
            shots: ChannelResponse::Ignore,
            ..CollisionSettings::default()
        };
        let (movement, shots) = distances(&block(ignores_movement));
        assert!(
            movement.is_none() && near(shots, 4.0),
            "{movement:?} {shots:?}"
        );
        let (movement, shots) = distances(&block(ignores_shots));
        assert!(
            near(movement, 3.0) && shots.is_none(),
            "{movement:?} {shots:?}"
        );
        let sweep = |world: &StaticCollisionWorld| {
            world.sweep_capsule(CAPSULE, Vec3::new(0.5, 0.0, 0.5), Vec3::NEG_Y, 6.0, 0.0)
        };
        assert!(sweep(&block(ignores_movement)).is_none());
        assert!(sweep(&sheet_world(ignores_movement)).is_none());
        assert!(sweep(&block(ignores_shots)).is_some());
    }

    #[test]
    fn a_volume_squashed_flat_where_it_is_placed_is_refused() {
        let collision = model(
            &[(standing_quad((-2.0, 0.0), (2.0, 3.0)), "steel")],
            vec![box_corners()],
            CollisionSettings::default(),
        );
        let squashed = Mat4::from_scale(Vec3::new(1.0, 1.0, 0.0));
        let outcome = world().with_models(&[placed(collision, squashed)], &material_surface);
        assert_eq!(
            outcome.err(),
            Some(PhysicsError::FlatVolume("props/model".to_owned()))
        );
    }

    #[test]
    fn a_world_needs_solids_with_a_volume() {
        assert_eq!(
            StaticCollisionWorld::new(Vec::<Solid>::new()).err(),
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
            .cast_shot_ray(Vec3::new(6.0, 0.0, 5.0), Vec3::NEG_Z, 10.0)
            .unwrap()
            .hit;
        assert!((down.distance - 4.0).abs() < TOLERANCE);
        let slope = Vec3::new(-1.0, 0.0, 1.0).normalize();
        assert!(down.normal.abs_diff_eq(slope, TOLERANCE));
        assert!(
            world
                .cast_movement_ray(Vec3::new(6.0, 0.0, 5.0), Vec3::NEG_Z, 1.0)
                .is_none()
        );
    }

    /// A closed box made of triangles that share their corners, from `low`
    /// to `high`, its faces looking out.
    fn closed_box(low: Vec3, high: Vec3, material: &str) -> ModelCollision {
        const FACES: [[u32; 4]; 6] = [
            [0, 4, 6, 2],
            [1, 3, 7, 5],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 2, 3, 1],
            [4, 5, 7, 6],
        ];
        let vertices = (0..8)
            .map(|corner| {
                let side = |bit: u32, axis: usize| {
                    if corner & bit == 0 {
                        low.to_array()[axis]
                    } else {
                        high.to_array()[axis]
                    }
                };
                Vec3::new(side(1, 0), side(2, 1), side(4, 2))
            })
            .collect();
        let triangles = FACES
            .iter()
            .flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]])
            .collect();
        let materials = vec![MaterialRun {
            material: material.to_owned(),
            triangle_count: 12,
        }];
        let mesh = CollisionMesh::new(vertices, triangles, materials).unwrap();
        ModelCollision::new(Vec::new(), mesh, CollisionSettings::default()).unwrap()
    }

    /// A floor under everything and, on it, the solids of a test.
    fn solids_on_a_floor(solids: &[Aabb]) -> StaticCollisionWorld {
        let floor = Aabb::from_corners(Vec3::new(-50.0, -50.0, -1.0), Vec3::new(50.0, 50.0, 0.0));
        StaticCollisionWorld::new(
            std::iter::once(floor)
                .chain(solids.iter().copied())
                .map(Solid::Box),
        )
        .unwrap()
    }

    /// A floor under everything and, on it, one model.
    fn model_on_a_floor(collision: ModelCollision, world_from_local: Mat4) -> StaticCollisionWorld {
        solids_on_a_floor(&[])
            .with_models(&[placed(collision, world_from_local)], &material_surface)
            .unwrap()
    }

    /// How far a round that flies from `origin` along `direction` goes
    /// through the solid matter it meets first, when it has a way out
    /// within `reach`: where it enters, and how much matter it crosses.
    fn way_through(
        world: &StaticCollisionWorld,
        origin: Vec3,
        direction: Vec3,
        reach: f32,
    ) -> Option<(f32, f32)> {
        let shot = world.cast_shot_ray(origin, direction, 100.0)?;
        assert_eq!(shot.matter, Matter::Solid);
        let entry = origin + direction * shot.hit.distance;
        world
            .solid_exit(entry, direction, reach, &|_| true)
            .map(|thickness| (shot.hit.distance, thickness))
    }

    /// A wall 20 cm thick whose near face is at Y = 2.
    fn thick_wall() -> Aabb {
        Aabb::from_corners(Vec3::new(-2.0, 2.0, 0.0), Vec3::new(2.0, 2.2, 3.0))
    }

    #[test]
    fn a_box_is_as_thick_as_the_way_through_it() {
        let world = solids_on_a_floor(&[thick_wall()]);
        let origin = Vec3::new(0.0, 0.0, 1.0);
        let (enters, thickness) = way_through(&world, origin, Vec3::Y, 1.0).unwrap();
        assert!((enters - 2.0).abs() < TOLERANCE);
        assert!((thickness - 0.2).abs() < TOLERANCE, "{thickness}");
        // At 60 degrees from the normal, twice as thick.
        let slanted = Vec3::new(
            60.0_f32.to_radians().sin(),
            60.0_f32.to_radians().cos(),
            0.0,
        );
        let beside = Vec3::new(-1.5, 1.0, 1.0);
        let (_, thickness) = way_through(&world, beside, slanted, 1.0).unwrap();
        assert!((thickness - 0.4).abs() < TOLERANCE, "{thickness}");
        // From the other side as well.
        let (_, thickness) =
            way_through(&world, Vec3::new(0.0, 5.0, 1.0), Vec3::NEG_Y, 1.0).unwrap();
        assert!((thickness - 0.2).abs() < TOLERANCE, "{thickness}");
        // A way out beyond what the round can cross is no way out.
        assert_eq!(way_through(&world, origin, Vec3::Y, 0.15), None);
        // The ground has no other side within reach.
        assert_eq!(way_through(&world, origin, Vec3::NEG_Z, 0.5), None);
    }

    #[test]
    fn a_wedge_is_as_thick_as_the_way_under_its_slope() {
        // The ramp of the world climbs eastwards from X = 5 to a height
        // of 2 at X = 7: level at a height of 1, it is entered at X = 6.
        let (enters, thickness) =
            way_through(&world(), Vec3::new(4.0, 0.0, 1.0), Vec3::X, 2.0).unwrap();
        assert!((enters - 2.0).abs() < TOLERANCE, "{enters}");
        assert!((thickness - 1.0).abs() < TOLERANCE, "{thickness}");
    }

    #[test]
    fn a_closed_mesh_is_as_thick_as_the_way_through_it() {
        let wall = thick_wall();
        let world = model_on_a_floor(closed_box(wall.min(), wall.max(), "steel"), Mat4::IDENTITY);
        // Not at the middle of a face, where two triangles meet: that is
        // the next test.
        let origin = Vec3::new(0.3, -1.0, 1.2);
        for (origin, direction) in [(origin, Vec3::Y), (Vec3::new(0.3, 5.0, 1.2), Vec3::NEG_Y)] {
            let shot = world.cast_shot_ray(origin, direction, 10.0).unwrap();
            assert_eq!(shot.surface, steel());
            let (_, thickness) = way_through(&world, origin, direction, 1.0).unwrap();
            assert!((thickness - 0.2).abs() < TOLERANCE, "{thickness}");
        }
        let slanted = Vec3::new(0.6, 0.8, 0.0);
        let beside = Vec3::new(-1.5, 1.0, 1.2);
        let (_, thickness) = way_through(&world, beside, slanted, 1.0).unwrap();
        assert!((thickness - 0.25).abs() < TOLERANCE, "{thickness}");
    }

    #[test]
    fn a_shot_along_a_seam_or_through_an_edge_counts_each_face_once() {
        let wall = thick_wall();
        let world = model_on_a_floor(closed_box(wall.min(), wall.max(), "steel"), Mat4::IDENTITY);
        // The middle of a face is on the edge its two triangles share,
        // going in and coming out.
        let middle = Vec3::new(0.0, -1.0, 1.5);
        let (_, thickness) = way_through(&world, middle, Vec3::Y, 1.0).unwrap();
        assert!((thickness - 0.2).abs() < TOLERANCE, "{thickness}");
        // A corner of the face, seen from the diagonal: the round enters
        // by the edge two faces of the box share.
        let towards_edge = Vec3::new(1.0, 1.0, 0.0).normalize();
        let origin = Vec3::new(-2.0, 2.0, 1.2) - towards_edge * 2.0;
        let (enters, thickness) = way_through(&world, origin, towards_edge, 1.0).unwrap();
        assert!((enters - 2.0).abs() < TOLERANCE, "{enters}");
        assert!(
            (thickness - 0.2 * 2.0_f32.sqrt()).abs() < TOLERANCE,
            "{thickness}"
        );
    }

    #[test]
    fn a_sheet_says_its_thickness_from_either_side() {
        let quads = [(standing_quad((-2.0, 0.0), (2.0, 3.0)), "plank")];
        let world = world_with(
            model(&quads, Vec::new(), CollisionSettings::default()),
            Mat4::from_translation(Vec3::new(0.0, SHEET_Y, 0.0)),
        );
        for direction in [Vec3::Y, Vec3::NEG_Y, Vec3::new(0.6, 0.8, 0.0)] {
            let origin = Vec3::new(0.5, SHEET_Y, 1.0) - direction * 2.0;
            let shot = world.cast_shot_ray(origin, direction, 10.0).unwrap();
            assert_eq!(
                shot.matter,
                Matter::Sheet {
                    thickness: PLANK_THICKNESS
                }
            );
            assert!((shot.hit.distance - 2.0).abs() < TOLERANCE);
        }
    }

    #[test]
    fn solid_matter_with_no_way_out_has_no_thickness() {
        // A plane that wears a solid material, from its front and from
        // its back.
        let world = sheet_world(CollisionSettings::default());
        for direction in [Vec3::Y, Vec3::NEG_Y] {
            let origin = Vec3::new(1.0, SHEET_Y, 1.0) - direction * 2.0;
            assert_eq!(way_through(&world, origin, direction, 5.0), None);
        }
        // A box with a face missing, met through the face opposite the
        // hole and through the hole.
        let mut open = closed_box(Vec3::new(-1.0, 2.0, 0.5), Vec3::new(1.0, 3.0, 2.5), "steel");
        let mesh = open.mesh();
        let kept: Vec<[u32; 3]> = mesh.triangles()[..10].to_vec();
        let materials = vec![MaterialRun {
            material: "steel".to_owned(),
            triangle_count: 10,
        }];
        let mesh = CollisionMesh::new(mesh.vertices().to_vec(), kept, materials).unwrap();
        open = ModelCollision::new(Vec::new(), mesh, CollisionSettings::default()).unwrap();
        let world = model_on_a_floor(open, Mat4::IDENTITY);
        // The top is missing: down through the hole, then up to it.
        assert_eq!(
            way_through(&world, Vec3::new(0.2, 2.4, 5.0), Vec3::NEG_Z, 5.0),
            None
        );
        assert_eq!(
            way_through(&world, Vec3::new(0.2, 2.4, 0.2), Vec3::Z, 5.0),
            None
        );
        // Across it, where it is closed, it has its thickness.
        let (_, thickness) = way_through(&world, Vec3::new(0.2, 0.0, 1.2), Vec3::Y, 5.0).unwrap();
        assert!((thickness - 1.0).abs() < TOLERANCE);
    }

    #[test]
    fn volumes_that_overlap_or_touch_are_one_stretch_of_matter() {
        let origin = Vec3::new(0.0, 0.0, 1.0);
        // A pillar sunk into the wall and sticking out of its far side.
        let pillar = Aabb::from_corners(Vec3::new(-0.3, 2.1, 0.0), Vec3::new(0.3, 2.5, 3.0));
        let sunk = solids_on_a_floor(&[thick_wall(), pillar]);
        let (_, thickness) = way_through(&sunk, origin, Vec3::Y, 2.0).unwrap();
        assert!((thickness - 0.5).abs() < TOLERANCE, "{thickness}");
        // Beside the pillar the wall has its own thickness.
        let beside = Vec3::new(1.0, 0.0, 1.0);
        let (_, thickness) = way_through(&sunk, beside, Vec3::Y, 2.0).unwrap();
        assert!((thickness - 0.2).abs() < TOLERANCE, "{thickness}");
        // Two walls end to end.
        let behind = Aabb::from_corners(Vec3::new(-2.0, 2.2, 0.0), Vec3::new(2.0, 2.6, 3.0));
        let touching = solids_on_a_floor(&[thick_wall(), behind]);
        let (_, thickness) = way_through(&touching, origin, Vec3::Y, 2.0).unwrap();
        assert!((thickness - 0.6).abs() < TOLERANCE, "{thickness}");
        // Two walls with air between them are two.
        let apart = Aabb::from_corners(Vec3::new(-2.0, 2.3, 0.0), Vec3::new(2.0, 2.6, 3.0));
        let spaced = solids_on_a_floor(&[thick_wall(), apart]);
        let (_, thickness) = way_through(&spaced, origin, Vec3::Y, 2.0).unwrap();
        assert!((thickness - 0.2).abs() < TOLERANCE, "{thickness}");
        // A model sunk into a generated wall, and one that touches it.
        for (near, far, expected) in [(2.1, 2.5, 0.5), (2.2, 2.6, 0.6)] {
            let model = closed_box(
                Vec3::new(-1.0, near, 0.2),
                Vec3::new(1.0, far, 2.0),
                "steel",
            );
            let world = solids_on_a_floor(&[thick_wall()])
                .with_models(&[placed(model, Mat4::IDENTITY)], &material_surface)
                .unwrap();
            let from = Vec3::new(0.3, 0.0, 1.2);
            let (_, thickness) = way_through(&world, from, Vec3::Y, 2.0).unwrap();
            assert!((thickness - expected).abs() < TOLERANCE, "{thickness}");
        }
    }

    #[test]
    fn matter_that_cannot_be_crossed_leaves_no_way_out() {
        let model = closed_box(Vec3::new(-1.0, 2.1, 0.2), Vec3::new(1.0, 2.5, 2.0), "steel");
        let world = solids_on_a_floor(&[thick_wall()])
            .with_models(&[placed(model, Mat4::IDENTITY)], &material_surface)
            .unwrap();
        let origin = Vec3::new(0.3, 0.0, 1.2);
        let entry = origin + Vec3::Y * 2.0;
        let not_steel = |surface: SurfaceId| surface != steel();
        assert_eq!(world.solid_exit(entry, Vec3::Y, 2.0, &not_steel), None);
        assert!(world.solid_exit(entry, Vec3::Y, 2.0, &|_| true).is_some());
        // Beside the steel the wall is crossed.
        let beside = Vec3::new(1.5, 2.0, 1.2);
        assert!(world.solid_exit(beside, Vec3::Y, 2.0, &not_steel).is_some());
    }

    #[test]
    fn a_mirrored_placement_keeps_matter_inside() {
        let wall = thick_wall();
        let mirror = Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0));
        let world = model_on_a_floor(closed_box(wall.min(), wall.max(), "steel"), mirror);
        // The wall now stands between Y = -2.2 and Y = -2.
        let origin = Vec3::new(0.3, 0.0, 1.2);
        let (enters, thickness) = way_through(&world, origin, Vec3::NEG_Y, 1.0).unwrap();
        assert!((enters - 2.0).abs() < TOLERANCE);
        assert!((thickness - 0.2).abs() < TOLERANCE, "{thickness}");
        let (_, thickness) = way_through(&world, Vec3::new(0.3, -5.0, 1.2), Vec3::Y, 1.0).unwrap();
        assert!((thickness - 0.2).abs() < TOLERANCE, "{thickness}");
    }

    #[test]
    fn a_round_that_starts_inside_matter_has_no_way_counted() {
        let world = solids_on_a_floor(&[thick_wall()]);
        // From the middle of the wall: the face it meets is one it leaves.
        let inside = Vec3::new(0.0, 2.1, 1.0);
        assert_eq!(world.solid_exit(inside, Vec3::Y, 2.0, &|_| true), None);
    }

    #[test]
    fn generated_solids_have_the_surface_type_they_name() {
        let floor = Aabb::from_corners(Vec3::new(-5.0, -5.0, -1.0), Vec3::new(5.0, 5.0, 0.0));
        let world = StaticCollisionWorld::new([
            SurfacedSolid::from(Solid::Box(floor)),
            SurfacedSolid {
                solid: Solid::Box(thick_wall()),
                surface: Some("steel"),
            },
        ])
        .unwrap();
        assert_eq!(world.solid_surface_names(), ["steel"]);
        let at_wall = |world: &StaticCollisionWorld| {
            world
                .cast_shot_ray(Vec3::new(0.0, 0.0, 1.0), Vec3::Y, 10.0)
                .unwrap()
                .surface
        };
        // Until the names are resolved everything has the default type.
        assert_eq!(at_wall(&world), SurfaceId::DEFAULT);
        let resolved = world.with_solid_surfaces(&|name| {
            assert_eq!(name, "steel");
            steel()
        });
        assert_eq!(at_wall(&resolved), steel());
        assert_eq!(at_wall(&world), SurfaceId::DEFAULT);
        let floor_hit = resolved
            .cast_shot_ray(Vec3::new(0.0, 0.0, 1.0), Vec3::NEG_Z, 10.0)
            .unwrap();
        assert_eq!(floor_hit.surface, SurfaceId::DEFAULT);
        assert_eq!(floor_hit.matter, Matter::Solid);
        // Placing models keeps the types of the solids.
        let with_models = resolved.with_models(&[], &material_surface).unwrap();
        assert_eq!(at_wall(&with_models), steel());
    }
}
