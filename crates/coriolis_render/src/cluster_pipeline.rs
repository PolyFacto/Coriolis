//! The pipeline that draws the scene cluster by cluster, with the layouts,
//! the sampler and the descriptor sets it needs.

use std::sync::Arc;

use ash::vk;

use crate::depth_pyramid::DepthPyramid;
use crate::error::RenderError;
use crate::gpu::Gpu;
use crate::interface::{
    BATCH_SET, CLUSTER_TRIANGLES_BINDING, CLUSTER_VERTICES_BINDING, CLUSTERS_BINDING,
    COUNTERS_BINDING, DrawConstants, FRAME_SET, FRAME_UNIFORMS_BINDING, GEOMETRY_SET,
    INSTANCES_BINDING, LEVELS_BINDING, PYRAMID_BINDING, RUNS_BINDING, TEXTURES_BINDING,
    VERTICES_BINDING, VISIBILITY_BINDING,
};
use crate::pipeline::{PipelineDescription, Shape, create_graphics_pipeline, size_as_u32};

/// Compiled task stage of `shaders/clusters.slang`.
const TASK_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/clusters.task.spv"));

/// Compiled mesh stage of `shaders/clusters.slang`.
const MESH_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/clusters.mesh.spv"));

/// Compiled fragment stage of `shaders/clusters.slang`.
const FRAGMENT_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/clusters.frag.spv"));

/// Most textures that can exist at once, the missing-texture pattern
/// included.
pub(crate) const MAX_TEXTURES: u32 = 1024;

/// Sharpest anisotropic filtering asked for, when the card allows it.
const MAX_ANISOTROPY: f32 = 16.0;

/// Anisotropy level that amounts to no anisotropic filtering.
const NO_ANISOTROPY: f32 = 1.0;

/// Number of descriptor sets of the pipeline layout: one for the frame, one
/// for the geometry and one for the batch being drawn.
const SET_COUNT: usize = 3;

/// Number of storage buffers of the geometry set.
const GEOMETRY_BUFFER_COUNT: u32 = 4;

/// Number of storage buffers of a batch set: its instances, its runs, and
/// what it remembers of which clusters were visible and of the level each
/// instance showed.
const BATCH_BUFFER_COUNT: u32 = 4;

/// Stages that read the values of a draw call.
pub(crate) const DRAW_CONSTANT_STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::TASK_EXT.as_raw() | vk::ShaderStageFlags::FRAGMENT.as_raw(),
);

/// Every stage of the pipeline.
const ALL_STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::TASK_EXT.as_raw()
        | vk::ShaderStageFlags::MESH_EXT.as_raw()
        | vk::ShaderStageFlags::FRAGMENT.as_raw(),
);

/// The two stages that read clusters.
const TASK_AND_MESH: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::TASK_EXT.as_raw() | vk::ShaderStageFlags::MESH_EXT.as_raw(),
);

/// What a batch remembers from one frame to the next.
#[derive(Clone, Copy)]
pub(crate) struct Remembered {
    /// Which clusters of each run were visible.
    pub(crate) visibility: vk::Buffer,
    /// The level of detail each instance showed.
    pub(crate) levels: vk::Buffer,
}

/// The buffers that hold the geometry of every mesh.
#[derive(Clone, Copy)]
pub(crate) struct GeometryTables {
    pub(crate) vertices: vk::Buffer,
    pub(crate) cluster_vertices: vk::Buffer,
    pub(crate) cluster_triangles: vk::Buffer,
    pub(crate) clusters: vk::Buffer,
}

/// One binding of a descriptor set layout.
fn binding(
    place: u32,
    descriptor_type: vk::DescriptorType,
    count: u32,
    stages: vk::ShaderStageFlags,
) -> vk::DescriptorSetLayoutBinding<'static> {
    vk::DescriptorSetLayoutBinding::default()
        .binding(place)
        .descriptor_type(descriptor_type)
        .descriptor_count(count)
        .stage_flags(stages)
}

/// The cluster pipeline with the layouts, sampler and descriptor pool it
/// needs.
pub(crate) struct ClusterPipeline {
    gpu: Arc<Gpu>,
    set_layouts: [vk::DescriptorSetLayout; SET_COUNT],
    layout: vk::PipelineLayout,
    descriptor_pool: vk::DescriptorPool,
    sampler: vk::Sampler,
    pipeline: vk::Pipeline,
}

