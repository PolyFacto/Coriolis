//! Triangle meshes held in main memory, before they reach the GPU.

use bytemuck::{Pod, Zeroable};

use crate::math::{Aabb, Vec2, Vec3, WORLD_UP};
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

/// Corners of a quad, as signs along its two texture axes, counter-clockwise.
const QUAD_CORNER_SIGNS: [(f32, f32); QUAD_VERTEX_COUNT] =
    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solid::Heading;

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
