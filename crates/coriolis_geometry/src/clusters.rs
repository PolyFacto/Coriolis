//! Cutting a mesh into clusters of triangles.

use std::mem::{offset_of, size_of};

use coriolis_core::math::Vec3;
use coriolis_core::mesh::{Mesh, Vertex};
use meshopt::{VertexDataAdapter, build_meshlets, compute_meshlet_bounds, typed_to_bytes};

/// Most vertices a cluster holds. With [`MAX_CLUSTER_TRIANGLES`], the size
/// the makers of graphics cards advise for mesh shaders.
pub const MAX_CLUSTER_VERTICES: usize = 64;

/// Most triangles a cluster holds.
pub const MAX_CLUSTER_TRIANGLES: usize = 124;

/// How much the cutting favours clusters whose triangles face the same way,
/// which are the ones that can be left out when seen from behind, over
/// compact ones: between 0, compact only, and 1.
const CONE_WEIGHT: f32 = 0.5;

/// Number of corners of a triangle.
const TRIANGLE_CORNERS: usize = 3;

/// Reason a mesh could not be cut into clusters.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GeometryError {
    /// The mesh has no triangle.
    #[error("a mesh with no triangle cannot be cut into clusters")]
    EmptyMesh,
    /// A triangle of the mesh names a vertex the mesh does not have.
    #[error("a triangle of the mesh names a vertex the mesh does not have")]
    UnknownVertex,
    /// The clustering library refused the mesh.
    #[error("the mesh could not be cut into clusters: {0}")]
    Clustering(String),
    /// The parts of a stored mesh do not fit together.
    #[error("the stored mesh is damaged: {0}")]
    Stored(&'static str),
}

/// A ball that contains a piece of geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sphere {
    /// Its centre, in the mesh's own space, in metres.
    pub center: Vec3,
    /// Its radius, in metres.
    pub radius: f32,
}

/// The directions from which every triangle of a cluster is seen from
/// behind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NormalCone {
    /// The tip of the cone, in the mesh's own space, in metres.
    pub apex: Vec3,
    /// Unit vector along the cone. Zero when the triangles of the cluster
    /// face too many ways for any viewpoint to see them all from behind.
    pub axis: Vec3,
    /// Cosine of the angle of the cone: a viewpoint sees the whole cluster
    /// from behind when the direction from it to the apex makes a smaller
    /// angle than this with the axis.
    pub cutoff: f32,
}

impl NormalCone {
    /// Whether every triangle of the cluster is seen from behind from
    /// `viewpoint`, given in the same space as the cone. A cluster that
    /// faces away can be left out: drawing skips the back of triangles.
    #[must_use]
    pub fn faces_away_from(&self, viewpoint: Vec3) -> bool {
        let to_apex = self.apex - viewpoint;
        to_apex.dot(self.axis) >= self.cutoff * to_apex.length()
    }
}

/// A group of neighbouring triangles of a mesh, drawn or left out together.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cluster {
    /// Where its vertices start in [`ClusteredMesh::cluster_vertices`].
    pub first_vertex: u32,
    /// Number of vertices, at most [`MAX_CLUSTER_VERTICES`].
    pub vertex_count: u32,
    /// Where its triangles start in [`ClusteredMesh::cluster_triangles`].
    pub first_triangle: u32,
    /// Number of triangles, at most [`MAX_CLUSTER_TRIANGLES`].
    pub triangle_count: u32,
    /// A ball that contains its triangles.
    pub bounds: Sphere,
    /// The directions from which it is seen from behind.
    pub cone: NormalCone,
}

/// What a [`ClusteredMesh`] is made of, to store it and to put it back
/// together with [`ClusteredMesh::from_parts`].
#[derive(Debug, Clone, PartialEq)]
pub struct ClusteredMeshParts {
    /// See [`ClusteredMesh::vertices`].
    pub vertices: Vec<Vertex>,
    /// See [`ClusteredMesh::cluster_vertices`].
    pub cluster_vertices: Vec<u32>,
    /// See [`ClusteredMesh::cluster_triangles`].
    pub cluster_triangles: Vec<[u8; TRIANGLE_CORNERS]>,
    /// See [`ClusteredMesh::clusters`].
    pub clusters: Vec<Cluster>,
    /// See [`ClusteredMesh::bounds`].
    pub bounds: Sphere,
}

