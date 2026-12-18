//! Triangle meshes held in main memory, before they reach the GPU.

use bytemuck::{Pod, Zeroable};

use std::f32::consts::{FRAC_PI_2, TAU};

use crate::math::{Aabb, Mat4, Vec2, Vec3, WORLD_UP};
use crate::solid::{Solid, Wedge};

/// One corner of a triangle.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    /// Position in metres, in the mesh's own space.
    pub position: [f32; 3],
    /// Unit vector pointing out of the surface.
    pub normal: [f32; 3],
    /// Texture coordinates; one unit is one repetition of the texture.
    pub uv: [f32; 2],
}

/// Number of corners of a quad.
const QUAD_VERTEX_COUNT: usize = 4;

/// Number of corners of a triangle.
const TRIANGLE_CORNERS: usize = 3;

/// Corners of a quad, as signs along its two texture axes, counter-clockwise.
const QUAD_CORNER_SIGNS: [(f32, f32); QUAD_VERTEX_COUNT] =
    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];

/// Number of flat sides that approximate a round shape.
const ROUND_SIDES: u16 = 16;

/// Cosine of the angle between two neighbouring stretches of a turned
/// profile beyond which their meeting point is a sharp edge instead of a
/// smooth bend: 30 degrees.
const LATHE_CREASE_COSINE: f32 = 0.866_025_4;

/// Angle swept by the rounding of one edge of a rounded box, from the
/// middle of the edge to one of the two faces it joins.
const EDGE_HALF_SWEEP: f32 = std::f32::consts::FRAC_PI_4;

/// Number of bands between the rim of a dome and its pole.
const DOME_BANDS: u16 = 4;

/// One point of the line that a round shape is the revolution of.
struct ProfilePoint {
    /// Distance from the vertical axis.
    distance: f32,
    /// Height above the mesh's origin.
    height: f32,
    /// Unit vector pointing out of the surface, as its part away from the
    /// axis and its part upwards.
    normal: Vec2,
    /// Texture coordinate up the surface.
    v: f32,
}

/// Orientation of one flat face of a solid.
struct BoxFace {
    /// Direction the face looks in.
    normal: Vec3,
    /// Direction in which the texture's first coordinate grows.
    u_axis: Vec3,
    /// Direction in which the texture's second coordinate grows.
    v_axis: Vec3,
}

/// The six faces of a box. For each, `u_axis` cross `v_axis` is the normal,
/// which makes the corner order counter-clockwise seen from outside.
const BOX_FACES: [BoxFace; 6] = [
    BoxFace {
        normal: Vec3::X,
        u_axis: Vec3::Y,
        v_axis: Vec3::Z,
    },
    BoxFace {
        normal: Vec3::NEG_X,
        u_axis: Vec3::NEG_Y,
        v_axis: Vec3::Z,
    },
    BoxFace {
        normal: Vec3::Y,
        u_axis: Vec3::NEG_X,
        v_axis: Vec3::Z,
    },
    BoxFace {
        normal: Vec3::NEG_Y,
        u_axis: Vec3::X,
        v_axis: Vec3::Z,
    },
    BoxFace {
        normal: Vec3::Z,
        u_axis: Vec3::X,
        v_axis: Vec3::Y,
    },
    BoxFace {
        normal: Vec3::NEG_Z,
        u_axis: Vec3::X,
        v_axis: Vec3::NEG_Y,
    },
];

/// Indexed triangle list. Front faces are counter-clockwise.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mesh {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
}

impl Mesh {
    /// Corners of the mesh.
    #[must_use]
    pub fn vertices(&self) -> &[Vertex] {
        &self.vertices
    }

    /// Triangles, as triplets of indices into [`Mesh::vertices`].
    #[must_use]
    pub fn indices(&self) -> &[u32] {
        &self.indices
    }

