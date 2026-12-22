//! The scene as hardware ray tracing sees it: one bottom-level acceleration
//! structure per mesh, built once from the full level of detail of the
//! mesh and compacted, and one top-level structure per frame in flight that
//! places them around an anchor near the camera. A frame keeps the
//! structure of its slot when nothing it places changed, refits it when
//! only instances moved, and builds it anew otherwise: when the camera
//! crosses into the square of another anchor, when instances come or go,
//! or after a number of refits in a row.
//!
//! What a ray meets is what the geometry passes draw, but for glass, which
//! is left out: it hides no sky. Surfaces cut out by their alpha are tested
//! as the geometry passes test them, by the passes that trace rays; the
//! instances that move are traced whole. Every instance names its surface:
//! its material and the corners of the triangles of its mesh, from which a
//! ray that meets it finds where on the surface it is and what colour.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use ash::vk;
use bytemuck::{Pod, Zeroable};
use coriolis_core::math::{Mat4, Vec3};

use crate::buffer::Buffer;
use crate::error::RenderError;
use crate::gpu::Gpu;
use crate::interface::{InstanceRecord, MATERIAL_CUTOUT, MaterialRecord};
use crate::renderer::{FRAMES_IN_FLIGHT, MAX_MOVING_INSTANCES};
use crate::scene::{Geometry, Instance, MeshHandle};

/// The level of detail rays meet: the full mesh, so that a wall seen at full
/// detail does not let light through at its edges where a lighter level
/// would cut a corner.
pub(crate) const TRACED_LEVEL: usize = 0;

/// Number of bits of a packed corner of a triangle of a cluster, as the
/// tables pack three in a word.
const CORNER_BITS: u32 = 8;

/// The bits of one packed corner.
const CORNER_MASK: u32 = (1 << CORNER_BITS) - 1;

/// Number of corners of a triangle.
const TRIANGLE_CORNERS: usize = 3;

/// Where each corner of a triangle is in its packed word.
const CORNER_SHIFTS: [u32; TRIANGLE_CORNERS] = [0, CORNER_BITS, 2 * CORNER_BITS];

/// Number of values of a position.
const POSITION_LANES: usize = 3;

/// Every ray meets every instance: the mask of an instance and of a ray.
pub(crate) const EVERY_RAY: u8 = 0xFF;

/// Most graphics memory one round of builds of bottom-level structures may
/// take besides what it keeps, in bytes: scratch memory and the structures
/// before they are compacted. A larger scene is built in several rounds.
const BUILD_ROUND_BYTES: vk::DeviceSize = 256 * 1024 * 1024;

/// Bytes in a mebibyte, for the log.
const BYTES_PER_MIB: f64 = 1024.0 * 1024.0;

/// Milliseconds in a second, for the log.
const MILLISECONDS_PER_SECOND: f64 = 1000.0;

/// Side of the squares of the grid the anchors of the top-level structures
/// lie on, in metres: the structure places its instances relative to the
/// node of the grid nearest the camera, and is built anew when the camera
/// comes nearer another. Far enough that walking or driving seldom crosses
/// a line, near enough that positions relative to the anchor keep the
/// precision of a millimetre.
const ANCHOR_STEP: f32 = 512.0;

/// Most refits of a top-level structure in a row before it is built anew:
/// a refit keeps the tree of the build it refits, which grows slower to
/// trace as instances move away from where it was built.
const MAX_TOP_LEVEL_REFITS: u32 = 32;

/// The triangles of one level of detail of a mesh, as a bottom-level
/// structure is built from them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TracedMesh {
    /// Every vertex of the level, in the mesh's own space.
    pub(crate) positions: Vec<[f32; POSITION_LANES]>,
    /// Three places among `positions` per triangle.
    pub(crate) indices: Vec<u32>,
    /// Where the first of `positions` is among the vertices of every mesh:
    /// what the shaders add to an index to read the vertex.
    pub(crate) first_vertex: u32,
}

impl TracedMesh {
    /// Number of its triangles.
    pub(crate) fn triangle_count(&self) -> usize {
        self.indices.len() / TRIANGLE_CORNERS
    }
}

/// The triangles of the traced level of a mesh, from the tables of the
/// geometry: none when the handle names no mesh they hold.
pub(crate) fn traced_mesh(geometry: &Geometry, mesh: MeshHandle) -> Option<TracedMesh> {
    let clusters = geometry.level_clusters(mesh, TRACED_LEVEL)?;
    let mut corners = Vec::new();
    for cluster in clusters {
        for triangle in 0..cluster.triangle_count {
            let packed = *geometry
                .cluster_triangles
                .get((cluster.first_triangle + triangle) as usize)?;
            for shift in CORNER_SHIFTS {
                let local = (packed >> shift) & CORNER_MASK;
                corners.push(
                    *geometry
                        .cluster_vertices
                        .get((cluster.first_vertex + local) as usize)?,
                );
            }
        }
    }
    let first_vertex = *corners.iter().min()?;
    let last_vertex = *corners.iter().max()?;
    let positions = geometry
        .vertices
        .get(first_vertex as usize..=last_vertex as usize)?
        .iter()
        .map(|vertex| {
            let [x, y, z, _] = vertex.position_u;
            [x, y, z]
        })
        .collect();
    Some(TracedMesh {
        positions,
        indices: corners.iter().map(|corner| corner - first_vertex).collect(),
        first_vertex,
    })
}

/// How one placed mesh enters the top-level structure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TracedInstance {
    pub(crate) mesh: MeshHandle,
    pub(crate) world_from_local: Mat4,
    /// The place of its material in the table of the frame.
    pub(crate) material: u32,
    /// Whether it is cut out by its alpha, which the shaders then test hit
    /// by hit; otherwise it is opaque.
    pub(crate) is_cut_out: bool,
}

/// A surface the rays meet, as the shaders read it: the material of its
/// instance, then the place of the first corner of its mesh among the
/// traced corners.
pub(crate) type SurfaceRecord = [u32; 2];

/// What the rays meet of a scene: the instances that enter the top-level
/// structure.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct TracedScene {
    pub(crate) instances: Vec<TracedInstance>,
}

impl TracedScene {
    /// What the rays meet of the scene `instances`, whose records the
    /// renderer drew up with `materials`: glass is left out, and the
    /// instances whose material is cut out by its alpha are marked so.
    pub(crate) fn new(
        instances: &[Instance],
        records: &[InstanceRecord],
        materials: &[MaterialRecord],
    ) -> Self {
        let instances = instances
            .iter()
            .zip(records)
            .filter(|(instance, _)| !instance.material.is_transparent())
            .map(|(instance, record)| {
                let flags = materials
                    .get(record.material as usize)
                    .map_or(0, |material| material.flags);
                TracedInstance {
                    mesh: instance.mesh,
                    world_from_local: instance.world_from_local,
                    material: record.material,
                    is_cut_out: flags & MATERIAL_CUTOUT != 0,
                }
            })
            .collect();
        Self { instances }
    }
}

/// What multiplies the light each of `instances` the rays meet emits, for
/// the probes, in the order the rays know them by: 0 for one whose emissive
/// does not bounce. Kept apart from what the rays meet, so that a lamp
/// switched on or off leaves the structures as they are.
fn glows(instances: &[Instance]) -> impl Iterator<Item = f32> + '_ {
    instances
        .iter()
        .filter(|instance| !instance.material.is_transparent())
        .map(|instance| {
            if instance.emissive_bounces {
                instance.emissive
            } else {
                0.0
            }
        })
}