/// A mesh cut into clusters. Every triangle of the mesh is in exactly one
/// cluster.
#[derive(Debug, Clone, PartialEq)]
pub struct ClusteredMesh {
    vertices: Vec<Vertex>,
    cluster_vertices: Vec<u32>,
    cluster_triangles: Vec<[u8; TRIANGLE_CORNERS]>,
    clusters: Vec<Cluster>,
    bounds: Sphere,
}

impl ClusteredMesh {
    /// Cuts `mesh` into clusters.
    ///
    /// # Errors
    ///
    /// Fails when the mesh has no triangle, or when one of its triangles
    /// names a vertex it does not have.
    pub fn build(mesh: &Mesh) -> Result<Self, GeometryError> {
        if mesh.is_empty() {
            return Err(GeometryError::EmptyMesh);
        }
        let vertex_count = mesh.vertices().len();
        if mesh
            .indices()
            .iter()
            .any(|index| as_usize(*index) >= vertex_count)
        {
            return Err(GeometryError::UnknownVertex);
        }
        let adapter = VertexDataAdapter::new(
            typed_to_bytes(mesh.vertices()),
            size_of::<Vertex>(),
            offset_of!(Vertex, position),
        )
        .map_err(|error| GeometryError::Clustering(error.to_string()))?;
        let cut = build_meshlets(
            mesh.indices(),
            &adapter,
            MAX_CLUSTER_VERTICES,
            MAX_CLUSTER_TRIANGLES,
            CONE_WEIGHT,
        );

        let mut clustered = Self {
            vertices: mesh.vertices().to_vec(),
            cluster_vertices: Vec::with_capacity(cut.vertices.len()),
            cluster_triangles: Vec::with_capacity(mesh.triangle_count()),
            clusters: Vec::with_capacity(cut.len()),
            bounds: bounds_of(mesh.vertices()),
        };
        for piece in cut.iter() {
            let found = compute_meshlet_bounds(piece, &adapter);
            let (triangles, _) = piece.triangles.as_chunks::<TRIANGLE_CORNERS>();
            clustered.clusters.push(Cluster {
                first_vertex: as_u32(clustered.cluster_vertices.len())?,
                vertex_count: as_u32(piece.vertices.len())?,
                first_triangle: as_u32(clustered.cluster_triangles.len())?,
                triangle_count: as_u32(triangles.len())?,
                bounds: Sphere {
                    center: Vec3::from_array(found.center),
                    radius: found.radius,
                },
                cone: NormalCone {
                    apex: Vec3::from_array(found.cone_apex),
                    axis: Vec3::from_array(found.cone_axis),
                    cutoff: found.cone_cutoff,
                },
            });
            clustered.cluster_vertices.extend_from_slice(piece.vertices);
            clustered.cluster_triangles.extend_from_slice(triangles);
        }
        Ok(clustered)
    }

    /// Puts back together a mesh that was cut into clusters earlier and
    /// stored, checking that the parts still fit together: stored data is
    /// never trusted.
    ///
    /// # Errors
    ///
    /// Fails when there is no cluster, when a cluster is larger than
    /// clusters are cut, or when a cluster, a vertex of a cluster or a
    /// corner of a triangle names something the mesh does not have.
    pub fn from_parts(parts: ClusteredMeshParts) -> Result<Self, GeometryError> {
        let ClusteredMeshParts {
            vertices,
            cluster_vertices,
            cluster_triangles,
            clusters,
            bounds,
        } = parts;
        if clusters.is_empty() {
            return Err(GeometryError::EmptyMesh);
        }
        if cluster_vertices
            .iter()
            .any(|vertex| as_usize(*vertex) >= vertices.len())
        {
            return Err(GeometryError::UnknownVertex);
        }
        for cluster in &clusters {
            let (vertex_count, triangle_count) = (
                as_usize(cluster.vertex_count),
                as_usize(cluster.triangle_count),
            );
            if vertex_count > MAX_CLUSTER_VERTICES || triangle_count > MAX_CLUSTER_TRIANGLES {
                return Err(GeometryError::Stored("a cluster is too large"));
            }
            let vertices_fit = as_usize(cluster.first_vertex)
                .checked_add(vertex_count)
                .is_some_and(|end| end <= cluster_vertices.len());
            let triangles = as_usize(cluster.first_triangle)
                .checked_add(triangle_count)
                .and_then(|end| cluster_triangles.get(as_usize(cluster.first_triangle)..end));
            let Some(triangles) = triangles.filter(|_| vertices_fit) else {
                return Err(GeometryError::Stored(
                    "a cluster names vertices or triangles the mesh does not have",
                ));
            };
            if triangles
                .iter()
                .flatten()
                .any(|corner| usize::from(*corner) >= vertex_count)
            {
                return Err(GeometryError::UnknownVertex);
            }
        }
        Ok(Self {
            vertices,
            cluster_vertices,
            cluster_triangles,
            clusters,
            bounds,
        })
    }