    /// Whether the mesh has no triangle.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    /// Number of triangles.
    #[must_use]
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / TRIANGLE_CORNERS
    }

    /// Builds a mesh from its corners and its triangles, given as triplets
    /// of indices into the corners.
    ///
    /// # Errors
    ///
    /// Fails when the indices do not make whole triangles, when one names
    /// a corner the mesh does not have, or when there are more corners
    /// than an index can address.
    pub fn from_parts(vertices: Vec<Vertex>, indices: Vec<u32>) -> Result<Self, InvalidMesh> {
        let vertex_count = u32::try_from(vertices.len()).map_err(|_| InvalidMesh::TooLarge)?;
        if !indices.len().is_multiple_of(TRIANGLE_CORNERS) {
            return Err(InvalidMesh::PartialTriangle);
        }
        if indices.iter().any(|index| *index >= vertex_count) {
            return Err(InvalidMesh::UnknownVertex);
        }
        Ok(Self { vertices, indices })
    }

    /// Builds one mesh out of the faces of several solids, textured as
    /// [`Mesh::push_solid`] describes.
    ///
    /// # Errors
    ///
    /// Fails when the mesh would hold more vertices than an index can address.
    pub fn from_solids(solids: impl IntoIterator<Item = Solid>) -> Result<Self, MeshTooLarge> {
        let mut mesh = Self::default();
        for solid in solids {
            mesh.push_solid(solid)?;
        }
        Ok(mesh)
    }

    /// Adds a copy of another mesh, placed by `placement`, which may move,
    /// rotate and scale it evenly, but not stretch, skew or mirror it.
    ///
    /// # Errors
    ///
    /// Fails when the mesh would hold more vertices than an index can address.
    pub fn append(&mut self, other: &Self, placement: Mat4) -> Result<(), MeshTooLarge> {
        let first_index = u32::try_from(self.vertices.len()).map_err(|_| MeshTooLarge)?;
        u32::try_from(self.vertices.len() + other.vertices.len()).map_err(|_| MeshTooLarge)?;
        self.vertices.extend(other.vertices.iter().map(|vertex| {
            Vertex {
                position: placement
                    .transform_point3(Vec3::from_array(vertex.position))
                    .to_array(),
                normal: placement
                    .transform_vector3(Vec3::from_array(vertex.normal))
                    .normalize_or_zero()
                    .to_array(),
                uv: vertex.uv,
            }
        }));
        self.indices
            .extend(other.indices.iter().map(|index| first_index + index));
        Ok(())
    }

    /// Adds the faces of a solid.
    ///
    /// Texture coordinates are the vertex positions in metres projected on each
    /// face, so a texture that represents one metre keeps its real size and
    /// lines up from one solid to the next.
    ///
    /// # Errors
    ///
    /// Fails when the mesh would hold more vertices than an index can address.
    pub fn push_solid(&mut self, solid: Solid) -> Result<(), MeshTooLarge> {
        match solid {
            Solid::Box(aabb) => self.push_box(aabb),
            Solid::Wedge(wedge) => self.push_wedge(wedge),
        }
    }

    /// Adds the six faces of a box, textured as [`Mesh::push_solid`] describes.
    ///
    /// # Errors
    ///
    /// Fails when the mesh would hold more vertices than an index can address.
    pub fn push_box(&mut self, aabb: Aabb) -> Result<(), MeshTooLarge> {
        let center = aabb.center();
        let half_size = aabb.size() / 2.0;
        for face in &BOX_FACES {
            let face_center = center + face.normal * half_size.dot(face.normal.abs());
            let u_reach = half_size.dot(face.u_axis.abs());
            let v_reach = half_size.dot(face.v_axis.abs());
            let corners = QUAD_CORNER_SIGNS.map(|(u_sign, v_sign)| {
                face_center + face.u_axis * u_reach * u_sign + face.v_axis * v_reach * v_sign
            });
            self.push_face(&corners, face)?;
        }
        Ok(())
    }

    /// Adds the five faces of a ramp, textured as [`Mesh::push_solid`]
    /// describes.
    ///
    /// # Errors
    ///
    /// Fails when the mesh would hold more vertices than an index can address.
    pub fn push_wedge(&mut self, wedge: Wedge) -> Result<(), MeshTooLarge> {
        let [
            low_left,
            low_right,
            base_left,
            base_right,
            high_left,
            high_right,
        ] = wedge.corners();
        let up_slope = wedge.rise().direction();
        let left = WORLD_UP.cross(up_slope);
        let slope_normal = wedge.slope_normal();

        let slope = BoxFace {
            normal: slope_normal,
            u_axis: -left,
            v_axis: slope_normal.cross(-left),
        };
        self.push_face(&[low_left, low_right, high_right, high_left], &slope)?;
        let back = BoxFace {
            normal: up_slope,
            u_axis: left,
            v_axis: WORLD_UP,
        };
        self.push_face(&[base_right, base_left, high_left, high_right], &back)?;
        let bottom = BoxFace {
            normal: -WORLD_UP,
            u_axis: left,
            v_axis: up_slope,
        };
        self.push_face(&[low_right, low_left, base_left, base_right], &bottom)?;
        let left_side = BoxFace {
            normal: left,
            u_axis: -up_slope,
            v_axis: WORLD_UP,
        };
        self.push_face(&[base_left, low_left, high_left], &left_side)?;
        let right_side = BoxFace {
            normal: -left,
            u_axis: up_slope,
            v_axis: WORLD_UP,
        };
        self.push_face(&[low_right, base_right, high_right], &right_side)
    }

    /// Adds a box whose edges and corners are rounded with the given
    /// radius, each edge being cut in `2 * steps` facets. The radius must be
    /// positive and no larger than half the smallest side of the box.
    ///
    /// Texture coordinates are the vertex positions in metres projected on
    /// the face of the box each vertex comes from.
    ///
    /// # Errors
    ///
    /// Fails when the mesh would hold more vertices than an index can address.
    pub fn push_rounded_box(
        &mut self,
        aabb: Aabb,
        radius: f32,
        steps: u16,
    ) -> Result<(), MeshTooLarge> {
        let center = aabb.center();
        let half_size = aabb.size() / 2.0;
        let core_half_size = (half_size - Vec3::splat(radius)).max(Vec3::ZERO);
        // Where the lines of the grid of a face sit along one of its axes:
        // over the rounding on one side, then over the rounding on the other.
        let grid = |reach: f32| -> Vec<f32> {
            let offsets = (0..=steps).map(move |step| {
                let sweep = f32::from(step) / f32::from(steps.max(1)) * EDGE_HALF_SWEEP;
                radius * sweep.tan()
            });
            let core = (reach - radius).max(0.0);
            let low = offsets.clone().rev().map(move |offset| -core - offset);
            low.chain(offsets.map(move |offset| core + offset))
                .collect()
        };
        for face in &BOX_FACES {
            let first_index = u32::try_from(self.vertices.len()).map_err(|_| MeshTooLarge)?;
            let lift = face.normal * half_size.dot(face.normal.abs());
            let u_lines = grid(half_size.dot(face.u_axis.abs()));
            let v_lines = grid(half_size.dot(face.v_axis.abs()));
            for v in &v_lines {
                for u in &u_lines {
                    let on_box = lift + face.u_axis * *u + face.v_axis * *v;
                    let on_core = on_box.clamp(-core_half_size, core_half_size);
                    let normal = (on_box - on_core).normalize_or_zero();
                    let position = center + on_core + normal * radius;
                    self.vertices.push(Vertex {
                        position: position.to_array(),
                        normal: normal.to_array(),
                        uv: [position.dot(face.u_axis), position.dot(face.v_axis)],
                    });
                }
            }
            let line_count = u32::try_from(u_lines.len()).map_err(|_| MeshTooLarge)?;
            for row in 0..line_count.saturating_sub(1) {
                for column in 0..line_count.saturating_sub(1) {
                    let low = first_index + row * line_count + column;
                    let high = low + line_count;
                    self.indices
                        .extend([low, low + 1, high + 1, low, high + 1, high]);
                }
            }
        }
        Ok(())
    }

    /// Adds the surface swept by a line turning around the vertical axis
    /// through the mesh's origin, approximated by `sides` flat sides.
    ///
    /// `profile` gives the points of the line, each as its distance from
    /// the axis and its height. The outside of the surface is on the right
    /// of someone who follows the line with the axis standing up: a closed
    /// shape starts on the axis at its bottom, goes out, up, and back to
    /// the axis at its top. Where the line bends by less than 30 degrees
    /// the surface is smooth; a sharper bend is an edge.
    ///
    /// Texture coordinates are in metres around the widest part of the
    /// shape and along the line.
    ///
    /// # Errors
    ///
    /// Fails when the mesh would hold more vertices than an index can address.
    pub fn push_lathe(&mut self, profile: &[Vec2], sides: u16) -> Result<(), MeshTooLarge> {
        let normals: Vec<Vec2> = profile
            .windows(2)
            .map(|stretch| {
                let along = stretch[1] - stretch[0];
                Vec2::new(along.y, -along.x).normalize_or_zero()
            })
            .collect();
        let u_radius = profile.iter().map(|point| point.x).fold(0.0, f32::max);
        let mut smooth_run = Vec::new();
        let mut length = 0.0;
        let mut previous: Option<&Vec2> = None;
        for (index, point) in profile.iter().enumerate() {
            length += previous.map_or(0.0, |previous| point.distance(*previous));
            previous = Some(point);
            let at = |normal: Vec2| ProfilePoint {
                distance: point.x,
                height: point.y,
                normal,
                v: length,
            };
            let before = index.checked_sub(1).and_then(|before| normals.get(before));
            match (before, normals.get(index)) {
                (Some(before), Some(after)) if before.dot(*after) >= LATHE_CREASE_COSINE => {
                    smooth_run.push(at((*before + *after).normalize_or_zero()));
                }
                (Some(before), Some(after)) => {
                    smooth_run.push(at(*before));
                    self.push_revolved(&smooth_run, u_radius, sides)?;
                    smooth_run.clear();
                    smooth_run.push(at(*after));
                }
                (Some(normal), None) | (None, Some(normal)) => smooth_run.push(at(*normal)),
                (None, None) => {}
            }
        }
        self.push_revolved(&smooth_run, u_radius, sides)
    }

    /// Adds half a sphere, open underneath: its rim lies on the horizontal
    /// plane through the mesh's origin and its pole points up.
    ///
    /// Texture coordinates are in metres around the dome and up its side.
    ///
    /// # Errors
    ///
    /// Fails when the mesh would hold more vertices than an index can address.
    pub fn push_dome(&mut self, radius: f32) -> Result<(), MeshTooLarge> {
        let profile: Vec<ProfilePoint> = (0..=DOME_BANDS)
            .map(|band| {
                let latitude = f32::from(band) / f32::from(DOME_BANDS) * FRAC_PI_2;
                let (sin, cos) = latitude.sin_cos();
                ProfilePoint {
                    distance: radius * cos,
                    height: radius * sin,
                    normal: Vec2::new(cos, sin),
                    v: radius * latitude,
                }
            })
            .collect();
        self.push_revolved(&profile, radius, ROUND_SIDES)
    }

    /// Adds the side of an upright cylinder, open at both ends, from the
    /// horizontal plane through the mesh's origin up to `height`.
    ///
    /// Texture coordinates are in metres around the tube and up its side.
    ///
    /// # Errors
    ///
    /// Fails when the mesh would hold more vertices than an index can address.
    pub fn push_tube(&mut self, radius: f32, height: f32) -> Result<(), MeshTooLarge> {
        let profile = [0.0, height].map(|height| ProfilePoint {
            distance: radius,
            height,
            normal: Vec2::X,
            v: height,
        });
        self.push_revolved(&profile, radius, ROUND_SIDES)
    }

    /// Adds the surface swept by a line turning around the vertical axis,
    /// approximated by `sides` flat sides. `profile` gives the line as
    /// [`Mesh::push_lathe`] describes; `u_radius` is the radius at which
    /// texture coordinates are in metres around the axis.
    fn push_revolved(
        &mut self,
        profile: &[ProfilePoint],
        u_radius: f32,
        sides: u16,
    ) -> Result<(), MeshTooLarge> {
        let first_index = u32::try_from(self.vertices.len()).map_err(|_| MeshTooLarge)?;
        let ring_count = u32::try_from(profile.len()).map_err(|_| MeshTooLarge)?;
        for point in profile {
            for step in 0..=sides {
                let longitude = f32::from(step) / f32::from(sides.max(1)) * TAU;
                let outward = Vec3::new(longitude.cos(), longitude.sin(), 0.0);
                let position = outward * point.distance + WORLD_UP * point.height;
                let normal = outward * point.normal.x + WORLD_UP * point.normal.y;
                self.vertices.push(Vertex {
                    position: position.to_array(),
                    normal: normal.to_array(),
                    uv: [longitude * u_radius, point.v],
                });
            }
        }
        let ring_size = u32::from(sides) + 1;
        for ring in 0..ring_count.saturating_sub(1) {
            for step in 0..u32::from(sides) {
                let low = first_index + ring * ring_size + step;
                let high = low + ring_size;
                self.indices
                    .extend([low, low + 1, high + 1, low, high + 1, high]);
            }
        }
        Ok(())
    }

    /// Adds a flat convex face as a fan of triangles. `corners` go
    /// counter-clockwise seen from outside.
    fn push_face(&mut self, corners: &[Vec3], face: &BoxFace) -> Result<(), MeshTooLarge> {
        let first_index = u32::try_from(self.vertices.len()).map_err(|_| MeshTooLarge)?;
        let corner_count = u32::try_from(corners.len()).map_err(|_| MeshTooLarge)?;
        for position in corners {
            let uv = Vec2::new(position.dot(face.u_axis), position.dot(face.v_axis));
            self.vertices.push(Vertex {
                position: position.to_array(),
                normal: face.normal.to_array(),
                uv: uv.to_array(),
            });
        }
        for corner in 1..corner_count.saturating_sub(1) {
            self.indices
                .extend([first_index, first_index + corner, first_index + corner + 1]);
        }
        Ok(())
    }
}