/// The instances that move in a frame as the rays meet them, `records`
/// those the renderer drew up for them in the same order: whole, glass
/// left out.
pub(crate) fn moving_traced<'a>(
    instances: &'a [Instance],
    records: &'a [InstanceRecord],
) -> impl Iterator<Item = TracedInstance> + 'a {
    instances
        .iter()
        .zip(records)
        .filter(|(instance, _)| !instance.material.is_transparent())
        .map(|(instance, record)| TracedInstance {
            mesh: instance.mesh,
            world_from_local: instance.world_from_local,
            material: record.material,
            is_cut_out: false,
        })
}

/// The corners of the traced triangles of meshes, one mesh after the other,
/// and where those of each mesh start.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct TracedCorners {
    /// Three places among the vertices of every mesh per traced triangle.
    pub(crate) corners: Vec<u32>,
    /// Where the corners of each mesh start among them, by the place of its
    /// mesh.
    pub(crate) first_corners: HashMap<usize, u32>,
}

impl TracedCorners {
    /// Adds the corners of `mesh`, traced as `traced`, unless it has them.
    pub(crate) fn add(&mut self, mesh: MeshHandle, traced: &TracedMesh) -> Result<(), RenderError> {
        if self.first_corners.contains_key(&mesh.place()) {
            return Ok(());
        }
        let first = place_of(self.corners.len())?;
        self.corners.extend(
            traced
                .indices
                .iter()
                .map(|index| index + traced.first_vertex),
        );
        self.first_corners.insert(mesh.place(), first);
        Ok(())
    }

    /// The surface the shaders read for `traced`.
    pub(crate) fn surface(&self, traced: &TracedInstance) -> Result<SurfaceRecord, RenderError> {
        let first = self
            .first_corners
            .get(&traced.mesh.place())
            .ok_or(RenderError::UnknownHandle)?;
        Ok([traced.material, *first])
    }
}

/// One instance of a top-level structure, as Vulkan's
/// `VkAccelerationStructureInstanceKHR` lays it out.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct TopLevelInstance {
    /// The first three rows of the matrix that places the mesh, row by row.
    pub(crate) transform: [f32; 12],
    /// The custom index the shaders read, in the low 24 bits, then the mask
    /// of the rays that meet it.
    pub(crate) custom_index_and_mask: u32,
    /// The offset of its hit shaders, unused, then its flags.
    pub(crate) offset_and_flags: u32,
    /// The address of its bottom-level structure.
    pub(crate) structure: u64,
}

const _: () =
    assert!(size_of::<TopLevelInstance>() == size_of::<vk::AccelerationStructureInstanceKHR>());

/// Number of bits the mask and the flags of an instance are shifted by.
const HIGH_BYTE_SHIFT: u32 = 24;

/// The bits of the custom index of an instance, below its mask.
const LOW_BITS_MASK: u32 = (1 << HIGH_BYTE_SHIFT) - 1;

impl TopLevelInstance {
    /// The instance of `traced`, whose bottom-level structure is at
    /// `structure`, placed relative to `anchor`, from which the shaders
    /// trace, its custom index the place of its surface: an instance cut
    /// out by its alpha is tested hit by hit, the others are opaque.
    pub(crate) fn new(
        traced: &TracedInstance,
        (structure, surface): (u64, u32),
        anchor: Vec3,
    ) -> Self {
        let matrix = traced.world_from_local;
        let translation = matrix.w_axis.truncate() - anchor;
        let mut transform = [0.0; 12];
        for (row, values) in transform.chunks_exact_mut(4).enumerate() {
            values[0] = matrix.x_axis[row];
            values[1] = matrix.y_axis[row];
            values[2] = matrix.z_axis[row];
            values[3] = translation[row];
        }
        let flags = if traced.is_cut_out {
            vk::GeometryInstanceFlagsKHR::FORCE_NO_OPAQUE
        } else {
            vk::GeometryInstanceFlagsKHR::FORCE_OPAQUE
        };
        let flags = flags | vk::GeometryInstanceFlagsKHR::TRIANGLE_FACING_CULL_DISABLE;
        Self {
            transform,
            custom_index_and_mask: surface & LOW_BITS_MASK
                | u32::from(EVERY_RAY) << HIGH_BYTE_SHIFT,
            offset_and_flags: flags.as_raw() << HIGH_BYTE_SHIFT,
            structure,
        }
    }
}

/// Rounds `value` up to a multiple of `alignment`, a power of two.
fn aligned(value: vk::DeviceSize, alignment: vk::DeviceSize) -> vk::DeviceSize {
    value.next_multiple_of(alignment.max(1))
}

/// A place in a table the shaders read.
fn place_of(count: usize) -> Result<u32, RenderError> {
    u32::try_from(count).map_err(|_| RenderError::ResourceTooLarge)
}

/// A size in bytes as Vulkan counts it.
fn device_size(bytes: usize) -> Result<vk::DeviceSize, RenderError> {
    vk::DeviceSize::try_from(bytes).map_err(|_| RenderError::ResourceTooLarge)
}

/// An acceleration structure and the memory that holds it.
struct Structure {
    gpu: Arc<Gpu>,
    handle: vk::AccelerationStructureKHR,
    /// The memory that holds it, which it outlives.
    _buffer: Buffer,
    /// Where it is in the graphics card's address space.
    address: u64,
}

impl Structure {
    /// Creates an empty structure of `kind` of `size` bytes.
    fn new(
        gpu: &Arc<Gpu>,
        name: &str,
        kind: vk::AccelerationStructureTypeKHR,
        size: vk::DeviceSize,
    ) -> Result<Self, RenderError> {
        let buffer = Buffer::new(
            gpu,
            name,
            usize::try_from(size).map_err(|_| RenderError::ResourceTooLarge)?,
            vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            gpu_allocator::MemoryLocation::GpuOnly,
        )?;
        let create_info = vk::AccelerationStructureCreateInfoKHR::default()
            .buffer(buffer.handle())
            .size(size)
            .ty(kind);
        // SAFETY: the buffer belongs to this device, was created for storing
        // acceleration structures and holds `size` bytes from its start.
        let handle = unsafe {
            gpu.acceleration_loader
                .create_acceleration_structure(&create_info, None)?
        };
        let address_info =
            vk::AccelerationStructureDeviceAddressInfoKHR::default().acceleration_structure(handle);
        // SAFETY: the structure was just created from this device.
        let address = unsafe {
            gpu.acceleration_loader
                .get_acceleration_structure_device_address(&address_info)
        };
        Ok(Self {
            gpu: Arc::clone(gpu),
            handle,
            _buffer: buffer,
            address,
        })
    }
}

impl Drop for Structure {
    fn drop(&mut self) {
        // SAFETY: the structure belongs to this device and the renderer waits
        // for the device to be idle before dropping resources; its buffer is
        // dropped after it.
        unsafe {
            self.gpu
                .acceleration_loader
                .destroy_acceleration_structure(self.handle, None);
        }
    }
}

/// A query pool that reads back the sizes structures compact to.
struct SizeQueries {
    gpu: Arc<Gpu>,
    handle: vk::QueryPool,
}

impl SizeQueries {
    fn new(gpu: &Arc<Gpu>, count: u32) -> Result<Self, RenderError> {
        let create_info = vk::QueryPoolCreateInfo::default()
            .query_type(vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR)
            .query_count(count);
        // SAFETY: the device is alive and has the extension of the query type.
        let handle = unsafe { gpu.device.create_query_pool(&create_info, None)? };
        Ok(Self {
            gpu: Arc::clone(gpu),
            handle,
        })
    }
}

impl Drop for SizeQueries {
    fn drop(&mut self) {
        // SAFETY: the pool belongs to this device and is only dropped once the
        // commands that wrote it are done.
        unsafe { self.gpu.device.destroy_query_pool(self.handle, None) };
    }
}