    /// The vertices of the mesh.
    #[must_use]
    pub fn vertices(&self) -> &[Vertex] {
        &self.vertices
    }

    /// The vertices of each cluster, one cluster after the other, as indices
    /// into [`ClusteredMesh::vertices`].
    #[must_use]
    pub fn cluster_vertices(&self) -> &[u32] {
        &self.cluster_vertices
    }

    /// The triangles of each cluster, one cluster after the other. Each
    /// corner is the rank of a vertex among the vertices of its cluster.
    #[must_use]
    pub fn cluster_triangles(&self) -> &[[u8; TRIANGLE_CORNERS]] {
        &self.cluster_triangles
    }

    /// The clusters.
    #[must_use]
    pub fn clusters(&self) -> &[Cluster] {
        &self.clusters
    }

    /// A ball that contains the whole mesh.
    #[must_use]
    pub fn bounds(&self) -> Sphere {
        self.bounds
    }

    /// What the mesh is made of, to store it.
    #[must_use]
    pub fn into_parts(self) -> ClusteredMeshParts {
        ClusteredMeshParts {
            vertices: self.vertices,
            cluster_vertices: self.cluster_vertices,
            cluster_triangles: self.cluster_triangles,
            clusters: self.clusters,
            bounds: self.bounds,
        }
    }

    /// Number of triangles of the mesh.
    #[must_use]
    pub fn triangle_count(&self) -> usize {
        self.cluster_triangles.len()
    }
}

/// The lowest and the highest corner of the box around every vertex.
fn extent_of(vertices: &[Vertex]) -> (Vec3, Vec3) {
    let positions = vertices
        .iter()
        .map(|vertex| Vec3::from_array(vertex.position));
    positions.fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(low, high), position| (low.min(position), high.max(position)),
    )
}

/// The size of the box around every vertex, along each axis; zero without
/// a vertex.
pub(crate) fn size_of_vertices(vertices: &[Vertex]) -> Vec3 {
    let (low, high) = extent_of(vertices);
    (high - low).max(Vec3::ZERO)
}

/// A ball around every vertex: centred in the middle of their extent.
pub(crate) fn bounds_of(vertices: &[Vertex]) -> Sphere {
    let positions = || {
        vertices
            .iter()
            .map(|vertex| Vec3::from_array(vertex.position))
    };
    let (low, high) = extent_of(vertices);
    let center = (low + high) / 2.0;
    Sphere {
        center,
        radius: positions()
            .map(|position| position.distance(center))
            .fold(0.0, f32::max),
    }
}

/// An index of the mesh as a position in a slice.
fn as_usize(index: u32) -> usize {
    // A 32-bit index always fits the address size of the platforms the
    // engine targets.
    index as usize
}