/// A mesh grew past the number of vertices a 32-bit index can address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("mesh holds more vertices than a 32-bit index can address")]
pub struct MeshTooLarge;

/// Reason corners and indices do not make a mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidMesh {
    /// There are more corners than a 32-bit index can address.
    #[error("the mesh holds more vertices than a 32-bit index can address")]
    TooLarge,
    /// The number of indices is not a multiple of three.
    #[error("the indices of the mesh do not make whole triangles")]
    PartialTriangle,
    /// An index names a corner the mesh does not have.
    #[error("a triangle of the mesh names a vertex the mesh does not have")]
    UnknownVertex,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solid::Heading;

    #[test]
    fn a_mesh_is_built_from_parts_only_when_they_fit_together() {
        let corner = Vertex {
            position: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            uv: [0.0; 2],
        };
        let mesh = Mesh::from_parts(vec![corner; 3], vec![0, 1, 2]).unwrap();
        assert_eq!(mesh.triangle_count(), 1);
        assert_eq!(
            Mesh::from_parts(vec![corner; 3], vec![0, 1]),
            Err(InvalidMesh::PartialTriangle)
        );
        assert_eq!(
            Mesh::from_parts(vec![corner; 3], vec![0, 1, 3]),
            Err(InvalidMesh::UnknownVertex)
        );
    }

    const TOLERANCE: f32 = 1e-6;
    const BOX_VERTEX_COUNT: usize = 24;
    const BOX_INDEX_COUNT: usize = 36;

    fn sample_box() -> Aabb {
        Aabb::from_corners(Vec3::new(1.0, 2.0, 3.0), Vec3::new(2.0, 4.0, 6.0))
    }

    fn sample_mesh() -> Mesh {
        let mut mesh = Mesh::default();
        mesh.push_box(sample_box()).unwrap();
        mesh
    }

    fn corner(mesh: &Mesh, index: u32) -> &Vertex {
        &mesh.vertices()[usize::try_from(index).unwrap()]
    }

    #[test]
    fn a_new_mesh_is_empty() {
        assert!(Mesh::default().is_empty());
    }

    #[test]
    fn a_box_has_four_vertices_and_two_triangles_per_face() {
        let mesh = sample_mesh();
        assert_eq!(mesh.vertices().len(), BOX_VERTEX_COUNT);
        assert_eq!(mesh.indices().len(), BOX_INDEX_COUNT);
        assert!(!mesh.is_empty());
    }

    #[test]
    fn box_vertices_lie_on_the_box_surface() {
        let aabb = sample_box();
        for vertex in sample_mesh().vertices() {
            let position = Vec3::from_array(vertex.position);
            let normal = Vec3::from_array(vertex.normal);
            assert!(position.cmpge(aabb.min()).all() && position.cmple(aabb.max()).all());
            let outward = (position - aabb.center()).dot(normal);
            assert!((outward - aabb.size().dot(normal.abs()) / 2.0).abs() < TOLERANCE);
        }
    }

    #[test]
    fn box_triangles_wind_counter_clockwise_seen_from_outside() {
        let mesh = sample_mesh();
        for triangle in mesh.indices().chunks_exact(3) {
            let [a, b, c] =
                [triangle[0], triangle[1], triangle[2]].map(|index| corner(&mesh, index));
            let [pa, pb, pc] = [a, b, c].map(|vertex| Vec3::from_array(vertex.position));
            let winding = (pb - pa).cross(pc - pa);
            assert!(winding.dot(Vec3::from_array(a.normal)) > 0.0);
        }
    }

    #[test]
    fn box_texture_coordinates_are_in_metres() {
        let mesh = sample_mesh();
        for triangle in mesh.indices().chunks_exact(3) {
            let [a, b] = [triangle[0], triangle[1]].map(|index| corner(&mesh, index));
            let world_distance =
                Vec3::from_array(a.position).distance(Vec3::from_array(b.position));
            let texture_distance = Vec2::from_array(a.uv).distance(Vec2::from_array(b.uv));
            assert!((world_distance - texture_distance).abs() < TOLERANCE);
        }
    }

    #[test]
    fn a_wedge_has_five_faces_wound_counter_clockwise_with_metric_textures() {
        const WEDGE_VERTEX_COUNT: usize = 3 * 4 + 2 * 3;
        const WEDGE_INDEX_COUNT: usize = 3 * 6 + 2 * 3;
        for rise in [Heading::East, Heading::West, Heading::North, Heading::South] {
            let mut mesh = Mesh::default();
            mesh.push_solid(Solid::Wedge(Wedge::new(sample_box(), rise)))
                .unwrap();
            assert_eq!(mesh.vertices().len(), WEDGE_VERTEX_COUNT);
            assert_eq!(mesh.indices().len(), WEDGE_INDEX_COUNT);
            for triangle in mesh.indices().chunks_exact(3) {
                let [a, b, c] =
                    [triangle[0], triangle[1], triangle[2]].map(|index| corner(&mesh, index));
                let [pa, pb, pc] = [a, b, c].map(|vertex| Vec3::from_array(vertex.position));
                let normal = Vec3::from_array(a.normal);
                assert!((normal.length() - 1.0).abs() < TOLERANCE);
                assert!((pb - pa).cross(pc - pa).dot(normal) > 0.0, "{rise:?}");
                assert!((pa - sample_box().center()).dot(normal) > -TOLERANCE);
                let texture_distance = Vec2::from_array(a.uv).distance(Vec2::from_array(b.uv));
                assert!((pa.distance(pb) - texture_distance).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn a_dome_is_half_a_sphere_above_the_origin() {
        const RADIUS: f32 = 0.3;
        let mut mesh = sample_mesh();
        mesh.push_dome(RADIUS).unwrap();
        let dome = &mesh.vertices()[BOX_VERTEX_COUNT..];
        let heights = dome.iter().map(|vertex| vertex.position[2]);
        assert!(heights.clone().fold(f32::INFINITY, f32::min).abs() < 1e-6);
        assert!((heights.fold(f32::NEG_INFINITY, f32::max) - RADIUS).abs() < 1e-6);
        for vertex in dome {
            let position = Vec3::from_array(vertex.position);
            assert!((position.length() - RADIUS).abs() < 1e-6);
            assert!((position / RADIUS).abs_diff_eq(Vec3::from_array(vertex.normal), 1e-5));
        }
        assert!(
            mesh.indices()[BOX_INDEX_COUNT..]
                .iter()
                .all(|index| usize::try_from(*index).unwrap() >= BOX_VERTEX_COUNT)
        );
    }

    #[test]
    fn a_tube_is_the_side_of_a_cylinder_standing_on_the_origin() {
        const RADIUS: f32 = 0.3;
        const HEIGHT: f32 = 1.2;
        let mut mesh = Mesh::default();
        mesh.push_tube(RADIUS, HEIGHT).unwrap();
        for vertex in mesh.vertices() {
            let position = Vec3::from_array(vertex.position);
            let normal = Vec3::from_array(vertex.normal);
            assert!((position.truncate().length() - RADIUS).abs() < 1e-6);
            assert!(position.z.abs() < 1e-6 || (position.z - HEIGHT).abs() < 1e-6);
            assert!(normal.z.abs() < 1e-6 && (normal.length() - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn round_shapes_wind_counter_clockwise_seen_from_outside() {
        let mut mesh = Mesh::default();
        mesh.push_dome(0.5).unwrap();
        mesh.push_tube(0.5, 2.0).unwrap();
        assert_wound_outwards(&mesh);
    }

    /// Asserts that every triangle with an area faces the way the normals
    /// of its corners point. Where a round shape closes on its axis, a band
    /// ends in triangles with no area.
    fn assert_wound_outwards(mesh: &Mesh) {
        for triangle in mesh.indices().chunks_exact(3) {
            let [a, b, c] =
                [triangle[0], triangle[1], triangle[2]].map(|index| corner(mesh, index));
            let [pa, pb, pc] = [a, b, c].map(|vertex| Vec3::from_array(vertex.position));
            let winding = (pb - pa).cross(pc - pa);
            if winding.length() > 1e-7 {
                let outward = [a, b, c]
                    .map(|vertex| Vec3::from_array(vertex.normal))
                    .iter()
                    .sum::<Vec3>();
                assert!(winding.dot(outward) > 0.0, "{pa} {pb} {pc}");
            }
        }
    }

    #[test]
    fn a_rounded_box_stays_inside_its_box_and_touches_each_face() {
        const RADIUS: f32 = 0.2;
        const STEPS: u16 = 3;
        let aabb = sample_box();
        let mut mesh = Mesh::default();
        mesh.push_rounded_box(aabb, RADIUS, STEPS).unwrap();
        let lines = 2 * (usize::from(STEPS) + 1);
        assert_eq!(mesh.vertices().len(), 6 * lines * lines);
        assert_eq!(mesh.triangle_count(), 6 * 2 * (lines - 1) * (lines - 1));
        let mut reached_min = Vec3::splat(f32::INFINITY);
        let mut reached_max = Vec3::splat(f32::NEG_INFINITY);
        for vertex in mesh.vertices() {
            let position = Vec3::from_array(vertex.position);
            let normal = Vec3::from_array(vertex.normal);
            assert!((normal.length() - 1.0).abs() < 1e-5);
            assert!(position.cmpge(aabb.min() - 1e-5).all());
            assert!(position.cmple(aabb.max() + 1e-5).all());
            // Every point is one radius away from the box shrunk by it.
            let core = Aabb::from_corners(aabb.min() + RADIUS, aabb.max() - RADIUS);
            let on_core = position.clamp(core.min(), core.max());
            assert!((position.distance(on_core) - RADIUS).abs() < 1e-5);
            reached_min = reached_min.min(position);
            reached_max = reached_max.max(position);
        }
        assert!(reached_min.abs_diff_eq(aabb.min(), 1e-5));
        assert!(reached_max.abs_diff_eq(aabb.max(), 1e-5));
        assert_wound_outwards(&mesh);
    }

    #[test]
    fn a_lathe_turns_a_line_into_a_closed_shape_with_sharp_and_smooth_bends() {
        const SIDES: u16 = 12;
        // A can: flat bottom, straight side, flat top. Its two rims are
        // sharp, so each of its three stretches has its own two rings.
        let can = [
            Vec2::new(0.0, 0.0),
            Vec2::new(0.5, 0.0),
            Vec2::new(0.5, 1.0),
            Vec2::new(0.0, 1.0),
        ];
        let mut mesh = Mesh::default();
        mesh.push_lathe(&can, SIDES).unwrap();
        let ring = usize::from(SIDES) + 1;
        assert_eq!(mesh.vertices().len(), 3 * 2 * ring);
        assert_eq!(mesh.triangle_count(), 3 * 2 * usize::from(SIDES));
        assert_wound_outwards(&mesh);
        for vertex in mesh.vertices() {
            let normal = Vec3::from_array(vertex.normal);
            let is_axis_aligned = normal.z.abs() > 1.0 - 1e-5 || normal.z.abs() < 1e-5;
            assert!(is_axis_aligned, "{normal}");
        }

        // A gentle bend is smooth: its middle ring is shared.
        let bend = [
            Vec2::new(0.5, 0.0),
            Vec2::new(0.5, 1.0),
            Vec2::new(0.45, 2.0),
        ];
        let mut mesh = Mesh::default();
        mesh.push_lathe(&bend, SIDES).unwrap();
        assert_eq!(mesh.vertices().len(), 3 * ring);
        assert_wound_outwards(&mesh);
    }

    #[test]
    fn a_mesh_is_built_from_solids_and_appended_where_asked() {
        let solids = [
            Solid::Box(sample_box()),
            Solid::Wedge(Wedge::new(sample_box(), Heading::East)),
        ];
        let mesh = Mesh::from_solids(solids).unwrap();
        assert_eq!(mesh.triangle_count(), 12 + 8);

        let mut placed = sample_mesh();
        let turn =
            Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0)) * Mat4::from_rotation_z(FRAC_PI_2);
        placed.append(&sample_mesh(), turn).unwrap();
        assert_eq!(placed.vertices().len(), 2 * BOX_VERTEX_COUNT);
        let copy = &placed.vertices()[BOX_VERTEX_COUNT..];
        for (vertex, original) in copy.iter().zip(sample_mesh().vertices()) {
            let [x, y, z] = original.position;
            let expected = Vec3::new(10.0 - y, x, z);
            assert!(Vec3::from_array(vertex.position).abs_diff_eq(expected, 1e-5));
            let [nx, ny, nz] = original.normal;
            let expected = Vec3::new(-ny, nx, nz);
            assert!(Vec3::from_array(vertex.normal).abs_diff_eq(expected, 1e-5));
        }
        assert_wound_outwards(&placed);
    }

    #[test]
    fn boxes_are_appended_after_one_another() {
        let mut mesh = sample_mesh();
        mesh.push_box(sample_box()).unwrap();
        assert_eq!(mesh.vertices().len(), 2 * BOX_VERTEX_COUNT);
        assert_eq!(
            usize::try_from(*mesh.indices().iter().max().unwrap()).unwrap(),
            2 * BOX_VERTEX_COUNT - 1
        );
    }
}