/// What building the bottom-level structures of a scene took.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct BuildFigures {
    meshes: usize,
    triangles: usize,
    /// Graphics memory of the structures before and after compaction, in
    /// bytes.
    built_bytes: vk::DeviceSize,
    compacted_bytes: vk::DeviceSize,
}

/// The triangles of one bottom-level structure as a build reads them.
fn triangles_geometry(
    vertices: vk::DeviceAddress,
    indices: vk::DeviceAddress,
    mesh: &TracedMesh,
) -> Result<vk::AccelerationStructureGeometryKHR<'static>, RenderError> {
    let last_vertex = place_of(mesh.positions.len().saturating_sub(1))?;
    let triangles = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
        .vertex_format(vk::Format::R32G32B32_SFLOAT)
        .vertex_data(vk::DeviceOrHostAddressConstKHR {
            device_address: vertices,
        })
        .vertex_stride(device_size(size_of::<[f32; POSITION_LANES]>())?)
        .max_vertex(last_vertex)
        .index_type(vk::IndexType::UINT32)
        .index_data(vk::DeviceOrHostAddressConstKHR {
            device_address: indices,
        });
    Ok(vk::AccelerationStructureGeometryKHR::default()
        .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
        .geometry(vk::AccelerationStructureGeometryDataKHR { triangles })
        .flags(vk::GeometryFlagsKHR::OPAQUE))
}

/// How a bottom-level structure is built: once, fast to trace, compacted
/// afterwards.
fn bottom_level_info<'a>(
    geometry: &'a vk::AccelerationStructureGeometryKHR<'static>,
) -> vk::AccelerationStructureBuildGeometryInfoKHR<'a> {
    vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
        .flags(
            vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE
                | vk::BuildAccelerationStructureFlagsKHR::ALLOW_COMPACTION,
        )
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .geometries(std::slice::from_ref(geometry))
}

/// The positions and indices of `meshes` in graphics memory, one mesh
/// after the other, and the triangles of each as a build reads them.
struct BuildInputs {
    _positions: Buffer,
    _indices: Buffer,
    geometries: Vec<vk::AccelerationStructureGeometryKHR<'static>>,
}

impl BuildInputs {
    fn new(
        gpu: &Arc<Gpu>,
        pool: vk::CommandPool,
        meshes: &[(MeshHandle, TracedMesh)],
    ) -> Result<Self, RenderError> {
        let positions: Vec<[f32; POSITION_LANES]> = meshes
            .iter()
            .flat_map(|(_, mesh)| mesh.positions.iter().copied())
            .collect();
        let indices: Vec<u32> = meshes
            .iter()
            .flat_map(|(_, mesh)| mesh.indices.iter().copied())
            .collect();
        let input = vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        let upload = |name, bytes: &[u8]| Buffer::device_local(gpu, pool, name, bytes, input);
        let positions = upload("traced positions", bytemuck::cast_slice(&positions))?;
        let indices = upload("traced indices", bytemuck::cast_slice(&indices))?;
        let mut geometries = Vec::with_capacity(meshes.len());
        let (mut vertex_address, mut index_address) =
            (positions.device_address(), indices.device_address());
        for (_, mesh) in meshes {
            geometries.push(triangles_geometry(vertex_address, index_address, mesh)?);
            vertex_address += device_size(size_of_val(mesh.positions.as_slice()))?;
            index_address += device_size(size_of_val(mesh.indices.as_slice()))?;
        }
        Ok(Self {
            _positions: positions,
            _indices: indices,
            geometries,
        })
    }
}

/// Builds and compacts the bottom-level structures of `meshes`, blocking
/// until they are done, in one round: what they take before compaction
/// must fit in [`BUILD_ROUND_BYTES`] unless there is one mesh.
fn build_round(
    gpu: &Arc<Gpu>,
    pool: vk::CommandPool,
    meshes: &[(MeshHandle, TracedMesh)],
    figures: &mut BuildFigures,
) -> Result<Vec<(MeshHandle, Structure)>, RenderError> {
    let inputs = BuildInputs::new(gpu, pool, meshes)?;
    let mut built = Vec::with_capacity(meshes.len());
    let mut scratch_offsets = Vec::with_capacity(meshes.len());
    let mut scratch_bytes = 0;
    for ((_, mesh), geometry) in meshes.iter().zip(&inputs.geometries) {
        let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
        // SAFETY: the geometry describes buffers of this device, and the
        // count is that of its triangles.
        unsafe {
            gpu.acceleration_loader
                .get_acceleration_structure_build_sizes(
                    vk::AccelerationStructureBuildTypeKHR::DEVICE,
                    &bottom_level_info(geometry),
                    &[place_of(mesh.triangle_count())?],
                    &mut sizes,
                );
        }
        built.push(Structure::new(
            gpu,
            "bottom-level structure, built",
            vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL,
            sizes.acceleration_structure_size,
        )?);
        figures.built_bytes += sizes.acceleration_structure_size;
        scratch_offsets.push(scratch_bytes);
        scratch_bytes += aligned(sizes.build_scratch_size, gpu.scratch_alignment);
    }
    let scratch = Buffer::new(
        gpu,
        "bottom-level scratch",
        usize::try_from(scratch_bytes + gpu.scratch_alignment)
            .map_err(|_| RenderError::ResourceTooLarge)?,
        vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
        gpu_allocator::MemoryLocation::GpuOnly,
    )?;
    let scratch_start = aligned(scratch.device_address(), gpu.scratch_alignment);
    let infos: Vec<_> = inputs
        .geometries
        .iter()
        .zip(&built)
        .zip(&scratch_offsets)
        .map(|((geometry, structure), offset)| {
            bottom_level_info(geometry)
                .dst_acceleration_structure(structure.handle)
                .scratch_data(vk::DeviceOrHostAddressKHR {
                    device_address: scratch_start + offset,
                })
        })
        .collect();
    let ranges: Vec<[vk::AccelerationStructureBuildRangeInfoKHR; 1]> = meshes
        .iter()
        .map(|(_, mesh)| {
            Ok([vk::AccelerationStructureBuildRangeInfoKHR::default()
                .primitive_count(place_of(mesh.triangle_count())?)])
        })
        .collect::<Result<_, RenderError>>()?;
    let range_slices: Vec<&[vk::AccelerationStructureBuildRangeInfoKHR]> =
        ranges.iter().map(<[_; 1]>::as_slice).collect();
    let compacted_sizes = build_and_measure(gpu, pool, &infos, &range_slices, &built)?;
    let compacted = compact(gpu, pool, meshes, &built, &compacted_sizes, figures)?;
    figures.meshes += meshes.len();
    figures.triangles += meshes
        .iter()
        .map(|(_, mesh)| mesh.triangle_count())
        .sum::<usize>();
    Ok(compacted)
}

