//! Triangle meshes held in main memory, before they reach the GPU.

use bytemuck::{Pod, Zeroable};

use crate::math::{Aabb, Vec2, Vec3};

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

/// Number of corners of a box face.
const QUAD_VERTEX_COUNT: usize = 4;

/// The two triangles of a quad, counter-clockwise seen from outside.
const QUAD_TRIANGLES: [u32; 6] = [0, 1, 2, 0, 2, 3];

/// Corners of a quad, as signs along its two texture axes, counter-clockwise.
const QUAD_CORNER_SIGNS: [(f32, f32); QUAD_VERTEX_COUNT] =
    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];

/// Orientation of one face of an axis-aligned box.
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

    /// Adds the six faces of a box.
    ///
    /// Texture coordinates are the vertex positions in metres projected on each
    /// face, so a texture that represents one metre keeps its real size and
    /// lines up from one box to the next.
    ///
    /// # Errors
    ///
    /// Fails when the mesh would hold more vertices than an index can address.
    pub fn push_box(&mut self, aabb: Aabb) -> Result<(), MeshTooLarge> {
        let center = aabb.center();
        let half_size = aabb.size() / 2.0;
        for face in &BOX_FACES {
            let first_index = u32::try_from(self.vertices.len()).map_err(|_| MeshTooLarge)?;
            let face_center = center + face.normal * half_size.dot(face.normal.abs());
            let u_reach = face.u_axis * half_size.dot(face.u_axis.abs());
            let v_reach = face.v_axis * half_size.dot(face.v_axis.abs());
            for (u_sign, v_sign) in QUAD_CORNER_SIGNS {
                let position = face_center + u_reach * u_sign + v_reach * v_sign;
                let uv = Vec2::new(position.dot(face.u_axis), position.dot(face.v_axis));
                self.vertices.push(Vertex {
                    position: position.to_array(),
                    normal: face.normal.to_array(),
                    uv: uv.to_array(),
                });
            }
            self.indices
                .extend(QUAD_TRIANGLES.iter().map(|corner| first_index + corner));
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
