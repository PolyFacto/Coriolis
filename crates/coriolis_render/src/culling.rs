//! The rules that decide what is not worth drawing: what is out of view,
//! and what faces away from the camera.
//!
//! The graphics card applies them in the shaders, cluster by cluster. They
//! are written here too, in the same terms, so that the property that
//! matters is tested without a graphics card: nothing visible is ever left
//! out. A change to one side is a change to the other.

use coriolis_core::math::{Mat4, Vec3, Vec4};
use coriolis_geometry::{Cluster, NormalCone, Sphere};

use crate::interface::FRUSTUM_PLANE_COUNT;

/// Share of its largest scale by which the scales of an instance along its
/// three axes may differ before the instance counts as stretched.
const STRETCH_TOLERANCE: f32 = 1e-3;

/// Number of planes that bound what a camera sees.
const PLANE_COUNT: usize = FRUSTUM_PLANE_COUNT as usize;

/// What a camera sees, as the planes that bound it. Positions are relative
/// to the camera, in the axes of the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frustum {
    /// Each plane as a unit vector that points inside, then the distance of
    /// the camera from the plane on that side.
    planes: [Vec4; PLANE_COUNT],
}

impl Frustum {
    /// The frustum of a camera, from the matrix that takes positions
    /// relative to it to clip space. The far plane is at infinity.
    #[must_use]
    pub fn new(clip_from_camera_relative: Mat4) -> Self {
        let [x, y, depth, w] = [0, 1, 2, 3].map(|row| clip_from_camera_relative.row(row));
        // A point is in view when its clip coordinates satisfy
        // -w <= x <= w, -w <= y <= w and depth <= w. Depth is reversed: the
        // last one is the near plane.
        let planes =
            [w + x, w - x, w + y, w - y, w - depth].map(|plane| plane / plane.truncate().length());
        Self { planes }
    }

    /// The planes, as the shaders take them.
    pub(crate) fn planes(&self) -> [[f32; 4]; PLANE_COUNT] {
        self.planes.map(|plane| plane.to_array())
    }

    /// Whether a ball is wholly outside what the camera sees.
    #[must_use]
    pub fn is_out_of_view(&self, center: Vec3, radius: f32) -> bool {
        self.planes
            .iter()
            .any(|inside| inside.truncate().dot(center) + inside.w < -radius)
    }
}

/// Where a mesh is placed in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// Where the mesh's own axes point in the world, scaled.
    axes: [Vec3; 3],
    /// Where the mesh's origin is in the world.
    translation: Vec3,
    /// The largest of the scales along the three axes.
    scale: f32,
    /// Whether the mesh is scaled more along one axis than along another.
    is_stretched: bool,
}

impl Placement {
    /// Reads a placement from its matrix, which may move, rotate and scale
    /// a mesh along its own axes, but not skew or mirror it.
    #[must_use]
    pub fn new(world_from_local: Mat4) -> Self {
        let axes = [
            world_from_local.x_axis.truncate(),
            world_from_local.y_axis.truncate(),
            world_from_local.z_axis.truncate(),
        ];
        let scales = axes.map(Vec3::length);
        let scale = scales.into_iter().fold(0.0, f32::max);
        let smallest = scales.into_iter().fold(f32::INFINITY, f32::min);
        Self {
            axes,
            translation: world_from_local.w_axis.truncate(),
            scale,
            is_stretched: scale - smallest > STRETCH_TOLERANCE * scale,
        }
    }

    /// Where the mesh's own axes point in the world, scaled.
    pub(crate) fn axes(&self) -> [Vec3; 3] {
        self.axes
    }

    /// Where the mesh's origin is in the world.
    pub(crate) fn translation(&self) -> Vec3 {
        self.translation
    }

    /// The largest of the scales along the three axes.
    pub(crate) fn scale(&self) -> f32 {
        self.scale
    }

    /// Whether the mesh is scaled more along one axis than along another.
    /// The clusters of such a mesh are not judged on the way they face: the
    /// cone that says so only holds for a mesh that keeps its proportions.
    #[must_use]
    pub fn is_stretched(&self) -> bool {
        self.is_stretched
    }