/// Runs the builds of `infos` over `ranges` into the structures `built`,
/// blocking until they are done, and gives the size each compacts to.
fn build_and_measure(
    gpu: &Arc<Gpu>,
    pool: vk::CommandPool,
    infos: &[vk::AccelerationStructureBuildGeometryInfoKHR<'_>],
    ranges: &[&[vk::AccelerationStructureBuildRangeInfoKHR]],
    built: &[Structure],
) -> Result<Vec<vk::DeviceSize>, RenderError> {
    let handles: Vec<vk::AccelerationStructureKHR> =
        built.iter().map(|structure| structure.handle).collect();
    let count = place_of(handles.len())?;
    let queries = SizeQueries::new(gpu, count)?;
    gpu.run_commands(pool, |commands| {
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope; every structure, buffer and address belongs to this device
        // and outlives the commands, which are waited for; each build has
        // its own part of the scratch memory, and the barrier makes the
        // builds visible to the query of their compacted sizes.
        unsafe {
            gpu.device
                .cmd_reset_query_pool(commands, queries.handle, 0, count);
            gpu.acceleration_loader
                .cmd_build_acceleration_structures(commands, infos, ranges);
            gpu.device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR,
                vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::ACCELERATION_STRUCTURE_WRITE_KHR)
                    .dst_access_mask(vk::AccessFlags::ACCELERATION_STRUCTURE_READ_KHR)],
                &[],
                &[],
            );
            gpu.acceleration_loader
                .cmd_write_acceleration_structures_properties(
                    commands,
                    &handles,
                    vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR,
                    queries.handle,
                    0,
                );
        }
    })?;
    let mut compacted_sizes = vec![0; handles.len()];
    // SAFETY: the pool holds `count` queries, all written by the commands
    // just waited for, as 64-bit values.
    unsafe {
        gpu.device.get_query_pool_results(
            queries.handle,
            0,
            &mut compacted_sizes,
            vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT,
        )?;
    }
    Ok(compacted_sizes)
}

/// Copies each structure of `built` into one of the size it compacts to,
/// blocking until the copies are done.
fn compact(
    gpu: &Arc<Gpu>,
    pool: vk::CommandPool,
    meshes: &[(MeshHandle, TracedMesh)],
    built: &[Structure],
    compacted_sizes: &[vk::DeviceSize],
    figures: &mut BuildFigures,
) -> Result<Vec<(MeshHandle, Structure)>, RenderError> {
    let mut compacted = Vec::with_capacity(meshes.len());
    for ((mesh, _), size) in meshes.iter().zip(compacted_sizes) {
        compacted.push((
            *mesh,
            Structure::new(
                gpu,
                "bottom-level structure",
                vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL,
                *size,
            )?,
        ));
        figures.compacted_bytes += *size;
    }
    gpu.run_commands(pool, |commands| {
        for (source, (_, target)) in built.iter().zip(&compacted) {
            let copy = vk::CopyAccelerationStructureInfoKHR::default()
                .src(source.handle)
                .dst(target.handle)
                .mode(vk::CopyAccelerationStructureModeKHR::COMPACT);
            // SAFETY: both structures belong to this device, the source is
            // built and the target holds its compacted size.
            unsafe {
                gpu.acceleration_loader
                    .cmd_copy_acceleration_structure(commands, &copy);
            }
        }
    })?;
    Ok(compacted)
}

/// The rounds `meshes` are built in: as many in a row as fit in
/// [`BUILD_ROUND_BYTES`] by the measure of `bytes`, at least one per
/// round.
fn build_rounds<T>(meshes: &[T], bytes: impl Fn(&T) -> vk::DeviceSize) -> Vec<&[T]> {
    let mut rounds = Vec::new();
    let (mut start, mut taken) = (0, 0);
    for (place, mesh) in meshes.iter().enumerate() {
        let size = bytes(mesh);
        if place > start && taken + size > BUILD_ROUND_BYTES {
            rounds.push(&meshes[start..place]);
            (start, taken) = (place, 0);
        }
        taken += size;
    }
    if start < meshes.len() {
        rounds.push(&meshes[start..]);
    }
    rounds
}

/// A bound of what building a mesh takes before compaction, in bytes: its
/// structure and its scratch memory, each at most a few times its input.
fn round_bytes(mesh: &(MeshHandle, TracedMesh)) -> vk::DeviceSize {
    /// What a build takes per byte of its input, generously.
    const BYTES_PER_INPUT_BYTE: vk::DeviceSize = 8;
    let input = size_of_val(mesh.1.positions.as_slice()) + size_of_val(mesh.1.indices.as_slice());
    vk::DeviceSize::try_from(input).map_or(vk::DeviceSize::MAX, |input| {
        input.saturating_mul(BYTES_PER_INPUT_BYTE)
    })
}

/// The anchor a camera at `camera` traces from: the node of the grid of
/// [`ANCHOR_STEP`] nearest it.
fn anchor_of(camera: Vec3) -> Vec3 {
    (camera / ANCHOR_STEP).round() * ANCHOR_STEP
}

/// What a top-level structure was last built or refitted from.
#[derive(Debug, Clone, PartialEq)]
struct BuiltTopLevel {
    /// What its instances are placed relative to.
    anchor: Vec3,
    /// Its instances.
    records: Vec<TopLevelInstance>,
    /// Number of refits since it was last built.
    refits: u32,
}

/// What a frame does with the top-level structure of its slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TopLevelWork {
    /// It keeps it: nothing it places changed.
    Keep,
    /// It refits it: the same instances, some of them moved.
    Refit,
    /// It builds it anew.
    Build,
}

/// What a frame whose instances are `records`, placed relative to
/// `anchor`, does with a top-level structure last made from `built`.
fn top_level_work(
    built: Option<&BuiltTopLevel>,
    anchor: Vec3,
    records: &[TopLevelInstance],
) -> TopLevelWork {
    let Some(built) = built else {
        return TopLevelWork::Build;
    };
    if built.anchor != anchor || built.records.len() != records.len() {
        return TopLevelWork::Build;
    }
    if built.records == records {
        return TopLevelWork::Keep;
    }
    let same_instances = built.records.iter().zip(records).all(|(before, now)| {
        before.structure == now.structure
            && before.custom_index_and_mask == now.custom_index_and_mask
            && before.offset_and_flags == now.offset_and_flags
    });
    if same_instances && built.refits < MAX_TOP_LEVEL_REFITS {
        TopLevelWork::Refit
    } else {
        TopLevelWork::Build
    }
}

/// The top-level structure of one frame in flight and what it is built
/// from.
struct TopLevel {
    /// The instances, written by the CPU when they change.
    instances: Buffer,
    /// The surfaces the instances name, by their custom index, written by
    /// the CPU when they change.
    surfaces: Buffer,
    /// What `surfaces` holds.
    written_surfaces: Vec<SurfaceRecord>,
    /// What multiplies the light those surfaces emit for the probes,
    /// likewise.
    glows: Buffer,
    /// What `glows` holds.
    written_glows: Vec<f32>,
    structure: Structure,
    scratch: Buffer,
    /// Most instances it holds.
    capacity: u32,
    /// What it was last built or refitted from; none before its first
    /// build, or once a bottom-level structure it may name changed.
    built: Option<BuiltTopLevel>,
    /// What the frame of the slot does with it.
    work: TopLevelWork,
    /// Where the camera of the frame is from its anchor.
    camera_offset: Vec3,
}

