//! The scene as the graphics card holds it: the geometry of every mesh in
//! shared tables, and batches of instances with the runs of clusters that
//! draw them. This module builds the tables in main memory; the renderer
//! copies them to graphics memory.

use coriolis_core::content::{DEFAULT_DETAIL, Disappearance};
use coriolis_core::math::{Mat4, Vec3, Vec4};
use coriolis_geometry::{ClusteredMesh, DetailedMesh, MAX_DETAIL_LEVELS, Sphere};

use crate::culling::Placement;
use crate::detail::instance_errors;
use crate::error::RenderError;
use crate::interface::{
    CLUSTERS_PER_RUN, COLOUR_CHANNEL_BITS, ClusterRecord, INSTANCE_FADES, INSTANCE_IS_STRETCHED,
    INSTANCE_MAY_VANISH, INSTANCE_NEVER_VANISHES, INSTANCE_TWO_SIDED, InstanceRecord,
    MAX_CLUSTER_TRIANGLES, MAX_CLUSTER_VERTICES, RUN_LEVEL_SHIFT, RUN_STARTS_INSTANCE, RunRecord,
    TANGENT_COMPONENT_BITS, TANGENT_SIGN_SHIFT, VertexRecord,
};
use crate::material::{Look, MaterialTable};
use crate::transparency::TransparentRuns;
use crate::vanishing::placed_size;

/// Number of values in a vector of four.
const VECTOR_LANES: usize = 4;

/// Number of bits a corner of a triangle takes in the word that packs the
/// three corners, as the mesh shader unpacks them.
const CORNER_BITS: u32 = 8;

/// Largest magnitude of a packed tangent component, which stands for 1.
#[expect(
    clippy::cast_precision_loss,
    reason = "a small power of two minus one, which a float holds exactly"
)]
const TANGENT_COMPONENT_LARGEST: f32 = ((1_u32 << (TANGENT_COMPONENT_BITS - 1)) - 1) as f32;

/// The bits of one packed tangent component.
const TANGENT_COMPONENT_MASK: u32 = (1 << TANGENT_COMPONENT_BITS) - 1;

/// The two bits of the sign of a packed tangent, as a signed value: -1.
const TANGENT_SIGN_NEGATIVE: u32 = 0b11;

/// The two bits of the sign of a packed tangent, as a signed value: 1.
const TANGENT_SIGN_POSITIVE: u32 = 0b01;

/// Largest value of a packed colour channel, which stands for 1.
#[expect(
    clippy::cast_precision_loss,
    reason = "a small power of two minus one, which a float holds exactly"
)]
const COLOUR_CHANNEL_LARGEST: f32 = ((1_u32 << COLOUR_CHANNEL_BITS) - 1) as f32;

/// A mesh added to a [`crate::Renderer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeshHandle(usize);

impl MeshHandle {
    /// The place of the mesh among every mesh ever added to its renderer:
    /// the same for as long as the mesh is held.
    pub(crate) fn place(self) -> usize {
        self.0
    }
}

/// A texture added to a [`crate::Renderer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureHandle(pub(crate) u32);

/// How one placed mesh takes over the choice of its level of detail and
/// whether it is left out when it looks small.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelSettings {
    /// How much farther than the engine would choose it keeps each level:
    /// at 2 it stays detailed twice as far.
    pub detail: f32,
    /// How many levels it uses, the full mesh included; all when none.
    pub lod_count: Option<u32>,
    /// Whether it cross-fades between two levels; when not, it changes
    /// level at once.
    pub fade: bool,
    /// Whether it may be left out when it looks small and far.
    pub disappears: Disappearance,
}

impl Default for LevelSettings {
    fn default() -> Self {
        Self {
            detail: DEFAULT_DETAIL,
            lod_count: None,
            fade: true,
            disappears: Disappearance::Auto,
        }
    }
}

/// What a batch of instances draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchKind {
    /// The scene, which stays where it is: each instance follows its own
    /// settings.
    Scene,
    /// What moves, placed anew each frame: the characters, never left out
    /// and never fading, since they have a single level.
    Moving,
}

/// What multiplies the light the material of an instance emits when it emits
/// as its material says.
pub const EMISSIVE_AS_MATERIAL: f32 = 1.0;