    /// Takes a direction, or a position relative to the mesh's origin, from
    /// the mesh's own space to the axes of the world.
    fn in_world_axes(&self, local: Vec3) -> Vec3 {
        self.axes[0] * local.x + self.axes[1] * local.y + self.axes[2] * local.z
    }

    /// Takes a position from the mesh's own space to the axes of the world,
    /// relative to a camera at `camera_position`. The camera is subtracted
    /// first, so that precision holds far from the origin of the world.
    pub(crate) fn relative_to_camera(&self, camera_position: Vec3, local: Vec3) -> Vec3 {
        (self.translation - camera_position) + self.in_world_axes(local)
    }
}

/// What a camera sees and where it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewpoint {
    /// What the camera sees.
    pub frustum: Frustum,
    /// Where the camera is in the world.
    pub position: Vec3,
}

/// What becomes of a cluster in a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// It is drawn.
    Drawn,
    /// It is left out: it is wholly outside what the camera sees.
    OutOfView,
    /// It is left out: the camera sees all its triangles from behind.
    FacingAway,
}

impl Viewpoint {
    /// Whether a whole mesh placed in the world is outside what the camera
    /// sees, from a ball that contains the mesh in its own space.
    #[must_use]
    pub fn leaves_out(&self, placement: &Placement, bounds: Sphere) -> bool {
        self.frustum.is_out_of_view(
            placement.relative_to_camera(self.position, bounds.center),
            bounds.radius * placement.scale,
        )
    }

    /// What becomes of one cluster of a mesh placed in the world, whose
    /// material is drawn from both sides when `two_sided`: such a cluster
    /// is never left out for facing away.
    #[must_use]
    pub fn judge(&self, placement: &Placement, cluster: &Cluster, two_sided: bool) -> Verdict {
        let center = placement.relative_to_camera(self.position, cluster.bounds.center);
        if self
            .frustum
            .is_out_of_view(center, cluster.bounds.radius * placement.scale)
        {
            return Verdict::OutOfView;
        }
        let cone = NormalCone {
            apex: placement.relative_to_camera(self.position, cluster.cone.apex),
            axis: placement
                .in_world_axes(cluster.cone.axis)
                .normalize_or_zero(),
            cutoff: cluster.cone.cutoff,
        };
        if !placement.is_stretched && !two_sided && cone.faces_away_from(Vec3::ZERO) {
            return Verdict::FacingAway;
        }
        Verdict::Drawn
    }
}

/// Whether the camera, at the origin, sees a triangle placed relative to it
/// from behind: its corners turn clockwise seen from the camera, or it is
/// seen edge on. The mesh shader leaves such a triangle out unless its
/// material is drawn from both sides.
#[must_use]
pub fn triangle_faces_away([a, b, c]: [Vec3; 3]) -> bool {
    (b - a).cross(c - a).dot(a) >= 0.0
}

#[cfg(test)]
mod tests {
    use std::f32::consts::{PI, TAU};

    use coriolis_core::math::ViewAngles;
    use coriolis_core::random::SeededRandom;
    use coriolis_geometry::ClusteredMesh;
    use coriolis_samples::ObjectModel;

    use super::*;
    use crate::projection::{clip_from_view, view_from_camera_relative_world};

    /// Number of views each model is judged from.
    const VIEW_COUNT: usize = 60;

    /// How far from the origin of the world cameras and models are placed.
    const REACH: f32 = 25.0;

    /// The camera of the tests.
    const VERTICAL_FOV: f32 = 1.05;
    const ASPECT_RATIO: f32 = 16.0 / 9.0;
    const NEAR: f32 = 0.05;

    /// How steeply the cameras of the tests look up or down at most.
    const MAX_PITCH: f32 = 1.2;

    /// Margin, in metres, by which a triangle has to face the camera to
    /// count as seen from the front: below it, rounding decides.
    const FACING_MARGIN: f32 = 1e-3;

    struct View {
        viewpoint: Viewpoint,
        clip_from_camera_relative: Mat4,
    }