impl ClusterPipeline {
    /// Builds the pipeline for a colour target of the given format, with
    /// room for the sets of `frame_count` frames in flight.
    pub(crate) fn new(
        gpu: &Arc<Gpu>,
        color_format: vk::Format,
        frame_count: u32,
    ) -> Result<Self, RenderError> {
        let mut pipeline = Self {
            gpu: Arc::clone(gpu),
            set_layouts: [vk::DescriptorSetLayout::null(); SET_COUNT],
            layout: vk::PipelineLayout::null(),
            descriptor_pool: vk::DescriptorPool::null(),
            sampler: vk::Sampler::null(),
            pipeline: vk::Pipeline::null(),
        };
        pipeline.create_set_layouts()?;
        pipeline.create_layout_pool_and_sampler(frame_count)?;
        pipeline.pipeline = create_graphics_pipeline(
            gpu,
            &PipelineDescription {
                shape: Shape::Clusters {
                    task_shader: TASK_SHADER,
                    mesh_shader: MESH_SHADER,
                },
                fragment_shader: FRAGMENT_SHADER,
                cull_mode: vk::CullModeFlags::BACK,
                layout: pipeline.layout,
                color_format,
            },
        )?;
        Ok(pipeline)
    }

    /// The Vulkan handle of the pipeline.
    pub(crate) fn handle(&self) -> vk::Pipeline {
        self.pipeline
    }

    /// The layout descriptor sets and push constants are bound against.
    pub(crate) fn layout(&self) -> vk::PipelineLayout {
        self.layout
    }

    /// Creates the descriptor set of one frame in flight: its values and
    /// the counters its shaders add to. The pyramid of depths is written
    /// to it once it exists.
    pub(crate) fn create_frame_set(
        &self,
        uniforms: vk::Buffer,
        counters: vk::Buffer,
    ) -> Result<vk::DescriptorSet, RenderError> {
        let set = self.allocate_set(FRAME_SET)?;
        self.write_buffer(
            set,
            FRAME_UNIFORMS_BINDING,
            vk::DescriptorType::UNIFORM_BUFFER,
            uniforms,
        );
        self.write_buffer(
            set,
            COUNTERS_BINDING,
            vk::DescriptorType::STORAGE_BUFFER,
            counters,
        );
        Ok(set)
    }

    /// Creates the descriptor set of the geometry and the textures, with
    /// nothing in it yet.
    pub(crate) fn create_geometry_set(&self) -> Result<vk::DescriptorSet, RenderError> {
        self.allocate_set(GEOMETRY_SET)
    }

    /// Creates the descriptor set of a batch, with nothing in it yet.
    pub(crate) fn create_batch_set(&self) -> Result<vk::DescriptorSet, RenderError> {
        self.allocate_set(BATCH_SET)
    }

    /// Points the geometry set to the tables of the geometry. No frame that
    /// uses the set may still be drawing.
    pub(crate) fn write_geometry(&self, set: vk::DescriptorSet, tables: GeometryTables) {
        for (place, buffer) in [
            (VERTICES_BINDING, tables.vertices),
            (CLUSTER_VERTICES_BINDING, tables.cluster_vertices),
            (CLUSTER_TRIANGLES_BINDING, tables.cluster_triangles),
            (CLUSTERS_BINDING, tables.clusters),
        ] {
            self.write_buffer(set, place, vk::DescriptorType::STORAGE_BUFFER, buffer);
        }
    }

    /// Points a frame set to the pyramid of depths. No frame that uses
    /// the set may still be drawing.
    pub(crate) fn write_pyramid(&self, set: vk::DescriptorSet, pyramid: &DepthPyramid) {
        let image_info = [vk::DescriptorImageInfo::default()
            .image_view(pyramid.view())
            .image_layout(DepthPyramid::layout())];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(PYRAMID_BINDING)
            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
            .image_info(&image_info);
        // SAFETY: the set and the view belong to this device, the binding
        // has this type in the layout of the set, and callers only write a
        // set no frame still draws with.
        unsafe { self.gpu.device.update_descriptor_sets(&[write], &[]) };
    }

    /// Points a batch set to the tables of its batch, and to what the
    /// batch remembers from one frame to the next when it does: which
    /// clusters were visible, and the level each instance showed. No frame
    /// that uses the set may still be drawing.
    pub(crate) fn write_batch(
        &self,
        set: vk::DescriptorSet,
        instances: vk::Buffer,
        runs: vk::Buffer,
        remembered: Option<Remembered>,
    ) {
        if let Some(remembered) = remembered {
            self.write_buffer(
                set,
                VISIBILITY_BINDING,
                vk::DescriptorType::STORAGE_BUFFER,
                remembered.visibility,
            );
            self.write_buffer(
                set,
                LEVELS_BINDING,
                vk::DescriptorType::STORAGE_BUFFER,
                remembered.levels,
            );
        }
        self.write_buffer(
            set,
            INSTANCES_BINDING,
            vk::DescriptorType::STORAGE_BUFFER,
            instances,
        );
        self.write_buffer(set, RUNS_BINDING, vk::DescriptorType::STORAGE_BUFFER, runs);
    }