/// One mesh placed in the world.
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    /// The mesh.
    pub mesh: MeshHandle,
    /// How it is drawn: one material, or layers. Instances that wear equal
    /// materials share one in graphics memory.
    pub material: Look,
    /// Linear colour multiplied with the base colour of its material.
    pub tint: Vec3,
    /// What multiplies the light its material emits, on this copy alone:
    /// [`EMISSIVE_AS_MATERIAL`] as the material says, 0 to turn it off, as
    /// the bulb of a lamp whose light is off.
    pub emissive: f32,
    /// Whether the light its material emits lights what is around it, through
    /// the probes of indirect light: false for the bulb or the lens of a
    /// lamp, whose own light already lights it all.
    pub emissive_bounces: bool,
    /// Placement of the mesh in the world. It may move, rotate and scale
    /// the mesh along its own axes, but not skew or mirror it.
    pub world_from_local: Mat4,
    /// How it takes over the choice of its level of detail.
    pub levels: LevelSettings,
}

/// Where one level of detail of a mesh is among the clusters of the mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LevelEntry {
    /// Place of its first cluster, from the first cluster of the mesh.
    first_cluster: u32,
    cluster_count: u32,
    triangle_count: u32,
}

/// Where a mesh is in the tables of the geometry: every level of detail,
/// one after the other. Counts are those of every level together.
#[derive(Debug, Clone, PartialEq)]
struct MeshEntry {
    first_vertex: u32,
    vertex_count: u32,
    first_cluster_vertex: u32,
    cluster_vertex_count: u32,
    first_triangle: u32,
    first_cluster: u32,
    cluster_count: u32,
    triangle_count: u32,
    /// A ball around the full mesh.
    bounds: Sphere,
    /// Its levels, the full mesh first.
    levels: Vec<LevelEntry>,
    /// For each level of its model, a bound of the distance in metres
    /// between its surface and the full model.
    errors: Vec<f32>,
    /// A ball around its whole model.
    level_bounds: Sphere,
    /// The size of the box around its whole model, along its own axes.
    model_size: Vec3,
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
    /// Adds a mesh and its levels of detail to the tables.
    pub(crate) fn add(&mut self, mesh: &DetailedMesh) -> Result<MeshHandle, RenderError> {
        let levels = mesh.levels();
        if levels.iter().any(|level| level.clusters().is_empty()) {
            return Err(RenderError::EmptyResource);
        }
        let fits = |cluster: &coriolis_geometry::Cluster| {
            cluster.vertex_count <= MAX_CLUSTER_VERTICES
                && cluster.triangle_count <= MAX_CLUSTER_TRIANGLES
        };
        if !levels.iter().all(|level| level.clusters().iter().all(fits)) {
            return Err(RenderError::ClusterTooLarge);
        }
        let total = |count: fn(&ClusteredMesh) -> usize| levels.iter().map(count).sum::<usize>();
        let (vertex_count, cluster_vertex_count, triangle_count, cluster_count) = (
            total(|level| level.vertices().len()),
            total(|level| level.cluster_vertices().len()),
            total(ClusteredMesh::triangle_count),
            total(|level| level.clusters().len()),
        );
        // The tables must stay addressable once the mesh is in them.
        table_place(self.vertices.len() + vertex_count)?;
        table_place(self.cluster_vertices.len() + cluster_vertex_count)?;
        table_place(self.cluster_triangles.len() + triangle_count)?;
        table_place(self.clusters.len() + cluster_count)?;
        let first_cluster = table_place(self.clusters.len())?;
        let mut entry = MeshEntry {
            first_vertex: table_place(self.vertices.len())?,
            vertex_count: table_place(vertex_count)?,
            first_cluster_vertex: table_place(self.cluster_vertices.len())?,
            cluster_vertex_count: table_place(cluster_vertex_count)?,
            first_triangle: table_place(self.cluster_triangles.len())?,
            first_cluster,
            cluster_count: table_place(cluster_count)?,
            triangle_count: table_place(triangle_count)?,
            bounds: mesh.full().bounds(),
            levels: Vec::with_capacity(levels.len()),
            errors: mesh.errors().to_vec(),
            level_bounds: mesh.bounds(),
            model_size: mesh.size(),
        };
        for level in levels {
            entry.levels.push(LevelEntry {
                first_cluster: table_place(self.clusters.len())? - first_cluster,
                cluster_count: table_place(level.clusters().len())?,
                triangle_count: table_place(level.triangle_count())?,
            });
            self.push_level(level)?;
        }
        self.meshes.push(Some(entry));
        Ok(MeshHandle(self.meshes.len() - 1))
    }