    fn signed(random: &mut SeededRandom) -> f32 {
        random.unit() * 2.0 - 1.0
    }

    fn point(random: &mut SeededRandom, reach: f32) -> Vec3 {
        Vec3::new(signed(random), signed(random), signed(random)) * reach
    }

    fn view(random: &mut SeededRandom) -> View {
        let angles = ViewAngles::new(signed(random) * PI, signed(random) * MAX_PITCH);
        let clip_from_camera_relative = clip_from_view(VERTICAL_FOV, ASPECT_RATIO, NEAR)
            * view_from_camera_relative_world(angles.forward());
        View {
            viewpoint: Viewpoint {
                frustum: Frustum::new(clip_from_camera_relative),
                position: point(random, REACH),
            },
            clip_from_camera_relative,
        }
    }

    /// Whether a position relative to the camera lands on the screen.
    fn is_on_screen(view: &View, position: Vec3) -> bool {
        let clip = view.clip_from_camera_relative * position.extend(1.0);
        clip.w > 0.0 && clip.x.abs() <= clip.w && clip.y.abs() <= clip.w && clip.z <= clip.w
    }

    /// The triangles of a cluster, relative to the camera.
    fn triangles(
        mesh: &ClusteredMesh,
        cluster: &Cluster,
        world_from_local: Mat4,
        camera: Vec3,
    ) -> Vec<[Vec3; 3]> {
        let place = |index: u32| usize::try_from(index).unwrap();
        let vertices =
            &mesh.cluster_vertices()[place(cluster.first_vertex)..][..place(cluster.vertex_count)];
        mesh.cluster_triangles()[place(cluster.first_triangle)..][..place(cluster.triangle_count)]
            .iter()
            .map(|triangle| {
                triangle.map(|corner| {
                    let vertex = mesh.vertices()[place(vertices[usize::from(corner)])];
                    world_from_local.transform_point3(Vec3::from_array(vertex.position)) - camera
                })
            })
            .collect()
    }

    /// Whether the camera, at the origin, sees the front of a triangle with
    /// one of its corners or its middle on the screen.
    fn is_seen(view: &View, [a, b, c]: [Vec3; 3]) -> bool {
        let faces_camera = (b - a).cross(c - a).normalize_or_zero().dot(-a) > FACING_MARGIN;
        let middle = (a + b + c) / 3.0;
        faces_camera
            && [a, b, c, middle]
                .into_iter()
                .any(|at| is_on_screen(view, at))
    }

    #[test]
    fn the_frustum_holds_what_lands_on_the_screen_and_nothing_behind_the_camera() {
        let mut random = SeededRandom::new(11);
        let (mut inside, mut outside) = (0, 0);
        for _ in 0..200 {
            let view = view(&mut random);
            for _ in 0..50 {
                let position = point(&mut random, REACH);
                let is_in_view = !view.viewpoint.frustum.is_out_of_view(position, 0.0);
                assert_eq!(is_in_view, is_on_screen(&view, position), "{position}");
                inside += usize::from(is_in_view);
                outside += usize::from(!is_in_view);
                // A ball reaches into view before its centre does.
                assert!(
                    is_in_view || !view.viewpoint.frustum.is_out_of_view(position, 3.0 * REACH)
                );
            }
        }
        assert!(inside > 500 && outside > 500, "{inside} {outside}");
    }