    /// Gives a texture its place among the textures of the geometry set.
    /// Frames that do not use that place may still be drawing.
    pub(crate) fn write_texture(&self, set: vk::DescriptorSet, place: u32, view: vk::ImageView) {
        let image_info = [vk::DescriptorImageInfo::default()
            .sampler(self.sampler)
            .image_view(view)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(TEXTURES_BINDING)
            .dst_array_element(place)
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .image_info(&image_info);
        // SAFETY: the set, the view and the sampler belong to this device,
        // `place` is below the size of the binding, and the binding may be
        // updated while the set is in use.
        unsafe { self.gpu.device.update_descriptor_sets(&[write], &[]) };
    }

    /// Points one binding of a set to the whole of a buffer.
    fn write_buffer(
        &self,
        set: vk::DescriptorSet,
        place: u32,
        descriptor_type: vk::DescriptorType,
        buffer: vk::Buffer,
    ) {
        let buffer_info = [vk::DescriptorBufferInfo::default()
            .buffer(buffer)
            .range(vk::WHOLE_SIZE)];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(place)
            .descriptor_type(descriptor_type)
            .buffer_info(&buffer_info);
        // SAFETY: the set and the buffer belong to this device, the binding
        // has this type in the layout of the set, and callers only write a
        // set no frame still draws with.
        unsafe { self.gpu.device.update_descriptor_sets(&[write], &[]) };
    }

    fn allocate_set(&self, set: u32) -> Result<vk::DescriptorSet, RenderError> {
        let layout = usize::try_from(set)
            .ok()
            .and_then(|set| self.set_layouts.get(set))
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        let layouts = [*layout];
        let allocate_info = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(self.descriptor_pool)
            .set_layouts(&layouts);
        // SAFETY: the pool and the layout belong to this device and the pool
        // is only used from the thread that owns the renderer.
        let sets = unsafe { self.gpu.device.allocate_descriptor_sets(&allocate_info)? };
        sets.first()
            .copied()
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))
    }

    fn create_set_layouts(&mut self) -> Result<(), RenderError> {
        let storage = vk::DescriptorType::STORAGE_BUFFER;
        let frame = [
            binding(
                FRAME_UNIFORMS_BINDING,
                vk::DescriptorType::UNIFORM_BUFFER,
                1,
                ALL_STAGES,
            ),
            binding(COUNTERS_BINDING, storage, 1, vk::ShaderStageFlags::TASK_EXT),
            binding(
                PYRAMID_BINDING,
                vk::DescriptorType::SAMPLED_IMAGE,
                1,
                vk::ShaderStageFlags::TASK_EXT,
            ),
        ];
        let mesh = vk::ShaderStageFlags::MESH_EXT;
        let geometry = [
            binding(VERTICES_BINDING, storage, 1, mesh),
            binding(CLUSTER_VERTICES_BINDING, storage, 1, mesh),
            binding(CLUSTER_TRIANGLES_BINDING, storage, 1, mesh),
            binding(CLUSTERS_BINDING, storage, 1, TASK_AND_MESH),
            binding(
                TEXTURES_BINDING,
                vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                MAX_TEXTURES,
                vk::ShaderStageFlags::FRAGMENT,
            ),
        ];
        // Textures are added while frames are drawn, and not every place is
        // taken: only the binding of the textures allows either.
        let plain = vk::DescriptorBindingFlags::empty();
        let geometry_flags = [
            plain,
            plain,
            plain,
            plain,
            vk::DescriptorBindingFlags::PARTIALLY_BOUND
                | vk::DescriptorBindingFlags::UPDATE_AFTER_BIND,
        ];
        let batch = [
            binding(INSTANCES_BINDING, storage, 1, ALL_STAGES),
            binding(RUNS_BINDING, storage, 1, vk::ShaderStageFlags::TASK_EXT),
            binding(
                VISIBILITY_BINDING,
                storage,
                1,
                vk::ShaderStageFlags::TASK_EXT,
            ),
            binding(LEVELS_BINDING, storage, 1, vk::ShaderStageFlags::TASK_EXT),
        ];
        // A batch that remembers nothing leaves those bindings empty: its
        // draw calls say so to the shaders, and its instances have a single
        // level.
        let batch_flags = [
            plain,
            plain,
            vk::DescriptorBindingFlags::PARTIALLY_BOUND,
            vk::DescriptorBindingFlags::PARTIALLY_BOUND,
        ];

        let mut geometry_flags_info =
            vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&geometry_flags);
        let frame_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&frame);
        let geometry_info = vk::DescriptorSetLayoutCreateInfo::default()
            .bindings(&geometry)
            .flags(vk::DescriptorSetLayoutCreateFlags::UPDATE_AFTER_BIND_POOL)
            .push_next(&mut geometry_flags_info);
        let mut batch_flags_info =
            vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&batch_flags);
        let batch_info = vk::DescriptorSetLayoutCreateInfo::default()
            .bindings(&batch)
            .push_next(&mut batch_flags_info);
        for (set, create_info) in [
            (FRAME_SET, frame_info),
            (GEOMETRY_SET, geometry_info),
            (BATCH_SET, batch_info),
        ] {
            let slot = usize::try_from(set)
                .ok()
                .and_then(|set| self.set_layouts.get_mut(set))
                .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
            // SAFETY: the device is alive, `create_info` is fully
            // initialised and what it points to lives until the call
            // returns. Each layout is stored as soon as it exists, so a
            // later failure still destroys it on drop.
            *slot = unsafe {
                self.gpu
                    .device
                    .create_descriptor_set_layout(&create_info, None)?
            };
        }
        Ok(())
    }

    fn create_layout_pool_and_sampler(&mut self, frame_count: u32) -> Result<(), RenderError> {
        let push_constants = [vk::PushConstantRange::default()
            .stage_flags(DRAW_CONSTANT_STAGES)
            .size(size_as_u32::<DrawConstants>()?)];
        let layout_info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&self.set_layouts)
            .push_constant_ranges(&push_constants);

        // Each frame in flight has its set and the set of its batch of
        // moving instances; the scene has the set of its batch, and there is
        // one set for the geometry.
        let batch_sets = frame_count + 1;
        let pool_sizes = [
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::UNIFORM_BUFFER)
                .descriptor_count(frame_count),
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::STORAGE_BUFFER)
                .descriptor_count(
                    frame_count + GEOMETRY_BUFFER_COUNT + batch_sets * BATCH_BUFFER_COUNT,
                ),
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .descriptor_count(MAX_TEXTURES),
            // The pyramid of depths, in the set of each frame.
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(frame_count),
        ];
        let pool_info = vk::DescriptorPoolCreateInfo::default()
            .flags(vk::DescriptorPoolCreateFlags::UPDATE_AFTER_BIND)
            .max_sets(frame_count + 1 + batch_sets)
            .pool_sizes(&pool_sizes);

        let anisotropy = self
            .gpu
            .max_sampler_anisotropy
            .map(|supported| supported.min(MAX_ANISOTROPY));
        let sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
            .address_mode_u(vk::SamplerAddressMode::REPEAT)
            .address_mode_v(vk::SamplerAddressMode::REPEAT)
            .address_mode_w(vk::SamplerAddressMode::REPEAT)
            .anisotropy_enable(anisotropy.is_some())
            .max_anisotropy(anisotropy.unwrap_or(NO_ANISOTROPY))
            .max_lod(vk::LOD_CLAMP_NONE);

        let device = &self.gpu.device;
        // SAFETY: the device is alive, the set layouts were created from it,
        // and anisotropy is only enabled when the device feature is.
        unsafe {
            self.layout = device.create_pipeline_layout(&layout_info, None)?;
            self.descriptor_pool = device.create_descriptor_pool(&pool_info, None)?;
            self.sampler = device.create_sampler(&sampler_info, None)?;
        }
        Ok(())
    }
}

