//! The scene as the graphics card holds it: the geometry of every mesh in
//! shared tables, and batches of instances with the runs of clusters that
//! draw them. This module builds the tables in main memory; the renderer
//! copies them to graphics memory.

use coriolis_core::math::{Mat4, Vec3};
use coriolis_geometry::{ClusteredMesh, Sphere};

use crate::culling::Placement;
use crate::error::RenderError;
use crate::interface::{
    CLUSTERS_PER_RUN, ClusterRecord, INSTANCE_IS_STRETCHED, InstanceRecord, MAX_CLUSTER_TRIANGLES,
    MAX_CLUSTER_VERTICES, RUN_STARTS_INSTANCE, RunRecord, VertexRecord,
};

/// Number of bits a corner of a triangle takes in the word that packs the
/// three corners, as the mesh shader unpacks them.
const CORNER_BITS: u32 = 8;

/// A mesh added to a [`crate::Renderer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeshHandle(usize);

/// A texture added to a [`crate::Renderer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureHandle(pub(crate) u32);

/// One mesh placed in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Instance {
    /// The mesh.
    pub mesh: MeshHandle,
    /// Its texture. Without one, the engine's missing-texture pattern shows.
    pub texture: Option<TextureHandle>,
    /// Linear colour multiplied with the texture.
    pub tint: Vec3,
    /// Placement of the mesh in the world. It may move, rotate and scale
    /// the mesh along its own axes, but not skew or mirror it.
    pub world_from_local: Mat4,
}

/// Where a mesh is in the tables of the geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
struct MeshEntry {
    first_vertex: u32,
    vertex_count: u32,
    first_cluster_vertex: u32,
    cluster_vertex_count: u32,
    first_triangle: u32,
    first_cluster: u32,
    cluster_count: u32,
    triangle_count: u32,
    bounds: Sphere,
}

/// The geometry of every mesh, in the tables the shaders read.
#[derive(Debug, Default)]
pub(crate) struct Geometry {
    pub(crate) vertices: Vec<VertexRecord>,
    /// The vertices of each cluster, as places in `vertices`.
    pub(crate) cluster_vertices: Vec<u32>,
    /// The triangles of each cluster, three corners packed in one word.
    pub(crate) cluster_triangles: Vec<u32>,
    pub(crate) clusters: Vec<ClusterRecord>,
    /// Every mesh ever added, in the order they follow one another in the
    /// tables; a mesh that was removed leaves an empty place, so that the
    /// handles of the others stay what they were.
    meshes: Vec<Option<MeshEntry>>,
}

impl Geometry {
    /// Adds a mesh to the tables.
    pub(crate) fn add(&mut self, mesh: &ClusteredMesh) -> Result<MeshHandle, RenderError> {
        if mesh.clusters().is_empty() {
            return Err(RenderError::EmptyResource);
        }
        let fits = |cluster: &coriolis_geometry::Cluster| {
            cluster.vertex_count <= MAX_CLUSTER_VERTICES
                && cluster.triangle_count <= MAX_CLUSTER_TRIANGLES
        };
        if !mesh.clusters().iter().all(fits) {
            return Err(RenderError::ClusterTooLarge);
        }
        let first_vertex = table_place(self.vertices.len())?;
        let first_cluster_vertex = table_place(self.cluster_vertices.len())?;
        let first_triangle = table_place(self.cluster_triangles.len())?;
        let entry = MeshEntry {
            first_vertex,
            vertex_count: table_place(mesh.vertices().len())?,
            first_cluster_vertex,
            cluster_vertex_count: table_place(mesh.cluster_vertices().len())?,
            first_triangle,
            first_cluster: table_place(self.clusters.len())?,
            cluster_count: table_place(mesh.clusters().len())?,
            triangle_count: table_place(mesh.triangle_count())?,
            bounds: mesh.bounds(),
        };
        // The tables must stay addressable once the mesh is in them.
        table_place(self.vertices.len() + mesh.vertices().len())?;
        table_place(self.cluster_vertices.len() + mesh.cluster_vertices().len())?;
        table_place(self.cluster_triangles.len() + mesh.cluster_triangles().len())?;
        table_place(self.clusters.len() + mesh.clusters().len())?;

        self.vertices.extend(mesh.vertices().iter().map(|vertex| {
            VertexRecord {
                position_u: Vec3::from_array(vertex.position)
                    .extend(vertex.uv[0])
                    .to_array(),
                normal_v: Vec3::from_array(vertex.normal)
                    .extend(vertex.uv[1])
                    .to_array(),
            }
        }));
        self.cluster_vertices.extend(
            mesh.cluster_vertices()
                .iter()
                .map(|vertex| first_vertex + vertex),
        );
        self.cluster_triangles
            .extend(mesh.cluster_triangles().iter().map(|[a, b, c]| {
                u32::from(*a) | u32::from(*b) << CORNER_BITS | u32::from(*c) << (2 * CORNER_BITS)
            }));
        self.clusters.extend(mesh.clusters().iter().map(|cluster| {
            ClusterRecord {
                bounds: cluster
                    .bounds
                    .center
                    .extend(cluster.bounds.radius)
                    .to_array(),
                cone_apex_cutoff: cluster.cone.apex.extend(cluster.cone.cutoff).to_array(),
                cone_axis: cluster.cone.axis.extend(0.0).to_array(),
                first_vertex: first_cluster_vertex + cluster.first_vertex,
                vertex_count: cluster.vertex_count,
                first_triangle: first_triangle + cluster.first_triangle,
                triangle_count: cluster.triangle_count,
            }
        }));
        self.meshes.push(Some(entry));
        Ok(MeshHandle(self.meshes.len() - 1))
    }