    #[test]
    fn no_cluster_with_a_visible_front_facing_triangle_is_culled() {
        let mut random = SeededRandom::new(7);
        let mut verdicts = [0_usize; 3];
        let mut left_out_whole = 0_usize;
        for model in ObjectModel::ALL {
            let mesh = ClusteredMesh::build(&model.mesh().unwrap()).unwrap();
            for _ in 0..VIEW_COUNT {
                let view = view(&mut random);
                // Half the models stand close to the camera, where they
                // straddle the edges of the screen.
                let reach = if random.unit() < 0.5 { REACH } else { 3.0 };
                let scale = 0.5 + 1.5 * random.unit();
                let world_from_local =
                    Mat4::from_translation(view.viewpoint.position + point(&mut random, reach))
                        * Mat4::from_rotation_z(random.unit() * TAU)
                        * Mat4::from_scale(Vec3::splat(scale));
                let placement = Placement::new(world_from_local);
                assert!(!placement.is_stretched());
                let is_left_out_whole = view.viewpoint.leaves_out(&placement, mesh.bounds());
                left_out_whole += usize::from(is_left_out_whole);
                for cluster in mesh.clusters() {
                    let verdict = view.viewpoint.judge(&placement, cluster, false);
                    verdicts[verdict as usize] += 1;
                    let triangles =
                        triangles(&mesh, cluster, world_from_local, view.viewpoint.position);
                    // A triangle seen from the front is never left out by
                    // the mesh shader.
                    assert!(
                        triangles.iter().all(|triangle| !is_seen(&view, *triangle)
                            || !triangle_faces_away(*triangle))
                    );
                    let is_seen = triangles
                        .into_iter()
                        .any(|triangle| is_seen(&view, triangle));
                    assert!(
                        !is_seen || (verdict == Verdict::Drawn && !is_left_out_whole),
                        "{model:?}: a cluster the camera sees is {verdict:?}"
                    );
                }
            }
        }
        // Each rule finds something to leave out, and not everything.
        assert!(verdicts.iter().all(|count| *count > 100), "{verdicts:?}");
        assert!(left_out_whole > 50, "{left_out_whole}");
    }

    #[test]
    fn a_stretched_mesh_is_not_judged_on_the_way_it_faces() {
        let mesh = ClusteredMesh::build(&ObjectModel::Barrel.mesh().unwrap()).unwrap();
        let stretched = Placement::new(Mat4::from_scale(Vec3::new(1.0, 1.0, 3.0)));
        let even = Placement::new(Mat4::from_scale(Vec3::splat(3.0)));
        assert!(stretched.is_stretched() && !even.is_stretched());
        assert!((stretched.scale() - 3.0).abs() < 1e-6);
        // A camera that looks at the barrel from beside it.
        let position = Vec3::new(0.0, -10.0, 1.0);
        let viewpoint = Viewpoint {
            frustum: Frustum::new(
                clip_from_view(VERTICAL_FOV, ASPECT_RATIO, NEAR)
                    * view_from_camera_relative_world(Vec3::Y),
            ),
            position,
        };
        let count = |placement: &Placement, verdict: Verdict| {
            mesh.clusters()
                .iter()
                .filter(|cluster| viewpoint.judge(placement, cluster, false) == verdict)
                .count()
        };
        assert!(count(&even, Verdict::FacingAway) > 0);
        assert_eq!(count(&stretched, Verdict::FacingAway), 0);
        assert_eq!(count(&stretched, Verdict::Drawn), mesh.clusters().len());
        // A material drawn from both sides is never judged on it either.
        let two_sided = mesh
            .clusters()
            .iter()
            .filter(|cluster| viewpoint.judge(&even, cluster, true) == Verdict::FacingAway)
            .count();
        assert_eq!(two_sided, 0);
    }

    #[test]
    fn a_triangle_faces_away_when_its_corners_turn_clockwise_seen_from_the_camera() {
        // Ahead of the camera along +Y, a triangle turning anticlockwise
        // seen from the camera, its normal towards the camera.
        let front = [
            Vec3::new(0.0, 5.0, 0.0),
            Vec3::new(1.0, 5.0, 0.0),
            Vec3::new(0.0, 5.0, 1.0),
        ];
        assert!((front[1] - front[0]).cross(front[2] - front[0]).y < 0.0);
        assert!(!triangle_faces_away(front));
        assert!(triangle_faces_away([front[0], front[2], front[1]]));
        // Seen edge on, it shows nothing.
        assert!(triangle_faces_away([
            Vec3::new(0.0, 5.0, 0.0),
            Vec3::new(0.0, 6.0, 0.0),
            Vec3::new(0.0, 5.0, 1.0),
        ]));
    }
}