impl TopLevel {
    fn new(gpu: &Arc<Gpu>, capacity: u32) -> Result<Self, RenderError> {
        let instances = Buffer::cpu_writable(
            gpu,
            "top-level instances",
            capacity.max(1) as usize * size_of::<TopLevelInstance>(),
            vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
        )?;
        let surfaces = Buffer::cpu_writable(
            gpu,
            "traced surfaces",
            capacity.max(1) as usize * size_of::<SurfaceRecord>(),
            vk::BufferUsageFlags::STORAGE_BUFFER,
        )?;
        let glows = Buffer::cpu_writable(
            gpu,
            "traced glows",
            capacity.max(1) as usize * size_of::<f32>(),
            vk::BufferUsageFlags::STORAGE_BUFFER,
        )?;
        let geometry = instances_geometry(instances.device_address());
        let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
        // SAFETY: the geometry describes a buffer of this device that holds
        // `capacity` instances. A refit needs no more scratch memory than a
        // build on the cards seen so far, but takes the larger all the same.
        unsafe {
            gpu.acceleration_loader
                .get_acceleration_structure_build_sizes(
                    vk::AccelerationStructureBuildTypeKHR::DEVICE,
                    &top_level_info(&geometry),
                    &[capacity],
                    &mut sizes,
                );
        }
        let structure = Structure::new(
            gpu,
            "top-level structure",
            vk::AccelerationStructureTypeKHR::TOP_LEVEL,
            sizes.acceleration_structure_size,
        )?;
        let scratch_size = sizes.build_scratch_size.max(sizes.update_scratch_size);
        let scratch = Buffer::new(
            gpu,
            "top-level scratch",
            usize::try_from(scratch_size + gpu.scratch_alignment)
                .map_err(|_| RenderError::ResourceTooLarge)?,
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            gpu_allocator::MemoryLocation::GpuOnly,
        )?;
        Ok(Self {
            instances,
            surfaces,
            written_surfaces: Vec::new(),
            glows,
            written_glows: Vec::new(),
            structure,
            scratch,
            capacity,
            built: None,
            work: TopLevelWork::Build,
            camera_offset: Vec3::ZERO,
        })
    }
}

/// The instances of a top-level structure, as a build reads them from the
/// buffer at `address`.
fn instances_geometry(address: vk::DeviceAddress) -> vk::AccelerationStructureGeometryKHR<'static> {
    let instances = vk::AccelerationStructureGeometryInstancesDataKHR::default()
        .array_of_pointers(false)
        .data(vk::DeviceOrHostAddressConstKHR {
            device_address: address,
        });
    vk::AccelerationStructureGeometryKHR::default()
        .geometry_type(vk::GeometryTypeKHR::INSTANCES)
        .geometry(vk::AccelerationStructureGeometryDataKHR { instances })
}

/// How a top-level structure is built: fast to trace, and so that it may
/// be refitted.
fn top_level_info<'a>(
    geometry: &'a vk::AccelerationStructureGeometryKHR<'static>,
) -> vk::AccelerationStructureBuildGeometryInfoKHR<'a> {
    vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::TOP_LEVEL)
        .flags(
            vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE
                | vk::BuildAccelerationStructureFlagsKHR::ALLOW_UPDATE,
        )
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .geometries(std::slice::from_ref(geometry))
}

/// The acceleration structures of the scene and of what moves.
pub(crate) struct Acceleration {
    gpu: Arc<Gpu>,
    /// The bottom-level structure of every mesh traced so far, with its
    /// mesh, by the place of its mesh.
    bottom_levels: HashMap<usize, (MeshHandle, Structure)>,
    /// What the rays meet of the scene.
    scene: TracedScene,
    /// What multiplies the light its instances emit, for the probes.
    scene_glows: Vec<f32>,
    /// The corners of the meshes of every bottom-level structure, and where
    /// those of each mesh start.
    traced_corners: TracedCorners,
    /// The same in graphics memory; a word when there are none, which no
    /// instance names.
    corners: Buffer,
    /// Counts the changes of what the shaders that trace rays are bound to:
    /// the corners, or the structures of the frames in flight and their
    /// surfaces.
    generation: u64,
    /// One per frame in flight.
    top_levels: Vec<TopLevel>,
    /// Most instances that move in a frame.
    moving_capacity: usize,
}

impl Acceleration {
    /// Creates the structures of an empty scene, for every frame in flight.
    pub(crate) fn new(gpu: &Arc<Gpu>, upload_pool: vk::CommandPool) -> Result<Self, RenderError> {
        let traced_corners = TracedCorners::default();
        let corners = upload_corners(gpu, upload_pool, &traced_corners)?;
        let mut acceleration = Self {
            gpu: Arc::clone(gpu),
            bottom_levels: HashMap::new(),
            scene: TracedScene::default(),
            scene_glows: Vec::new(),
            traced_corners,
            corners,
            generation: 0,
            top_levels: Vec::with_capacity(FRAMES_IN_FLIGHT),
            moving_capacity: MAX_MOVING_INSTANCES,
        };
        for _ in 0..FRAMES_IN_FLIGHT {
            acceleration
                .top_levels
                .push(TopLevel::new(gpu, place_of(MAX_MOVING_INSTANCES)?)?);
        }
        Ok(acceleration)
    }

    /// Takes the scene `instances`, whose records the renderer drew up with
    /// `materials`, and forgets the structures of the meshes the geometry no
    /// longer holds. A scene the rays meet as they met the last one, as when
    /// only the tint or the emissive light of an instance changed, keeps
    /// every structure as it is. No frame may still be drawing.
    pub(crate) fn set_scene(
        &mut self,
        geometry: &Geometry,
        upload_pool: vk::CommandPool,
        instances: &[Instance],
        records: &[InstanceRecord],
        materials: &[MaterialRecord],
    ) -> Result<(), RenderError> {
        let kept = self.bottom_levels.len();
        self.bottom_levels
            .retain(|_, (mesh, _)| geometry.holds(*mesh));
        if self.bottom_levels.len() < kept {
            // The corners of the meshes forgotten go with them.
            let mut traced_corners = TracedCorners::default();
            for (mesh, _) in self.bottom_levels.values() {
                let traced = traced_mesh(geometry, *mesh).ok_or(RenderError::UnknownHandle)?;
                traced_corners.add(*mesh, &traced)?;
            }
            self.replace_corners(upload_pool, traced_corners)?;
        }
        self.scene_glows = glows(instances).collect();
        let scene = TracedScene::new(instances, records, materials);
        if scene == self.scene {
            return Ok(());
        }
        self.scene = scene;
        tracing::info!(
            "the rays meet {} of the {} instances of the scene, {} of them cut out by their alpha; \
             the others are glass",
            self.scene.instances.len(),
            instances.len(),
            self.scene
                .instances
                .iter()
                .filter(|traced| traced.is_cut_out)
                .count(),
        );
        let capacity = place_of(self.scene.instances.len() + self.moving_capacity)?;
        if self.top_levels.iter().any(|top| top.capacity < capacity) {
            for top in &mut self.top_levels {
                *top = TopLevel::new(&self.gpu, capacity)?;
            }
            self.generation += 1;
        }
        self.forget_top_levels();
        Ok(())
    }

    /// Puts `traced_corners` in the place of the corners, in graphics memory
    /// too, once every frame in flight is done with the ones it replaces.
    fn replace_corners(
        &mut self,
        upload_pool: vk::CommandPool,
        traced_corners: TracedCorners,
    ) -> Result<(), RenderError> {
        // SAFETY: the device is alive. Waiting makes it safe to replace the
        // table the frames in flight trace with.
        unsafe { self.gpu.device.device_wait_idle()? };
        self.corners = upload_corners(&self.gpu, upload_pool, &traced_corners)?;
        self.traced_corners = traced_corners;
        self.generation += 1;
        Ok(())
    }

    /// Counts the changes of what the shaders that trace rays are bound to:
    /// when it moved since they were last bound, every frame in flight is
    /// done and they are to be bound again through [`Acceleration::traced`].
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Has every top-level structure built anew by the next frame of its
    /// slot: a bottom-level structure it names may have been freed, and
    /// another made at its address.
    fn forget_top_levels(&mut self) {
        for top in &mut self.top_levels {
            top.built = None;
        }
    }