impl Drop for ClusterPipeline {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        // SAFETY: every object belongs to this device, destroying null
        // handles is allowed, and the renderer waits for the device to be
        // idle before dropping resources.
        unsafe {
            device.destroy_pipeline(self.pipeline, None);
            device.destroy_sampler(self.sampler, None);
            device.destroy_descriptor_pool(self.descriptor_pool, None);
            device.destroy_pipeline_layout(self.layout, None);
            for layout in self.set_layouts {
                device.destroy_descriptor_set_layout(layout, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    /// Size Vulkan guarantees for push constants on every device.
    const GUARANTEED_PUSH_CONSTANT_SIZE: usize = 128;

    #[test]
    fn draw_constants_fit_in_the_guaranteed_push_constant_size() {
        assert!(size_of::<DrawConstants>() <= GUARANTEED_PUSH_CONSTANT_SIZE);
    }

    #[test]
    fn embedded_shaders_are_whole_spirv_words() {
        for shader in [TASK_SHADER, MESH_SHADER, FRAGMENT_SHADER] {
            assert!(ash::util::read_spv(&mut Cursor::new(shader)).is_ok());
        }
    }

    #[test]
    fn the_sets_of_the_layout_are_the_ones_the_shaders_name() {
        let mut sets = [FRAME_SET, GEOMETRY_SET, BATCH_SET];
        sets.sort_unstable();
        assert_eq!(sets, [0, 1, 2]);
        assert_eq!(sets.len(), SET_COUNT);
    }
}