    /// Adds one level of a mesh at the end of the tables.
    fn push_level(&mut self, mesh: &ClusteredMesh) -> Result<(), RenderError> {
        let first_vertex = table_place(self.vertices.len())?;
        let first_cluster_vertex = table_place(self.cluster_vertices.len())?;
        let first_triangle = table_place(self.cluster_triangles.len())?;
        self.vertices.extend(mesh.vertices().iter().map(|vertex| {
            VertexRecord {
                position_u: Vec3::from_array(vertex.position)
                    .extend(vertex.uv[0])
                    .to_array(),
                normal_v: Vec3::from_array(vertex.normal)
                    .extend(vertex.uv[1])
                    .to_array(),
                tangent: pack_tangent(vertex.tangent),
                colour: pack_colour(vertex.colour),
                uv1_u: vertex.uv1[0].to_bits(),
                uv1_v: vertex.uv1[1].to_bits(),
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
        Ok(())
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

    /// The clusters of one level of detail of a mesh, the full mesh at
    /// level 0, as the tables hold them; none when the handle names no mesh
    /// the tables hold or the mesh has no such level.
    pub(crate) fn level_clusters(
        &self,
        mesh: MeshHandle,
        level: usize,
    ) -> Option<&[ClusterRecord]> {
        let entry = self.meshes.get(mesh.0)?.as_ref()?;
        let level = entry.levels.get(level)?;
        let first = (entry.first_cluster + level.first_cluster) as usize;
        self.clusters
            .get(first..first + level.cluster_count as usize)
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

/// What a batch of instances amounts to, before any culling, with every
/// instance at its full level of detail.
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
    /// Every cluster of every level of detail of every instance, in runs
    /// a task shader judges at once: those of the opaque instances first,
    /// then those of each instance seen through, one after the other.
    pub(crate) runs: Vec<RunRecord>,
    /// Number of the runs of the opaque instances, which the geometry
    /// passes draw.
    pub(crate) opaque_run_count: u32,
    /// Where the runs of each instance seen through are, in the order of
    /// the instances.
    pub(crate) transparent: Vec<TransparentRuns>,
    pub(crate) totals: Totals,
}

impl Batch {
    /// Lists what draws `instances`, of a batch of `kind`, in their order:
    /// the place of an instance in the batch is its place in `instances`.
    /// Their materials are placed in `materials`; `holds_texture` says
    /// whether the renderer holds a texture at a place.
    pub(crate) fn new(
        geometry: &Geometry,
        instances: &[Instance],
        kind: BatchKind,
        materials: &mut MaterialTable,
        holds_texture: impl Fn(u32) -> bool,
    ) -> Result<Self, RenderError> {
        let mut batch = Self::default();
        // The runs of what is seen through, which follow every other.
        let mut transparent_runs = Vec::new();
        for instance in instances {
            let mesh = geometry
                .meshes
                .get(instance.mesh.0)
                .and_then(Option::as_ref)
                .ok_or(RenderError::UnknownHandle)?;
            let material = materials.place(&instance.material, &holds_texture)?;
            let place = table_place(batch.instances.len())?;
            let placement = Placement::new(instance.world_from_local);
            let [x_axis, y_axis, z_axis] = placement.axes().map(|axis| axis.extend(0.0).to_array());
            let cap = instance.levels.lod_count.map_or(usize::MAX, |count| {
                usize::try_from(count).unwrap_or(usize::MAX)
            });
            let level_count = mesh.errors.len().min(cap).max(1);
            let mesh_level_count = mesh.levels.len().min(level_count);
            let mut errors = [0.0; MAX_DETAIL_LEVELS];
            for (slot, error) in errors.iter_mut().zip(instance_errors(
                &mesh.errors,
                &placement,
                instance.levels.detail,
            )) {
                *slot = error;
            }
            let (low, high) = errors.split_at(VECTOR_LANES);
            let disappears = match kind {
                BatchKind::Scene => instance.levels.disappears,
                BatchKind::Moving => Disappearance::Never,
            };
            let mut flags = match disappears {
                Disappearance::Auto => 0,
                Disappearance::Never => INSTANCE_NEVER_VANISHES,
                Disappearance::Allowed => INSTANCE_MAY_VANISH,
            };
            if placement.is_stretched() {
                flags |= INSTANCE_IS_STRETCHED;
            }
            if instance.levels.fade && kind == BatchKind::Scene {
                flags |= INSTANCE_FADES;
            }
            if instance.material.two_sided() {
                flags |= INSTANCE_TWO_SIDED;
            }
            batch.instances.push(InstanceRecord {
                world_x_axis: x_axis,
                world_y_axis: y_axis,
                world_z_axis: z_axis,
                translation_scale: placement.translation().extend(placement.scale()).to_array(),
                tint_emissive: instance.tint.extend(instance.emissive).to_array(),
                bounds: mesh.bounds.center.extend(mesh.bounds.radius).to_array(),
                level_bounds: mesh
                    .level_bounds
                    .center
                    .extend(mesh.level_bounds.radius)
                    .to_array(),
                level_errors: [low, high].map(|lanes| Vec4::from_slice(lanes).to_array()),
                model_size: [placed_size(mesh.model_size, &placement), 0.0, 0.0, 0.0],
                material,
                flags,
                level_count: table_place(level_count)?,
                mesh_level_count: table_place(mesh_level_count)?,
            });
            let is_transparent = instance.material.is_transparent();
            let runs = if is_transparent {
                &mut transparent_runs
            } else {
                &mut batch.runs
            };
            let first_run = table_place(runs.len())?;
            push_runs(runs, mesh, place, mesh_level_count)?;
            if is_transparent {
                batch.transparent.push(TransparentRuns {
                    first_run,
                    run_count: table_place(runs.len())? - first_run,
                    centre: instance
                        .world_from_local
                        .transform_point3(mesh.bounds.center),
                });
            }
            let full = mesh.levels[0];
            batch.totals.objects += 1;
            batch.totals.clusters += u64::from(full.cluster_count);
            batch.totals.triangles += u64::from(full.triangle_count);
        }
        batch.opaque_run_count = table_place(batch.runs.len())?;
        for runs in &mut batch.transparent {
            runs.first_run += batch.opaque_run_count;
        }
        batch.runs.append(&mut transparent_runs);
        table_place(batch.runs.len())?;
        Ok(batch)
    }
}

/// Place of the missing-texture pattern among the textures.
pub(crate) const MISSING_TEXTURE: u32 = 0;

/// A tangent as a vertex holds it: three signed normalised components,
/// then the sign that orients the third axis of the surface.
pub(crate) fn pack_tangent(tangent: [f32; 4]) -> u32 {
    let [x, y, z, sign] = tangent;
    let component = |value: f32| {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the value is rounded within the range of a component"
        )]
        let scaled = (value.clamp(-1.0, 1.0) * TANGENT_COMPONENT_LARGEST).round() as i32;
        // The bits of the two's complement, kept to the width of a
        // component.
        u32::from_ne_bytes(scaled.to_ne_bytes()) & TANGENT_COMPONENT_MASK
    };
    let sign_bits = if sign < 0.0 {
        TANGENT_SIGN_NEGATIVE
    } else {
        TANGENT_SIGN_POSITIVE
    };
    component(x)
        | component(y) << TANGENT_COMPONENT_BITS
        | component(z) << (2 * TANGENT_COMPONENT_BITS)
        | sign_bits << TANGENT_SIGN_SHIFT
}

/// A linear colour as a vertex holds it: four unsigned normalised
/// channels, red in the lowest bits.
pub(crate) fn pack_colour(colour: [f32; 4]) -> u32 {
    colour
        .iter()
        .zip((0..).step_by(COLOUR_CHANNEL_BITS as usize))
        .map(|(channel, shift)| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the value is rounded within the range of a channel"
            )]
            let value = (channel.clamp(0.0, 1.0) * COLOUR_CHANNEL_LARGEST).round() as u32;
            value << shift
        })
        .fold(0, |packed, channel| packed | channel)
}

/// Cuts the clusters of the first `level_count` levels of `mesh` into
/// runs of the instance at `place`, each of at most [`CLUSTERS_PER_RUN`]
/// clusters of one level, and adds them to `runs`.
fn push_runs(
    runs: &mut Vec<RunRecord>,
    mesh: &MeshEntry,
    place: u32,
    level_count: usize,
) -> Result<(), RenderError> {
    for (level, entry) in mesh.levels.iter().take(level_count).enumerate() {
        let level_flags = table_place(level)? << RUN_LEVEL_SHIFT;
        let mut done = 0;
        while done < entry.cluster_count {
            let cluster_count = (entry.cluster_count - done).min(CLUSTERS_PER_RUN);
            runs.push(RunRecord {
                instance: place,
                first_cluster: mesh.first_cluster + entry.first_cluster + done,
                cluster_count,
                flags: level_flags | if done == 0 { RUN_STARTS_INSTANCE } else { 0 },
            });
            done += cluster_count;
        }
    }
    Ok(())
}

/// A place in a table, as the 32 bits the shaders address it with.
pub(crate) fn table_place(place: usize) -> Result<u32, RenderError> {
    u32::try_from(place).map_err(|_| RenderError::ResourceTooLarge)
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::Aabb;
    use coriolis_core::mesh::Mesh;
    use coriolis_geometry::ReductionSettings;
    use coriolis_samples::ObjectModel;

    use super::*;
    use crate::material::{Material, MaterialMap, Transmission};

    fn clustered(model: ObjectModel) -> ClusteredMesh {
        ClusteredMesh::build(&model.mesh().unwrap()).unwrap()
    }

    /// A mesh without lighter levels.
    fn whole(mesh: &ClusteredMesh) -> DetailedMesh {
        DetailedMesh::from_parts(vec![mesh.clone()], vec![0.0], mesh.bounds(), Vec3::ONE).unwrap()
    }

    fn instance(mesh: MeshHandle, world_from_local: Mat4) -> Instance {
        Instance {
            mesh,
            material: Material::plain(Vec3::ONE).into(),
            tint: Vec3::ONE,
            emissive: 1.0,
            emissive_bounces: true,
            world_from_local,
            levels: LevelSettings::default(),
        }
    }

    #[test]
    fn meshes_follow_one_another_in_the_tables() {
        let (barrel, skip) = (clustered(ObjectModel::Barrel), clustered(ObjectModel::Skip));
        let mut geometry = Geometry::default();
        assert!(geometry.is_empty());
        let first = geometry.add(&whole(&barrel)).unwrap();
        let second = geometry.add(&whole(&skip)).unwrap();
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
    fn the_runs_of_what_is_seen_through_follow_every_opaque_run() {
        let skip = clustered(ObjectModel::Skip);
        let mut cube = Mesh::default();
        cube.push_box(Aabb::from_corners(Vec3::ZERO, Vec3::ONE))
            .unwrap();
        let cube = ClusteredMesh::build(&cube).unwrap();
        let mut geometry = Geometry::default();
        let (skip_handle, cube_handle) = (
            geometry.add(&whole(&skip)).unwrap(),
            geometry.add(&whole(&cube)).unwrap(),
        );
        let glass = Material {
            transmission: Transmission::Glass {
                tint: Vec3::ONE,
                opacity: 0.0,
                tinted_by_base_colour: false,
            },
            ..Material::plain(Vec3::ONE)
        };
        let pane = |world_from_local| Instance {
            material: glass.into(),
            ..instance(cube_handle, world_from_local)
        };
        let instances = [
            pane(Mat4::from_translation(Vec3::new(0.0, 10.0, 0.0))),
            instance(skip_handle, Mat4::IDENTITY),
            pane(Mat4::from_translation(Vec3::new(0.0, 20.0, 0.0))),
        ];
        let batch = Batch::new(
            &geometry,
            &instances,
            BatchKind::Scene,
            &mut MaterialTable::default(),
            |place| place < 1,
        )
        .unwrap();
        // The instances keep their places; the skip's runs come first.
        assert_eq!(batch.instances.len(), 3);
        let skip_runs = u32::try_from(skip.clusters().len())
            .unwrap()
            .div_ceil(CLUSTERS_PER_RUN);
        assert_eq!(batch.opaque_run_count, skip_runs);
        let opaque = &batch.runs[..usize::try_from(skip_runs).unwrap()];
        assert!(opaque.iter().all(|run| run.instance == 1));
        // Then each pane's single run, in the order of the instances, with
        // the centre of its cube in the world.
        assert_eq!(
            batch.transparent,
            [
                TransparentRuns {
                    first_run: skip_runs,
                    run_count: 1,
                    centre: Vec3::new(0.5, 10.5, 0.5),
                },
                TransparentRuns {
                    first_run: skip_runs + 1,
                    run_count: 1,
                    centre: Vec3::new(0.5, 20.5, 0.5),
                },
            ]
        );
        let pane_runs: Vec<u32> = batch.runs[usize::try_from(skip_runs).unwrap()..]
            .iter()
            .map(|run| run.instance)
            .collect();
        assert_eq!(pane_runs, [0, 2]);
    }

    #[test]
    fn the_runs_of_a_batch_name_every_cluster_of_every_instance_once() {
        let skip = clustered(ObjectModel::Skip);
        let mut cube = Mesh::default();
        cube.push_box(Aabb::from_corners(Vec3::ZERO, Vec3::ONE))
            .unwrap();
        let cube = ClusteredMesh::build(&cube).unwrap();
        let mut geometry = Geometry::default();
        let (skip_handle, cube_handle) = (
            geometry.add(&whole(&skip)).unwrap(),
            geometry.add(&whole(&cube)).unwrap(),
        );
        let instances = [
            instance(skip_handle, Mat4::IDENTITY),
            instance(cube_handle, Mat4::from_translation(Vec3::X)),
            instance(skip_handle, Mat4::from_scale(Vec3::new(1.0, 1.0, 2.0))),
        ];
        let batch = Batch::new(
            &geometry,
            &instances,
            BatchKind::Scene,
            &mut MaterialTable::default(),
            |place| place < 1,
        )
        .unwrap();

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
        assert_eq!(
            flags,
            [
                INSTANCE_FADES,
                INSTANCE_FADES,
                INSTANCE_FADES | INSTANCE_IS_STRETCHED
            ]
        );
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
        let first = geometry.add(&whole(&barrel)).unwrap();
        let removed = geometry.add(&whole(&skip)).unwrap();
        let last = geometry.add(&whole(&bench)).unwrap();
        geometry.remove(removed).unwrap();

        let mut expected = Geometry::default();
        let (expected_first, expected_last) = (
            expected.add(&whole(&barrel)).unwrap(),
            expected.add(&whole(&bench)).unwrap(),
        );
        assert_eq!(geometry.vertices, expected.vertices);
        assert_eq!(geometry.cluster_vertices, expected.cluster_vertices);
        assert_eq!(geometry.cluster_triangles, expected.cluster_triangles);
        assert_eq!(geometry.clusters, expected.clusters);
        // The handles of the meshes that stay still draw them.
        let runs = |geometry: &Geometry, meshes: [MeshHandle; 2]| {
            let instances = meshes.map(|mesh| instance(mesh, Mat4::IDENTITY));
            Batch::new(
                geometry,
                &instances,
                BatchKind::Scene,
                &mut MaterialTable::default(),
                |_| true,
            )
            .unwrap()
            .runs
        };
        assert_eq!(
            runs(&geometry, [first, last]),
            runs(&expected, [expected_first, expected_last])
        );
        // The handle of the removed mesh draws nothing any more.
        assert!(matches!(
            Batch::new(
                &geometry,
                &[instance(removed, Mat4::IDENTITY)],
                BatchKind::Scene,
                &mut MaterialTable::default(),
                |_| true
            ),
            Err(RenderError::UnknownHandle)
        ));
        assert!(matches!(
            geometry.remove(removed),
            Err(RenderError::UnknownHandle)
        ));

        // A mesh added afterwards goes at the end, as always.
        let added = geometry.add(&whole(&skip)).unwrap();
        assert_ne!(added, removed);
        geometry.remove(first).unwrap();
        geometry.remove(last).unwrap();
        let mut only_skip = Geometry::default();
        only_skip.add(&whole(&skip)).unwrap();
        assert_eq!(geometry.clusters, only_skip.clusters);
        assert_eq!(geometry.cluster_vertices, only_skip.cluster_vertices);
        geometry.remove(added).unwrap();
        assert!(geometry.is_empty());
    }

    #[test]
    fn a_batch_refuses_what_the_renderer_does_not_hold() {
        let mut geometry = Geometry::default();
        let barrel = geometry
            .add(&whole(&clustered(ObjectModel::Barrel)))
            .unwrap();
        let unknown_mesh = instance(MeshHandle(5), Mat4::IDENTITY);
        assert!(matches!(
            Batch::new(
                &geometry,
                &[unknown_mesh],
                BatchKind::Scene,
                &mut MaterialTable::default(),
                |place| place < 1
            ),
            Err(RenderError::UnknownHandle)
        ));
        let unknown_texture = Instance {
            material: Material {
                base_colour_map: Some(MaterialMap {
                    texture: Some(TextureHandle(3)),
                    second_uv: false,
                }),
                ..Material::plain(Vec3::ONE)
            }
            .into(),
            ..instance(barrel, Mat4::IDENTITY)
        };
        assert!(matches!(
            Batch::new(
                &geometry,
                std::slice::from_ref(&unknown_texture),
                BatchKind::Scene,
                &mut MaterialTable::default(),
                |place| place < 3
            ),
            Err(RenderError::UnknownHandle)
        ));
        assert!(
            Batch::new(
                &geometry,
                &[unknown_texture],
                BatchKind::Scene,
                &mut MaterialTable::default(),
                |place| place < 4
            )
            .is_ok()
        );
        assert!(
            Batch::new(
                &geometry,
                &[],
                BatchKind::Scene,
                &mut MaterialTable::default(),
                |place| place < 1
            )
            .unwrap()
            .runs
            .is_empty()
        );
    }

    #[test]
    fn each_level_of_an_instance_has_its_runs_and_the_totals_count_the_full_mesh() {
        let mesh = ObjectModel::Skip.mesh().unwrap();
        let detailed = DetailedMesh::build_model(&[mesh], ReductionSettings::default())
            .unwrap()
            .remove(0);
        assert!(detailed.levels().len() > 2);
        let mut geometry = Geometry::default();
        let handle = geometry.add(&detailed).unwrap();
        let stored: usize = detailed
            .levels()
            .iter()
            .map(|level| level.clusters().len())
            .sum();
        assert_eq!(geometry.clusters.len(), stored);

        let placed = |levels: LevelSettings, scale: f32| Instance {
            levels,
            ..instance(handle, Mat4::from_scale(Vec3::splat(scale)))
        };
        let batch = Batch::new(
            &geometry,
            &[placed(LevelSettings::default(), 2.0)],
            BatchKind::Scene,
            &mut MaterialTable::default(),
            |_| true,
        )
        .unwrap();
        let level_of = |run: &RunRecord| run.flags >> RUN_LEVEL_SHIFT;
        for (level, mesh) in detailed.levels().iter().enumerate() {
            let runs: Vec<&RunRecord> = batch
                .runs
                .iter()
                .filter(|run| level_of(run) == u32::try_from(level).unwrap())
                .collect();
            let clusters: u32 = runs.iter().map(|run| run.cluster_count).sum();
            assert_eq!(clusters as usize, mesh.clusters().len());
            let starts = runs
                .iter()
                .filter(|run| run.flags & RUN_STARTS_INSTANCE != 0)
                .count();
            assert_eq!(starts, 1);
        }
        assert_eq!(
            batch.totals.triangles,
            u64::try_from(detailed.full().triangle_count()).unwrap()
        );
        let record = batch.instances[0];
        let level_count = detailed.errors().len();
        assert_eq!(record.level_count as usize, level_count);
        assert_eq!(record.mesh_level_count as usize, detailed.levels().len());
        let errors: Vec<f32> = record.level_errors.iter().flatten().copied().collect();
        for (stored, error) in errors.iter().zip(detailed.errors()) {
            // Twice as large, twice the error.
            assert!((stored - 2.0 * error).abs() < 1e-6);
        }
        assert!(errors[level_count..].iter().all(|error| *error == 0.0));

        // `detail` multiplies the errors; `lod_count` leaves out the runs of the
        // levels the instance may not use.
        let capped = Batch::new(
            &geometry,
            &[placed(
                LevelSettings {
                    detail: 4.0,
                    lod_count: Some(2),
                    ..LevelSettings::default()
                },
                2.0,
            )],
            BatchKind::Scene,
            &mut MaterialTable::default(),
            |_| true,
        )
        .unwrap();
        let record = capped.instances[0];
        assert_eq!((record.level_count, record.mesh_level_count), (2, 2));
        assert!((record.level_errors[0][1] - 8.0 * detailed.errors()[1]).abs() < 1e-6);
        assert!(capped.runs.iter().all(|run| level_of(run) < 2));
    }
    #[test]
    fn an_instance_says_whether_it_fades_and_whether_it_may_vanish() {
        let mut geometry = Geometry::default();
        let mesh = geometry
            .add(&whole(&clustered(ObjectModel::Barrel)))
            .unwrap();
        let with = |fade, disappears| Instance {
            levels: LevelSettings {
                fade,
                disappears,
                ..LevelSettings::default()
            },
            ..instance(mesh, Mat4::from_scale(Vec3::new(0.5, 0.25, 0.25)))
        };
        let instances = [
            with(true, Disappearance::Auto),
            with(false, Disappearance::Never),
            with(true, Disappearance::Allowed),
        ];
        let mask = INSTANCE_FADES | INSTANCE_NEVER_VANISHES | INSTANCE_MAY_VANISH;
        let flags = |kind| {
            Batch::new(
                &geometry,
                &instances,
                kind,
                &mut MaterialTable::default(),
                |_| true,
            )
            .unwrap()
            .instances
            .iter()
            .map(|record| record.flags & mask)
            .collect::<Vec<u32>>()
        };
        assert_eq!(
            flags(BatchKind::Scene),
            [
                INSTANCE_FADES,
                INSTANCE_NEVER_VANISHES,
                INSTANCE_FADES | INSTANCE_MAY_VANISH
            ]
        );
        // What moves is never left out, whatever it says.
        assert_eq!(flags(BatchKind::Moving), [INSTANCE_NEVER_VANISHES; 3]);
        // The size of the model follows the scale along each of its axes:
        // the mesh of the tests measures one metre each way.
        let batch = Batch::new(
            &geometry,
            &instances,
            BatchKind::Scene,
            &mut MaterialTable::default(),
            |_| true,
        )
        .unwrap();
        assert!((batch.instances[0].model_size[0] - 0.5).abs() < 1e-6);
    }

    /// The tangent the mesh shader unpacks from a packed one.
    fn unpack_tangent(packed: u32) -> [f32; 4] {
        let unused = u32::BITS - TANGENT_COMPONENT_BITS;
        let component = |index: u32| {
            let shifted = packed << (unused - index * TANGENT_COMPONENT_BITS);
            let raw = i32::from_ne_bytes(shifted.to_ne_bytes()) >> unused;
            (f32::from(i16::try_from(raw).unwrap()) / TANGENT_COMPONENT_LARGEST).max(-1.0)
        };
        let sign = if i32::from_ne_bytes(packed.to_ne_bytes()) >> TANGENT_SIGN_SHIFT < 0 {
            -1.0
        } else {
            1.0
        };
        [component(0), component(1), component(2), sign]
    }

    #[test]
    fn tangents_survive_packing_within_a_step() {
        let step = 1.0 / TANGENT_COMPONENT_LARGEST;
        for tangent in [
            [1.0, 0.0, 0.0, 1.0],
            [-1.0, 0.0, 0.0, -1.0],
            [0.0, -1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, -1.0],
            [0.6, -0.48, 0.64, 1.0],
            [-0.267, 0.534, -0.802, -1.0],
        ] {
            let unpacked = unpack_tangent(pack_tangent(tangent));
            for (value, back) in tangent[..3].iter().zip(&unpacked[..3]) {
                assert!(
                    (value - back).abs() <= step / 2.0 + 1e-6,
                    "{tangent:?} {unpacked:?}"
                );
            }
            assert!(
                unpacked[3].to_bits() == tangent[3].to_bits(),
                "{tangent:?} {unpacked:?}"
            );
        }
        // Values beyond the unit range are clamped to it.
        assert_eq!(
            unpack_tangent(pack_tangent([2.0, -3.0, 0.0, 1.0]))[..2],
            [1.0, -1.0]
        );
    }

    #[test]
    fn colours_survive_packing_within_a_step_red_lowest() {
        let packed = pack_colour([1.0, 0.0, 0.5, 0.25]);
        assert_eq!(packed & 0xFF, 255);
        assert_eq!((packed >> 8) & 0xFF, 0);
        assert_eq!((packed >> 16) & 0xFF, 128);
        assert_eq!(packed >> 24, 64);
        assert_eq!(pack_colour(coriolis_core::mesh::UNPAINTED), u32::MAX);
        assert_eq!(pack_colour([-1.0, 2.0, 0.0, 0.0]), 0xFF00);
    }

    #[test]
    fn a_vertex_holds_its_tangent_colour_and_second_coordinates() {
        let mut geometry = Geometry::default();
        let barrel = clustered(ObjectModel::Barrel);
        geometry.add(&whole(&barrel)).unwrap();
        for (record, vertex) in geometry.vertices.iter().zip(barrel.vertices()) {
            assert_eq!(record.tangent, pack_tangent(vertex.tangent));
            assert_eq!(record.colour, pack_colour(vertex.colour));
            assert_eq!([record.uv1_u, record.uv1_v], vertex.uv1.map(f32::to_bits));
        }
        // Before step 8 a vertex took 32 bytes; it takes 48 now.
        assert_eq!(size_of::<VertexRecord>(), 48);
    }

    #[test]
    fn instances_name_their_material_and_say_when_it_is_two_sided() {
        let mut geometry = Geometry::default();
        let mesh = geometry
            .add(&whole(&clustered(ObjectModel::Barrel)))
            .unwrap();
        let red = Material::plain(Vec3::X);
        let two_sided_red = Material {
            two_sided: true,
            ..red
        };
        let wearing = |material: Material| Instance {
            material: material.into(),
            ..instance(mesh, Mat4::IDENTITY)
        };
        let mut materials = MaterialTable::starting_at(2);
        let batch = Batch::new(
            &geometry,
            &[wearing(red), wearing(two_sided_red), wearing(red)],
            BatchKind::Scene,
            &mut materials,
            |_| true,
        )
        .unwrap();
        let placed: Vec<(u32, bool)> = batch
            .instances
            .iter()
            .map(|record| (record.material, record.flags & INSTANCE_TWO_SIDED != 0))
            .collect();
        assert_eq!(placed, [(2, false), (3, true), (2, false)]);
        assert_eq!(materials.records().len(), 2);
    }
}