/// A count of the clustered mesh as the 32 bits the renderer addresses it
/// with.
fn as_u32(count: usize) -> Result<u32, GeometryError> {
    u32::try_from(count)
        .map_err(|_| GeometryError::Clustering("the mesh holds too many clusters".to_owned()))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use coriolis_core::math::Aabb;
    use coriolis_core::random::SeededRandom;
    use coriolis_samples::ObjectModel;

    use super::*;

    /// Slack on distances, in metres, for the rounding of 32-bit floats.
    const TOLERANCE: f32 = 1e-4;

    /// Number of viewpoints each cone is tried from.
    const VIEWPOINT_COUNT: usize = 200;

    /// How far around a model viewpoints are drawn, in metres.
    const VIEWPOINT_REACH: f32 = 20.0;

    fn models() -> impl Iterator<Item = (ObjectModel, Mesh, ClusteredMesh)> {
        ObjectModel::ALL.into_iter().map(|model| {
            let mesh = model.mesh().unwrap();
            let clustered = ClusteredMesh::build(&mesh).unwrap();
            (model, mesh, clustered)
        })
    }

    /// The corners of the triangles of a cluster, in the mesh's own space.
    fn triangles_of(clustered: &ClusteredMesh, cluster: &Cluster) -> Vec<[Vec3; 3]> {
        let vertices = &clustered.cluster_vertices()[as_usize(cluster.first_vertex)..]
            [..as_usize(cluster.vertex_count)];
        clustered.cluster_triangles()[as_usize(cluster.first_triangle)..]
            [..as_usize(cluster.triangle_count)]
            .iter()
            .map(|triangle| {
                triangle.map(|corner| {
                    let vertex = vertices[usize::from(corner)];
                    Vec3::from_array(clustered.vertices()[as_usize(vertex)].position)
                })
            })
            .collect()
    }

    /// A triangle as something two meshes can be compared by: the bits of
    /// its corners, starting from the smallest so that a rotation of the
    /// corners is the same triangle.
    fn key(corners: [Vec3; 3]) -> [[u32; 3]; 3] {
        let bits = corners.map(|corner| corner.to_array().map(f32::to_bits));
        let first = (0..3).min_by_key(|start| bits[*start]).unwrap();
        [bits[first], bits[(first + 1) % 3], bits[(first + 2) % 3]]
    }

    #[test]
    fn every_triangle_of_a_mesh_is_in_exactly_one_cluster() {
        for (model, mesh, clustered) in models() {
            let mut expected: HashMap<_, usize> = HashMap::new();
            for triangle in mesh.indices().chunks_exact(3) {
                let corners = [triangle[0], triangle[1], triangle[2]]
                    .map(|index| Vec3::from_array(mesh.vertices()[as_usize(index)].position));
                *expected.entry(key(corners)).or_default() += 1;
            }
            let mut found: HashMap<_, usize> = HashMap::new();
            for cluster in clustered.clusters() {
                for corners in triangles_of(&clustered, cluster) {
                    *found.entry(key(corners)).or_default() += 1;
                }
            }
            assert_eq!(found, expected, "{model:?}");
            assert_eq!(clustered.triangle_count(), mesh.triangle_count());
        }
    }

    #[test]
    fn no_cluster_exceeds_the_size_limits_and_clusters_follow_one_another() {
        for (model, _, clustered) in models() {
            let (mut next_vertex, mut next_triangle) = (0, 0);
            for cluster in clustered.clusters() {
                assert!(cluster.vertex_count > 0 && cluster.triangle_count > 0);
                assert!(
                    as_usize(cluster.vertex_count) <= MAX_CLUSTER_VERTICES,
                    "{model:?}"
                );
                assert!(
                    as_usize(cluster.triangle_count) <= MAX_CLUSTER_TRIANGLES,
                    "{model:?}"
                );
                assert_eq!(cluster.first_vertex, next_vertex);
                assert_eq!(cluster.first_triangle, next_triangle);
                next_vertex += cluster.vertex_count;
                next_triangle += cluster.triangle_count;
            }
            assert_eq!(as_usize(next_vertex), clustered.cluster_vertices().len());
            assert_eq!(as_usize(next_triangle), clustered.cluster_triangles().len());
            // A model of a few thousand triangles is cut into many clusters.
            assert!(clustered.clusters().len() > 10, "{model:?}");
        }
    }

    #[test]
    fn each_bounding_sphere_contains_its_triangles() {
        for (model, _, clustered) in models() {
            let whole = clustered.bounds();
            for cluster in clustered.clusters() {
                for corner in triangles_of(&clustered, cluster).into_iter().flatten() {
                    let Sphere { center, radius } = cluster.bounds;
                    assert!(corner.distance(center) <= radius + TOLERANCE, "{model:?}");
                    assert!(
                        corner.distance(whole.center) <= whole.radius + TOLERANCE,
                        "{model:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn each_cone_holds_for_every_triangle_of_its_cluster() {
        let mut random = SeededRandom::new(5);
        let mut faced_away = 0_usize;
        for (model, _, clustered) in models() {
            let center = clustered.bounds().center;
            for cluster in clustered.clusters() {
                let triangles = triangles_of(&clustered, cluster);
                for _ in 0..VIEWPOINT_COUNT {
                    let offset = Vec3::new(random.unit(), random.unit(), random.unit());
                    let viewpoint = center + (offset * 2.0 - 1.0) * VIEWPOINT_REACH;
                    if !cluster.cone.faces_away_from(viewpoint) {
                        continue;
                    }
                    faced_away += 1;
                    for [a, b, c] in &triangles {
                        let facing = (*b - *a).cross(*c - *a).normalize_or_zero();
                        assert!(
                            facing.dot(viewpoint - *a) <= TOLERANCE,
                            "{model:?}: a triangle faces {viewpoint}"
                        );
                    }
                }
            }
        }
        // The rule is of use: it finds clusters to leave out.
        assert!(faced_away > 1000, "{faced_away}");
    }

    #[test]
    fn a_mesh_without_triangles_is_refused_and_a_box_is_one_cluster() {
        assert_eq!(
            ClusteredMesh::build(&Mesh::default()),
            Err(GeometryError::EmptyMesh)
        );
        let mut mesh = Mesh::default();
        mesh.push_box(Aabb::from_corners(Vec3::ZERO, Vec3::ONE))
            .unwrap();
        let clustered = ClusteredMesh::build(&mesh).unwrap();
        assert_eq!(clustered.clusters().len(), 1);
        assert_eq!(clustered.triangle_count(), 12);
        // A box faces every way: no viewpoint sees it all from behind.
        let cone = clustered.clusters()[0].cone;
        assert!(!cone.faces_away_from(Vec3::splat(10.0)));
        assert!(!cone.faces_away_from(Vec3::splat(-10.0)));
    }

    #[test]
    fn a_stored_mesh_is_put_back_together_only_when_its_parts_fit() {
        let clustered = ClusteredMesh::build(&ObjectModel::Barrel.mesh().unwrap()).unwrap();
        let parts = clustered.clone().into_parts();
        assert_eq!(ClusteredMesh::from_parts(parts.clone()), Ok(clustered));

        let damaged = |change: fn(&mut ClusteredMeshParts)| {
            let mut parts = parts.clone();
            change(&mut parts);
            ClusteredMesh::from_parts(parts)
        };
        assert_eq!(
            damaged(|parts| parts.clusters.clear()),
            Err(GeometryError::EmptyMesh)
        );
        assert_eq!(
            damaged(|parts| parts.cluster_vertices[0] = u32::MAX),
            Err(GeometryError::UnknownVertex)
        );
        assert_eq!(
            damaged(|parts| parts.cluster_triangles[0] = [u8::MAX; 3]),
            Err(GeometryError::UnknownVertex)
        );
        assert!(matches!(
            damaged(|parts| parts.clusters[0].triangle_count = 1000),
            Err(GeometryError::Stored(_))
        ));
        assert!(matches!(
            damaged(|parts| parts.clusters[0].first_vertex = u32::MAX),
            Err(GeometryError::Stored(_))
        ));
        assert!(matches!(
            damaged(|parts| parts.clusters[1].first_triangle = u32::MAX - 1),
            Err(GeometryError::Stored(_))
        ));
        assert!(matches!(
            damaged(|parts| parts.vertices.truncate(1)),
            Err(GeometryError::UnknownVertex)
        ));
    }

    #[test]
    fn cutting_a_mesh_gives_the_same_clusters_every_time() {
        let mesh = ObjectModel::Skip.mesh().unwrap();
        assert_eq!(ClusteredMesh::build(&mesh), ClusteredMesh::build(&mesh));
    }
}