    /// Builds the bottom-level structures the scene and `moving` need and
    /// do not have yet, blocking until they are built.
    pub(crate) fn prepare(
        &mut self,
        geometry: &Geometry,
        upload_pool: vk::CommandPool,
        moving: &[Instance],
    ) -> Result<(), RenderError> {
        let mut missing: Vec<MeshHandle> = Vec::new();
        let needed = self.scene.instances.iter().map(|traced| traced.mesh).chain(
            moving
                .iter()
                .filter(|instance| !instance.material.is_transparent())
                .map(|instance| instance.mesh),
        );
        for mesh in needed {
            if !self.bottom_levels.contains_key(&mesh.place()) && !missing.contains(&mesh) {
                missing.push(mesh);
            }
        }
        if missing.is_empty() {
            return Ok(());
        }
        let started = Instant::now();
        let meshes: Vec<(MeshHandle, TracedMesh)> = missing
            .into_iter()
            .map(|mesh| {
                traced_mesh(geometry, mesh)
                    .map(|traced| (mesh, traced))
                    .ok_or(RenderError::UnknownHandle)
            })
            .collect::<Result<_, _>>()?;
        let mut figures = BuildFigures::default();
        for round in build_rounds(&meshes, round_bytes) {
            for (mesh, structure) in build_round(&self.gpu, upload_pool, round, &mut figures)? {
                self.bottom_levels.insert(mesh.place(), (mesh, structure));
            }
        }
        let mut traced_corners = self.traced_corners.clone();
        for (mesh, traced) in &meshes {
            traced_corners.add(*mesh, traced)?;
        }
        self.replace_corners(upload_pool, traced_corners)?;
        self.forget_top_levels();
        #[expect(
            clippy::cast_precision_loss,
            reason = "sizes in bytes shown to a tenth of a mebibyte"
        )]
        let mebibytes = |bytes: vk::DeviceSize| bytes as f64 / BYTES_PER_MIB;
        tracing::info!(
            "built the acceleration structures of {} meshes, {} triangles, in {:.0} ms: \
             {:.1} MiB once compacted ({:.1} MiB as built)",
            figures.meshes,
            figures.triangles,
            started.elapsed().as_secs_f64() * MILLISECONDS_PER_SECOND,
            mebibytes(figures.compacted_bytes),
            mebibytes(figures.built_bytes),
        );
        Ok(())
    }

    /// Works out what the frame of `slot` does with its top-level structure,
    /// and writes its instances when it changes them: those of the scene,
    /// then those of `moving`, whose records the renderer drew up as
    /// `moving_records`, all placed relative to the anchor of the camera at
    /// `camera`; and the surfaces they name, and what those emit, when they
    /// change. The GPU must
    /// be done with the slot's last frame, and [`Acceleration::prepare`]
    /// must have seen `moving`.
    pub(crate) fn write_instances(
        &mut self,
        slot: usize,
        camera: Vec3,
        (moving, moving_records): (&[Instance], &[InstanceRecord]),
    ) -> Result<(), RenderError> {
        let anchor = anchor_of(camera);
        let count = self.scene.instances.len() + moving.len();
        let mut records = Vec::with_capacity(count);
        let mut surfaces = Vec::with_capacity(count);
        for traced in self
            .scene
            .instances
            .iter()
            .copied()
            .chain(moving_traced(moving, moving_records))
        {
            let (_, structure) = self
                .bottom_levels
                .get(&traced.mesh.place())
                .ok_or(RenderError::UnknownHandle)?;
            let surface = place_of(surfaces.len())?;
            surfaces.push(self.traced_corners.surface(&traced)?);
            records.push(TopLevelInstance::new(
                &traced,
                (structure.address, surface),
                anchor,
            ));
        }
        let top = self
            .top_levels
            .get_mut(slot)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        if place_of(records.len())? > top.capacity {
            return Err(RenderError::TooManyMovingInstances);
        }
        if surfaces != top.written_surfaces {
            if !surfaces.is_empty() {
                top.surfaces.write(bytemuck::cast_slice(&surfaces))?;
            }
            top.written_surfaces = surfaces;
        }
        let glows: Vec<f32> = self
            .scene_glows
            .iter()
            .copied()
            .chain(glows(moving))
            .collect();
        if glows != top.written_glows {
            if !glows.is_empty() {
                top.glows.write(bytemuck::cast_slice(&glows))?;
            }
            top.written_glows = glows;
        }
        top.camera_offset = camera - anchor;
        top.work = top_level_work(top.built.as_ref(), anchor, &records);
        let refits = match (top.work, &top.built) {
            (TopLevelWork::Keep, _) => return Ok(()),
            (TopLevelWork::Refit, Some(built)) => built.refits + 1,
            _ => 0,
        };
        if !records.is_empty() {
            top.instances.write(bytemuck::cast_slice(&records))?;
        }
        top.built = Some(BuiltTopLevel {
            anchor,
            records,
            refits,
        });
        Ok(())
    }

    /// Where the camera of the frame of `slot` is from the anchor its
    /// top-level structure places the instances around: what the shaders
    /// add to a position relative to the camera to trace from it.
    pub(crate) fn camera_offset(&self, slot: usize) -> Vec3 {
        self.top_levels
            .get(slot)
            .map_or(Vec3::ZERO, |top| top.camera_offset)
    }

    /// Records the build or the refit of the top-level structure of the
    /// frame of `slot`, when it has one, outside a rendering scope, and
    /// makes it ready for the compute shaders that trace rays.
    pub(crate) fn record_build(
        &self,
        commands: vk::CommandBuffer,
        slot: usize,
    ) -> Result<(), RenderError> {
        let top = self
            .top_levels
            .get(slot)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        let count = top.built.as_ref().map_or(0, |built| built.records.len());
        let mode = match top.work {
            TopLevelWork::Keep => return Ok(()),
            TopLevelWork::Refit => vk::BuildAccelerationStructureModeKHR::UPDATE,
            TopLevelWork::Build => vk::BuildAccelerationStructureModeKHR::BUILD,
        };
        let source = if mode == vk::BuildAccelerationStructureModeKHR::UPDATE {
            top.structure.handle
        } else {
            vk::AccelerationStructureKHR::null()
        };
        let geometry = instances_geometry(top.instances.device_address());
        let info = top_level_info(&geometry)
            .mode(mode)
            .src_acceleration_structure(source)
            .dst_acceleration_structure(top.structure.handle)
            .scratch_data(vk::DeviceOrHostAddressKHR {
                device_address: aligned(top.scratch.device_address(), self.gpu.scratch_alignment),
            });
        let range =
            [vk::AccelerationStructureBuildRangeInfoKHR::default()
                .primitive_count(place_of(count)?)];
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope; the structure, its instances and its scratch memory belong
        // to this device and to this slot alone, whose previous frame is
        // done; the instances were written before the commands are
        // submitted; a refit updates in place a structure built to allow it
        // from as many instances, and the barrier makes the build visible to
        // the shaders that trace rays through it.
        unsafe {
            self.gpu
                .acceleration_loader
                .cmd_build_acceleration_structures(
                    commands,
                    std::slice::from_ref(&info),
                    &[&range],
                );
            self.gpu.device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::ACCELERATION_STRUCTURE_WRITE_KHR)
                    .dst_access_mask(vk::AccessFlags::ACCELERATION_STRUCTURE_READ_KHR)],
                &[],
                &[],
            );
        }
        Ok(())
    }

    /// What the shaders that trace rays read of the frame of `slot`.
    pub(crate) fn traced(&self, slot: usize) -> Option<TracedBindings> {
        let top = self.top_levels.get(slot)?;
        Some(TracedBindings {
            scene: top.structure.handle,
            surfaces: top.surfaces.handle(),
            glows: top.glows.handle(),
            corners: self.corners.handle(),
        })
    }
}

/// What the shaders that trace rays read: the top-level structure of a
/// frame, the surfaces its instances name, what multiplies the light they
/// emit for the probes, and the corners of their meshes.
#[derive(Clone, Copy)]
pub(crate) struct TracedBindings {
    pub(crate) scene: vk::AccelerationStructureKHR,
    pub(crate) surfaces: vk::Buffer,
    pub(crate) glows: vk::Buffer,
    pub(crate) corners: vk::Buffer,
}