    /// Takes a mesh out of the tables. What follows it moves up to close
    /// the gap, so every batch built before must be built again.
    pub(crate) fn remove(&mut self, mesh: MeshHandle) -> Result<(), RenderError> {
        let removed = self
            .meshes
            .get_mut(mesh.0)
            .and_then(Option::take)
            .ok_or(RenderError::UnknownHandle)?;
        let range = |first: u32, count: u32| first as usize..(first + count) as usize;
        self.vertices
            .drain(range(removed.first_vertex, removed.vertex_count));
        self.cluster_vertices.drain(range(
            removed.first_cluster_vertex,
            removed.cluster_vertex_count,
        ));
        self.cluster_triangles
            .drain(range(removed.first_triangle, removed.triangle_count));
        self.clusters
            .drain(range(removed.first_cluster, removed.cluster_count));
        // Meshes follow one another in the tables in the order they were
        // added: everything after the gap belongs to the meshes added
        // later, and names places that just moved up.
        for vertex in &mut self.cluster_vertices[removed.first_cluster_vertex as usize..] {
            *vertex -= removed.vertex_count;
        }
        for cluster in &mut self.clusters[removed.first_cluster as usize..] {
            cluster.first_vertex -= removed.cluster_vertex_count;
            cluster.first_triangle -= removed.triangle_count;
        }
        for later in self.meshes[mesh.0..].iter_mut().flatten() {
            later.first_vertex -= removed.vertex_count;
            later.first_cluster_vertex -= removed.cluster_vertex_count;
            later.first_triangle -= removed.triangle_count;
            later.first_cluster -= removed.cluster_count;
        }
        Ok(())
    }

    /// Whether a handle names a mesh the tables hold.
    pub(crate) fn holds(&self, mesh: MeshHandle) -> bool {
        self.meshes.get(mesh.0).is_some_and(Option::is_some)
    }

    /// Whether the tables hold no mesh.
    pub(crate) fn is_empty(&self) -> bool {
        self.clusters.is_empty()
    }
}

/// What a batch of instances amounts to, before any culling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Totals {
    /// Number of instances.
    pub(crate) objects: u64,
    /// Number of clusters of those instances.
    pub(crate) clusters: u64,
    /// Number of triangles of those clusters.
    pub(crate) triangles: u64,
}

/// Instances drawn together, in the tables the shaders read.
#[derive(Debug, Default)]
pub(crate) struct Batch {
    pub(crate) instances: Vec<InstanceRecord>,
    /// Every cluster of every instance, in runs a task shader judges at
    /// once.
    pub(crate) runs: Vec<RunRecord>,
    pub(crate) totals: Totals,
}

impl Batch {
    /// Lists what draws `instances`. `holds_texture` says whether the
    /// renderer holds a texture at a place.
    pub(crate) fn new(
        geometry: &Geometry,
        instances: &[Instance],
        holds_texture: impl Fn(u32) -> bool,
    ) -> Result<Self, RenderError> {
        let mut batch = Self::default();
        for instance in instances {
            let mesh = geometry
                .meshes
                .get(instance.mesh.0)
                .and_then(Option::as_ref)
                .ok_or(RenderError::UnknownHandle)?;
            let texture = instance
                .texture
                .map_or(MISSING_TEXTURE, |texture| texture.0);
            if !holds_texture(texture) {
                return Err(RenderError::UnknownHandle);
            }
            let place = table_place(batch.instances.len())?;
            let placement = Placement::new(instance.world_from_local);
            let [x_axis, y_axis, z_axis] = placement.axes().map(|axis| axis.extend(0.0).to_array());
            batch.instances.push(InstanceRecord {
                world_x_axis: x_axis,
                world_y_axis: y_axis,
                world_z_axis: z_axis,
                translation_scale: placement.translation().extend(placement.scale()).to_array(),
                tint: instance.tint.extend(1.0).to_array(),
                bounds: mesh.bounds.center.extend(mesh.bounds.radius).to_array(),
                texture,
                flags: if placement.is_stretched() {
                    INSTANCE_IS_STRETCHED
                } else {
                    0
                },
                padding_0: 0,
                padding_1: 0,
            });
            let mut done = 0;
            while done < mesh.cluster_count {
                let cluster_count = (mesh.cluster_count - done).min(CLUSTERS_PER_RUN);
                batch.runs.push(RunRecord {
                    instance: place,
                    first_cluster: mesh.first_cluster + done,
                    cluster_count,
                    flags: if done == 0 { RUN_STARTS_INSTANCE } else { 0 },
                });
                done += cluster_count;
            }
            batch.totals.objects += 1;
            batch.totals.clusters += u64::from(mesh.cluster_count);
            batch.totals.triangles += u64::from(mesh.triangle_count);
        }
        table_place(batch.runs.len())?;
        Ok(batch)
    }
}