/// Copies the corners of `traced_corners` to graphics memory, a word when
/// there are none.
fn upload_corners(
    gpu: &Arc<Gpu>,
    upload_pool: vk::CommandPool,
    traced_corners: &TracedCorners,
) -> Result<Buffer, RenderError> {
    let none = [0_u32];
    let corners: &[u32] = if traced_corners.corners.is_empty() {
        &none
    } else {
        &traced_corners.corners
    };
    Buffer::device_local(
        gpu,
        upload_pool,
        "traced corners",
        bytemuck::cast_slice(corners),
        vk::BufferUsageFlags::STORAGE_BUFFER,
    )
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::Quat;
    use coriolis_geometry::{ClusteredMesh, DetailedMesh};
    use coriolis_samples::ObjectModel;

    use super::*;
    use crate::material::MaterialTable;
    use crate::material::{Material, Transmission};
    use crate::scene::{Batch, BatchKind, LevelSettings};

    fn clustered(model: ObjectModel) -> ClusteredMesh {
        ClusteredMesh::build(&model.mesh().unwrap()).unwrap()
    }

    /// A mesh whose full level is `full` and whose lighter level is
    /// `lighter`.
    fn detailed(full: &ClusteredMesh, lighter: &ClusteredMesh) -> DetailedMesh {
        DetailedMesh::from_parts(
            vec![full.clone(), lighter.clone()],
            vec![0.0, 1.0],
            full.bounds(),
            Vec3::ONE,
        )
        .unwrap()
    }

    fn instance(mesh: MeshHandle, material: Material, world_from_local: Mat4) -> Instance {
        Instance {
            mesh,
            material: material.into(),
            tint: Vec3::ONE,
            emissive: 1.0,
            emissive_bounces: true,
            world_from_local,
            levels: LevelSettings::default(),
        }
    }

    fn pane() -> Material {
        Material {
            transmission: Transmission::Glass {
                tint: Vec3::ONE,
                opacity: 0.2,
                tinted_by_base_colour: false,
            },
            ..Material::plain(Vec3::ONE)
        }
    }

    fn leaf() -> Material {
        Material {
            cutout: Some(0.5),
            two_sided: true,
            ..Material::plain(Vec3::Y)
        }
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the positions are copied unchanged")]
    fn a_structure_is_built_from_the_full_level_of_its_mesh() {
        let (skip, barrel) = (clustered(ObjectModel::Skip), clustered(ObjectModel::Barrel));
        let mut geometry = Geometry::default();
        let first = geometry.add(&detailed(&skip, &barrel)).unwrap();
        let second = geometry.add(&detailed(&barrel, &skip)).unwrap();
        for (mesh, full) in [(first, &skip), (second, &barrel)] {
            let traced = traced_mesh(&geometry, mesh).unwrap();
            let triangle_count: u32 = full
                .clusters()
                .iter()
                .map(|cluster| cluster.triangle_count)
                .sum();
            assert_eq!(traced.triangle_count(), triangle_count as usize);
            assert!(
                traced
                    .indices
                    .iter()
                    .all(|index| (*index as usize) < traced.positions.len())
            );
            // Each corner is the vertex the mesh's own tables name, in its
            // own space.
            let mut corner = 0;
            for cluster in full.clusters() {
                for triangle in 0..cluster.triangle_count {
                    let corners =
                        full.cluster_triangles()[(cluster.first_triangle + triangle) as usize];
                    for local in corners {
                        let vertex = full.cluster_vertices()
                            [cluster.first_vertex as usize + usize::from(local)];
                        assert_eq!(
                            traced.positions[traced.indices[corner] as usize],
                            full.vertices()[vertex as usize].position
                        );
                        corner += 1;
                    }
                }
            }
        }
        // The second mesh's vertices follow every vertex of the first, its
        // lighter level included.
        let traced = traced_mesh(&geometry, second).unwrap();
        assert_eq!(
            traced.first_vertex as usize,
            skip.vertices().len() + barrel.vertices().len()
        );
        geometry.remove(first).unwrap();
        assert_eq!(traced_mesh(&geometry, first), None);
    }

    /// The scene of the tests: a skip, a window pane, two leaves and a
    /// barrel, and its traced form.
    fn scene() -> (Geometry, Vec<Instance>, TracedScene) {
        let (skip, barrel) = (clustered(ObjectModel::Skip), clustered(ObjectModel::Barrel));
        let mut geometry = Geometry::default();
        let skip_mesh = geometry.add(&detailed(&skip, &skip)).unwrap();
        let barrel_mesh = geometry.add(&detailed(&barrel, &barrel)).unwrap();
        let instances = vec![
            instance(skip_mesh, Material::plain(Vec3::ONE), Mat4::IDENTITY),
            instance(skip_mesh, pane(), Mat4::IDENTITY),
            instance(barrel_mesh, leaf(), Mat4::from_translation(Vec3::X)),
            instance(barrel_mesh, leaf(), Mat4::from_translation(Vec3::Y)),
            instance(barrel_mesh, Material::plain(Vec3::X), Mat4::IDENTITY),
        ];
        let mut materials = MaterialTable::default();
        let batch = Batch::new(
            &geometry,
            &instances,
            BatchKind::Scene,
            &mut materials,
            |_| true,
        )
        .unwrap();
        let traced = TracedScene::new(&instances, &batch.instances, materials.records());
        (geometry, instances, traced)
    }

    #[test]
    fn glass_is_left_out_of_the_traced_scene_and_cut_out_surfaces_are_marked() {
        let (geometry, instances, traced) = scene();
        let cut_out: Vec<bool> = traced
            .instances
            .iter()
            .map(|instance| instance.is_cut_out)
            .collect();
        assert_eq!(cut_out, [false, true, true, false]);
        assert_eq!(
            traced.instances[1].world_from_local,
            instances[2].world_from_local
        );
        // Both leaves name the leaf's material, the barrel another.
        assert_eq!(traced.instances[1].material, traced.instances[2].material);
        assert_ne!(traced.instances[1].material, traced.instances[3].material);
        // Every surface reads the corners of its mesh, the leaves those of
        // the one barrel.
        let mut corners = TracedCorners::default();
        for instance in &traced.instances {
            let mesh = traced_mesh(&geometry, instance.mesh).unwrap();
            corners.add(instance.mesh, &mesh).unwrap();
        }
        let skip = traced_mesh(&geometry, instances[0].mesh).unwrap();
        let barrel = traced_mesh(&geometry, instances[2].mesh).unwrap();
        let expected: Vec<u32> = skip
            .indices
            .iter()
            .map(|index| index + skip.first_vertex)
            .chain(
                barrel
                    .indices
                    .iter()
                    .map(|index| index + barrel.first_vertex),
            )
            .collect();
        assert_eq!(corners.corners, expected);
        let leaves = [1, 2].map(|place| corners.surface(&traced.instances[place]).unwrap());
        assert_eq!(leaves[0], leaves[1]);
        assert_eq!(leaves[0][1], place_of(skip.indices.len()).unwrap());
        assert_eq!(corners.surface(&traced.instances[0]).unwrap()[1], 0);
    }

    #[test]
    fn the_rays_meet_the_same_scene_when_only_tints_and_emissive_light_change() {
        let (geometry, mut instances, traced) = scene();
        for instance in &mut instances {
            instance.emissive = 0.0;
            instance.tint = Vec3::new(0.2, 0.4, 0.6);
        }
        let mut materials = MaterialTable::default();
        let batch = Batch::new(
            &geometry,
            &instances,
            BatchKind::Scene,
            &mut materials,
            |_| true,
        )
        .unwrap();
        let changed = TracedScene::new(&instances, &batch.instances, materials.records());
        assert_eq!(changed, traced);
        // A move is another scene.
        instances[0].world_from_local = Mat4::from_translation(Vec3::Z);
        let moved = TracedScene::new(&instances, &batch.instances, materials.records());
        assert_ne!(moved, traced);
    }

    #[test]
    fn a_surface_glows_for_the_probes_as_its_switch_says_unless_its_light_does() {
        let (_, mut instances, traced) = scene();
        instances[2].emissive = 0.25;
        instances[3].emissive_bounces = false;
        // In the order of the traced instances, the pane left out.
        let glows: Vec<f32> = glows(&instances).collect();
        assert_eq!(glows.len(), traced.instances.len());
        assert_eq!(glows, [1.0, 0.25, 0.0, 1.0]);
    }

    #[test]
    fn what_moves_is_traced_whole_and_glass_left_out() {
        let (geometry, instances, _) = scene();
        let mut materials = MaterialTable::default();
        let batch = Batch::new(
            &geometry,
            &instances,
            BatchKind::Moving,
            &mut materials,
            |_| true,
        )
        .unwrap();
        let moving: Vec<TracedInstance> = moving_traced(&instances, &batch.instances).collect();
        assert_eq!(moving.len(), instances.len() - 1);
        assert!(moving.iter().all(|instance| !instance.is_cut_out));
        assert_eq!(moving[1].material, batch.instances[2].material);
    }

    #[test]
    fn an_instance_of_the_top_level_structure_is_placed_around_its_anchor() {
        let world_from_local = Mat4::from_scale_rotation_translation(
            Vec3::new(2.0, 1.0, 3.0),
            Quat::from_rotation_z(0.5),
            Vec3::new(100.0, -50.0, 2.0),
        );
        let anchor = Vec3::new(98.0, -45.0, 1.5);
        let traced = TracedInstance {
            mesh: scene().1[0].mesh,
            world_from_local,
            material: 3,
            is_cut_out: false,
        };
        let record = TopLevelInstance::new(&traced, (0xABCD_0000, 5), anchor);
        let point = Vec3::new(0.3, -0.7, 1.1);
        let rows: Vec<&[f32]> = record.transform.chunks_exact(4).collect();
        let moved: Vec<f32> = rows
            .iter()
            .map(|row| row[0] * point.x + row[1] * point.y + row[2] * point.z + row[3])
            .collect();
        let expected = world_from_local.transform_point3(point) - anchor;
        assert!((Vec3::from_slice(&moved) - expected).length() < 1e-4);
        assert_eq!(record.structure, 0xABCD_0000);
        assert_eq!(record.custom_index_and_mask & LOW_BITS_MASK, 5);
        assert_eq!(
            record.custom_index_and_mask >> HIGH_BYTE_SHIFT,
            u32::from(EVERY_RAY)
        );
        let opaque = vk::GeometryInstanceFlagsKHR::FORCE_OPAQUE.as_raw();
        assert_eq!(
            (record.offset_and_flags >> HIGH_BYTE_SHIFT) & opaque,
            opaque
        );

        let leaf = TopLevelInstance::new(
            &TracedInstance {
                is_cut_out: true,
                ..traced
            },
            (0, 7),
            anchor,
        );
        assert_eq!(leaf.custom_index_and_mask & LOW_BITS_MASK, 7);
        let no_opaque = vk::GeometryInstanceFlagsKHR::FORCE_NO_OPAQUE.as_raw();
        let flags = leaf.offset_and_flags >> HIGH_BYTE_SHIFT;
        assert_eq!(flags & no_opaque, no_opaque);
        assert_eq!(flags & opaque, 0);
    }

    #[test]
    fn the_anchor_is_the_node_of_the_grid_nearest_the_camera() {
        assert_eq!(anchor_of(Vec3::new(10.0, -200.0, 1.8)), Vec3::ZERO);
        let anchor = anchor_of(Vec3::new(300.0, -800.0, 1.8));
        assert_eq!(anchor, Vec3::new(ANCHOR_STEP, -2.0 * ANCHOR_STEP, 0.0));
        // Walking about it keeps it.
        assert_eq!(anchor_of(Vec3::new(700.0, -1200.0, 30.0)), anchor);
        // What is traced from the camera is where it was.
        let camera = Vec3::new(-1234.5, 678.25, 12.0);
        let offset = camera - anchor_of(camera);
        assert!(offset.abs().max_element() <= ANCHOR_STEP * 0.5);
    }

    /// The instances of a frame: `count` of them, the first moved by
    /// `shift` metres along x.
    fn frame_records(count: usize, shift: f32) -> Vec<TopLevelInstance> {
        let mesh = scene().1[0].mesh;
        (0..count)
            .map(|place| {
                let along = if place == 0 { shift } else { 0.0 };
                let traced = TracedInstance {
                    mesh,
                    world_from_local: Mat4::from_translation(Vec3::new(
                        along,
                        f32::from(u16::try_from(place).unwrap()),
                        0.0,
                    )),
                    material: 0,
                    is_cut_out: false,
                };
                TopLevelInstance::new(&traced, (0x1000, 0), Vec3::ZERO)
            })
            .collect()
    }

    #[test]
    fn the_top_level_structure_is_kept_refitted_or_built_as_needed() {
        let still = frame_records(5, 0.0);
        assert_eq!(
            top_level_work(None, Vec3::ZERO, &still),
            TopLevelWork::Build
        );
        let built = BuiltTopLevel {
            anchor: Vec3::ZERO,
            records: still.clone(),
            refits: 0,
        };
        // Nothing changed: kept.
        assert_eq!(
            top_level_work(Some(&built), Vec3::ZERO, &still),
            TopLevelWork::Keep
        );
        // An instance moved: refitted.
        let moved = frame_records(5, 2.0);
        assert_eq!(
            top_level_work(Some(&built), Vec3::ZERO, &moved),
            TopLevelWork::Refit
        );
        // Too many refits in a row: built anew.
        let worn = BuiltTopLevel {
            refits: MAX_TOP_LEVEL_REFITS,
            ..built.clone()
        };
        assert_eq!(
            top_level_work(Some(&worn), Vec3::ZERO, &moved),
            TopLevelWork::Build
        );
        // An instance came, or the camera came nearer another anchor:
        // built anew.
        assert_eq!(
            top_level_work(Some(&built), Vec3::ZERO, &frame_records(6, 0.0)),
            TopLevelWork::Build
        );
        let elsewhere = Vec3::new(ANCHOR_STEP, 0.0, 0.0);
        assert_eq!(
            top_level_work(Some(&built), elsewhere, &still),
            TopLevelWork::Build
        );
        // Another bottom-level structure in the same place: built anew.
        let mut swapped = still.clone();
        swapped[2].structure = 0x2000;
        assert_eq!(
            top_level_work(Some(&built), Vec3::ZERO, &swapped),
            TopLevelWork::Build
        );
    }

    #[test]
    fn large_scenes_are_built_in_several_rounds() {
        let sizes = [
            BUILD_ROUND_BYTES / 2,
            BUILD_ROUND_BYTES / 2,
            1,
            BUILD_ROUND_BYTES * 2,
            3,
        ];
        let rounds = build_rounds(&sizes, |size| *size);
        assert_eq!(
            rounds,
            [&sizes[..2], &sizes[2..3], &sizes[3..4], &sizes[4..]]
        );
        assert!(build_rounds(&[] as &[u64], |size| *size).is_empty());
    }
}