/// Place of the missing-texture pattern among the textures.
pub(crate) const MISSING_TEXTURE: u32 = 0;

/// A place in a table, as the 32 bits the shaders address it with.
pub(crate) fn table_place(place: usize) -> Result<u32, RenderError> {
    u32::try_from(place).map_err(|_| RenderError::ResourceTooLarge)
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::{Aabb, Vec4};
    use coriolis_core::mesh::Mesh;
    use coriolis_samples::ObjectModel;

    use super::*;

    fn clustered(model: ObjectModel) -> ClusteredMesh {
        ClusteredMesh::build(&model.mesh().unwrap()).unwrap()
    }

    fn instance(mesh: MeshHandle, world_from_local: Mat4) -> Instance {
        Instance {
            mesh,
            texture: None,
            tint: Vec3::ONE,
            world_from_local,
        }
    }

    #[test]
    fn meshes_follow_one_another_in_the_tables() {
        let (barrel, skip) = (clustered(ObjectModel::Barrel), clustered(ObjectModel::Skip));
        let mut geometry = Geometry::default();
        assert!(geometry.is_empty());
        let first = geometry.add(&barrel).unwrap();
        let second = geometry.add(&skip).unwrap();
        assert_ne!(first, second);
        assert!(!geometry.is_empty());
        assert_eq!(
            geometry.vertices.len(),
            barrel.vertices().len() + skip.vertices().len()
        );
        assert_eq!(
            geometry.clusters.len(),
            barrel.clusters().len() + skip.clusters().len()
        );

        // Each cluster of the second mesh still names its own triangles:
        // the positions it reaches through the tables are those of the skip.
        let place = |index: u32| usize::try_from(index).unwrap();
        let record = geometry.clusters[barrel.clusters().len()];
        let source = skip.clusters()[0];
        assert_eq!(record.triangle_count, source.triangle_count);
        let corners = geometry.cluster_triangles[place(record.first_triangle)];
        let [a, b, c] = skip.cluster_triangles()[place(source.first_triangle)];
        assert_eq!(
            corners,
            u32::from(a) | u32::from(b) << 8 | u32::from(c) << 16
        );
        let vertex = geometry.cluster_vertices[place(record.first_vertex) + usize::from(a)];
        let expected = skip.cluster_vertices()[place(source.first_vertex) + usize::from(a)];
        assert_eq!(
            geometry.vertices[place(vertex)].position_u[..3],
            skip.vertices()[place(expected)].position
        );
    }

    #[test]
    fn the_runs_of_a_batch_name_every_cluster_of_every_instance_once() {
        let skip = clustered(ObjectModel::Skip);
        let mut cube = Mesh::default();
        cube.push_box(Aabb::from_corners(Vec3::ZERO, Vec3::ONE))
            .unwrap();
        let cube = ClusteredMesh::build(&cube).unwrap();
        let mut geometry = Geometry::default();
        let (skip_handle, cube_handle) =
            (geometry.add(&skip).unwrap(), geometry.add(&cube).unwrap());
        let instances = [
            instance(skip_handle, Mat4::IDENTITY),
            instance(cube_handle, Mat4::from_translation(Vec3::X)),
            instance(skip_handle, Mat4::from_scale(Vec3::new(1.0, 1.0, 2.0))),
        ];
        let batch = Batch::new(&geometry, &instances, |place| place < 1).unwrap();

        let skip_clusters = u32::try_from(skip.clusters().len()).unwrap();
        assert!(skip_clusters > CLUSTERS_PER_RUN);
        let mut expected = Vec::new();
        for (place, (first, count)) in [(0, skip_clusters), (skip_clusters, 1), (0, skip_clusters)]
            .into_iter()
            .enumerate()
        {
            expected.extend((first..first + count).map(|cluster| (place, cluster)));
        }
        let mut found = Vec::new();
        for run in &batch.runs {
            assert!(run.cluster_count > 0 && run.cluster_count <= CLUSTERS_PER_RUN);
            let instance = usize::try_from(run.instance).unwrap();
            found.extend(
                (run.first_cluster..run.first_cluster + run.cluster_count)
                    .map(|cluster| (instance, cluster)),
            );
        }
        assert_eq!(found, expected);
        // One run per instance says that the instance starts there.
        let starts = batch
            .runs
            .iter()
            .filter(|run| run.flags == RUN_STARTS_INSTANCE);
        assert_eq!(starts.count(), instances.len());

        assert_eq!(
            batch.totals,
            Totals {
                objects: 3,
                clusters: u64::from(2 * skip_clusters + 1),
                triangles: u64::try_from(2 * skip.triangle_count() + 12).unwrap(),
            }
        );
        let flags: Vec<u32> = batch.instances.iter().map(|record| record.flags).collect();
        assert_eq!(flags, [0, 0, INSTANCE_IS_STRETCHED]);
        let placed = |place: usize| Vec4::from_array(batch.instances[place].translation_scale);
        assert!(placed(1).abs_diff_eq(Vec4::new(1.0, 0.0, 0.0, 1.0), 1e-6));
        assert!((placed(2).w - 2.0).abs() < 1e-6);
    }

    #[test]
    fn removing_a_mesh_leaves_the_tables_as_if_it_had_never_been_added() {
        let (barrel, skip, bench) = (
            clustered(ObjectModel::Barrel),
            clustered(ObjectModel::Skip),
            clustered(ObjectModel::Bench),
        );
        let mut geometry = Geometry::default();
        let first = geometry.add(&barrel).unwrap();
        let removed = geometry.add(&skip).unwrap();
        let last = geometry.add(&bench).unwrap();
        geometry.remove(removed).unwrap();

        let mut expected = Geometry::default();
        let (expected_first, expected_last) = (
            expected.add(&barrel).unwrap(),
            expected.add(&bench).unwrap(),
        );
        assert_eq!(geometry.vertices, expected.vertices);
        assert_eq!(geometry.cluster_vertices, expected.cluster_vertices);
        assert_eq!(geometry.cluster_triangles, expected.cluster_triangles);
        assert_eq!(geometry.clusters, expected.clusters);
        // The handles of the meshes that stay still draw them.
        let runs = |geometry: &Geometry, meshes: [MeshHandle; 2]| {
            let instances = meshes.map(|mesh| instance(mesh, Mat4::IDENTITY));
            Batch::new(geometry, &instances, |_| true).unwrap().runs
        };
        assert_eq!(
            runs(&geometry, [first, last]),
            runs(&expected, [expected_first, expected_last])
        );
        // The handle of the removed mesh draws nothing any more.
        assert!(matches!(
            Batch::new(&geometry, &[instance(removed, Mat4::IDENTITY)], |_| true),
            Err(RenderError::UnknownHandle)
        ));
        assert!(matches!(
            geometry.remove(removed),
            Err(RenderError::UnknownHandle)
        ));

        // A mesh added afterwards goes at the end, as always.
        let added = geometry.add(&skip).unwrap();
        assert_ne!(added, removed);
        geometry.remove(first).unwrap();
        geometry.remove(last).unwrap();
        let mut only_skip = Geometry::default();
        only_skip.add(&skip).unwrap();
        assert_eq!(geometry.clusters, only_skip.clusters);
        assert_eq!(geometry.cluster_vertices, only_skip.cluster_vertices);
        geometry.remove(added).unwrap();
        assert!(geometry.is_empty());
    }

    #[test]
    fn a_batch_refuses_what_the_renderer_does_not_hold() {
        let mut geometry = Geometry::default();
        let barrel = geometry.add(&clustered(ObjectModel::Barrel)).unwrap();
        let unknown_mesh = instance(MeshHandle(5), Mat4::IDENTITY);
        assert!(matches!(
            Batch::new(&geometry, &[unknown_mesh], |place| place < 1),
            Err(RenderError::UnknownHandle)
        ));
        let unknown_texture = Instance {
            texture: Some(TextureHandle(3)),
            ..instance(barrel, Mat4::IDENTITY)
        };
        assert!(matches!(
            Batch::new(&geometry, &[unknown_texture], |place| place < 3),
            Err(RenderError::UnknownHandle)
        ));
        assert!(Batch::new(&geometry, &[unknown_texture], |place| place < 4).is_ok());
        assert!(
            Batch::new(&geometry, &[], |place| place < 1)
                .unwrap()
                .runs
                .is_empty()
        );
    }
}
