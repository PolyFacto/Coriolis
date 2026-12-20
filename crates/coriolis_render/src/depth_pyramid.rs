//! The pyramid of depths in graphics memory, and the pipeline that builds
//! it from the depth buffer. What a level holds is told in `occlusion.rs`.

use std::sync::Arc;

use ash::vk;

use crate::error::RenderError;
use crate::gpu::Gpu;
use crate::interface::{
    PYRAMID_GROUP_SIDE, PYRAMID_SOURCE_BINDING, PYRAMID_TARGET_BINDING, PyramidConstants,
};
use crate::occlusion::GridSize;
use crate::pipeline::{SHADER_ENTRY_POINT, ShaderModule, size_as_u32};
use crate::texture::{
    DEPTH_STAGES, GpuImage, ImageDescription, ImageKind, LayoutChange, change_layout,
    subresource_range,
};

/// Compiled stage of `shaders/depth_pyramid.slang`.
const REDUCE_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/depth_pyramid.comp.spv"));

/// Format of the pyramid: one depth per texel, as precise as the depth
/// buffer.
const PYRAMID_FORMAT: vk::Format = vk::Format::R32_SFLOAT;

/// Layout the pyramid stays in: it is written by one shader and read by
/// others in the same frame.
const PYRAMID_LAYOUT: vk::ImageLayout = vk::ImageLayout::GENERAL;

/// Layout of the depth buffer while shaders read it: to build the first
/// level of the pyramid, and to light the scene.
pub(crate) const DEPTH_READ_LAYOUT: vk::ImageLayout =
    vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL;

/// Stages that read the pyramid: the shader that builds the next level and
/// the task shaders that judge what is hidden.
const PYRAMID_READERS: vk::PipelineStageFlags = vk::PipelineStageFlags::from_raw(
    vk::PipelineStageFlags::COMPUTE_SHADER.as_raw()
        | vk::PipelineStageFlags::TASK_SHADER_EXT.as_raw(),
);

/// Pyramid just created, about to be written for the first time.
const PYRAMID_CREATED: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: PYRAMID_LAYOUT,
    source_access: vk::AccessFlags::empty(),
    destination_access: vk::AccessFlags::SHADER_WRITE,
    source_stage: vk::PipelineStageFlags::TOP_OF_PIPE,
    destination_stage: vk::PipelineStageFlags::COMPUTE_SHADER,
};

/// Pyramid read by the previous frame, about to be built again.
const PYRAMID_TO_WRITABLE: LayoutChange = LayoutChange {
    old_layout: PYRAMID_LAYOUT,
    new_layout: PYRAMID_LAYOUT,
    source_access: vk::AccessFlags::SHADER_READ,
    destination_access: vk::AccessFlags::SHADER_WRITE,
    source_stage: PYRAMID_READERS,
    destination_stage: vk::PipelineStageFlags::COMPUTE_SHADER,
};

/// Level just built, about to be read.
const LEVEL_TO_READABLE: LayoutChange = LayoutChange {
    old_layout: PYRAMID_LAYOUT,
    new_layout: PYRAMID_LAYOUT,
    source_access: vk::AccessFlags::SHADER_WRITE,
    destination_access: vk::AccessFlags::SHADER_READ,
    source_stage: vk::PipelineStageFlags::COMPUTE_SHADER,
    destination_stage: PYRAMID_READERS,
};

/// Depth buffer just drawn to, about to be read to build the pyramid.
const DEPTH_TO_READABLE: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
    new_layout: DEPTH_READ_LAYOUT,
    source_access: vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
    destination_access: vk::AccessFlags::SHADER_READ,
    source_stage: DEPTH_STAGES,
    destination_stage: vk::PipelineStageFlags::COMPUTE_SHADER,
};

/// Depth buffer the pyramid was built from, about to be drawn to again
/// with what it holds kept.
const DEPTH_BACK_TO_DRAWABLE: LayoutChange = LayoutChange {
    old_layout: DEPTH_READ_LAYOUT,
    new_layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
    source_access: vk::AccessFlags::SHADER_READ,
    destination_access: vk::AccessFlags::from_raw(
        vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ.as_raw()
            | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE.as_raw(),
    ),
    source_stage: vk::PipelineStageFlags::COMPUTE_SHADER,
    destination_stage: DEPTH_STAGES,
};

/// The pipeline that builds one level of a pyramid of depths.
pub(crate) struct PyramidPipeline {
    gpu: Arc<Gpu>,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
}

impl PyramidPipeline {
    /// Builds the pipeline.
    pub(crate) fn new(gpu: &Arc<Gpu>) -> Result<Self, RenderError> {
        let mut pipeline = Self {
            gpu: Arc::clone(gpu),
            set_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            pipeline: vk::Pipeline::null(),
        };
        let image_binding = |place: u32, descriptor_type: vk::DescriptorType| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(place)
                .descriptor_type(descriptor_type)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        };
        let bindings = [
            image_binding(PYRAMID_SOURCE_BINDING, vk::DescriptorType::SAMPLED_IMAGE),
            image_binding(PYRAMID_TARGET_BINDING, vk::DescriptorType::STORAGE_IMAGE),
        ];
        let set_layout_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        let push_constants = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::COMPUTE)
            .size(size_as_u32::<PyramidConstants>()?)];
        let module = ShaderModule::new(gpu, REDUCE_SHADER)?;
        let stage = vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::COMPUTE)
            .module(module.handle())
            .name(SHADER_ENTRY_POINT);
        // SAFETY: the device is alive and every structure given to it lives
        // until the call it is given to returns. Each object is stored as
        // soon as it exists, so a later failure still destroys it on drop.
        unsafe {
            pipeline.set_layout = gpu
                .device
                .create_descriptor_set_layout(&set_layout_info, None)?;
            let set_layouts = [pipeline.set_layout];
            let layout_info = vk::PipelineLayoutCreateInfo::default()
                .set_layouts(&set_layouts)
                .push_constant_ranges(&push_constants);
            pipeline.layout = gpu.device.create_pipeline_layout(&layout_info, None)?;
            let create_info = vk::ComputePipelineCreateInfo::default()
                .stage(stage)
                .layout(pipeline.layout);
            pipeline.pipeline = gpu
                .device
                .create_compute_pipelines(vk::PipelineCache::null(), &[create_info], None)
                .map_err(|(_, error)| error)?
                .first()
                .copied()
                .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        }
        Ok(pipeline)
    }
}

impl Drop for PyramidPipeline {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        // SAFETY: every object belongs to this device, destroying null
        // handles is allowed, and the renderer waits for the device to be
        // idle before dropping resources.
        unsafe {
            device.destroy_pipeline(self.pipeline, None);
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_descriptor_set_layout(self.set_layout, None);
        }
    }
}

/// The pyramid of depths of one depth buffer.
pub(crate) struct DepthPyramid {
    gpu: Arc<Gpu>,
    image: GpuImage,
    /// One view per level.
    level_views: Vec<vk::ImageView>,
    descriptor_pool: vk::DescriptorPool,
    /// What building each level reads and writes.
    level_sets: Vec<vk::DescriptorSet>,
    /// The depth buffer the first level is built from.
    depth_image: vk::Image,
    depth_size: GridSize,
}

impl DepthPyramid {
    /// Creates the pyramid of a depth buffer of the given size, with
    /// nothing in it yet. Blocks until it can be written.
    pub(crate) fn new(
        gpu: &Arc<Gpu>,
        pipeline: &PyramidPipeline,
        upload_pool: vk::CommandPool,
        (depth_image, depth_view): (vk::Image, vk::ImageView),
        depth_size: GridSize,
    ) -> Result<Self, RenderError> {
        let level_count = depth_size.pyramid_level_count();
        let first_level = depth_size.halved();
        let image = GpuImage::new(
            gpu,
            &ImageDescription {
                name: "depth pyramid",
                format: PYRAMID_FORMAT,
                extent: vk::Extent2D {
                    width: first_level.width,
                    height: first_level.height,
                },
                mip_levels: level_count,
                usage: vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED,
                aspect: vk::ImageAspectFlags::COLOR,
                kind: ImageKind::Flat,
            },
        )?;
        let mut pyramid = Self {
            gpu: Arc::clone(gpu),
            image,
            level_views: Vec::new(),
            descriptor_pool: vk::DescriptorPool::null(),
            level_sets: Vec::new(),
            depth_image,
            depth_size,
        };
        pyramid.create_level_views(level_count)?;
        pyramid.create_level_sets(pipeline, depth_view)?;
        let whole = subresource_range(vk::ImageAspectFlags::COLOR, 0, level_count);
        gpu.run_commands(upload_pool, |commands| {
            change_layout(
                &gpu.device,
                commands,
                pyramid.image.handle(),
                whole,
                PYRAMID_CREATED,
            );
        })?;
        Ok(pyramid)
    }

    fn create_level_views(&mut self, level_count: u32) -> Result<(), RenderError> {
        for level in 0..level_count {
            let view_info = vk::ImageViewCreateInfo::default()
                .image(self.image.handle())
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(PYRAMID_FORMAT)
                .subresource_range(subresource_range(vk::ImageAspectFlags::COLOR, level, 1));
            // SAFETY: the image belongs to this device and holds that level.
            // The view is stored as soon as it exists, so a later failure
            // still destroys it on drop.
            let view = unsafe { self.gpu.device.create_image_view(&view_info, None)? };
            self.level_views.push(view);
        }
        Ok(())
    }

    /// Creates the descriptor sets of the levels: each reads the level
    /// before it, the first one the depth buffer.
    fn create_level_sets(
        &mut self,
        pipeline: &PyramidPipeline,
        depth_view: vk::ImageView,
    ) -> Result<(), RenderError> {
        let level_count =
            u32::try_from(self.level_views.len()).map_err(|_| RenderError::ResourceTooLarge)?;
        let pool_sizes = [
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(level_count),
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::STORAGE_IMAGE)
                .descriptor_count(level_count),
        ];
        let pool_info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(level_count)
            .pool_sizes(&pool_sizes);
        let layouts = vec![pipeline.set_layout; self.level_views.len()];
        let device = &self.gpu.device;
        // SAFETY: the device is alive, the pool has room for one set per
        // level, and the pool is stored as soon as it exists, so a later
        // failure still destroys it on drop.
        unsafe {
            self.descriptor_pool = device.create_descriptor_pool(&pool_info, None)?;
            let allocate_info = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(self.descriptor_pool)
                .set_layouts(&layouts);
            self.level_sets = device.allocate_descriptor_sets(&allocate_info)?;
        }
        let mut source = (depth_view, DEPTH_READ_LAYOUT);
        for (set, target) in self.level_sets.iter().zip(&self.level_views) {
            let source_info = [vk::DescriptorImageInfo::default()
                .image_view(source.0)
                .image_layout(source.1)];
            let target_info = [vk::DescriptorImageInfo::default()
                .image_view(*target)
                .image_layout(PYRAMID_LAYOUT)];
            let writes = [
                vk::WriteDescriptorSet::default()
                    .dst_set(*set)
                    .dst_binding(PYRAMID_SOURCE_BINDING)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&source_info),
                vk::WriteDescriptorSet::default()
                    .dst_set(*set)
                    .dst_binding(PYRAMID_TARGET_BINDING)
                    .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                    .image_info(&target_info),
            ];
            // SAFETY: the set and the views belong to this device, the
            // bindings have these types in the layout of the set, and no
            // command uses the set yet.
            unsafe { device.update_descriptor_sets(&writes, &[]) };
            source = (*target, PYRAMID_LAYOUT);
        }
        Ok(())
    }

    /// A view of every level, for the shaders that judge what is hidden.
    pub(crate) fn view(&self) -> vk::ImageView {
        self.image.view()
    }

    /// The layout the pyramid is read in.
    pub(crate) fn layout() -> vk::ImageLayout {
        PYRAMID_LAYOUT
    }

    /// Records the building of every level from the depth buffer, which
    /// must be in the layout it is drawn to in, outside a rendering scope,
    /// and is left in that layout with what it holds.
    pub(crate) fn record_build(
        &self,
        commands: vk::CommandBuffer,
        pipeline: &PyramidPipeline,
    ) -> Result<(), RenderError> {
        let device = &self.gpu.device;
        let depth_range = subresource_range(vk::ImageAspectFlags::DEPTH, 0, 1);
        let level_count =
            u32::try_from(self.level_views.len()).map_err(|_| RenderError::ResourceTooLarge)?;
        change_layout(
            device,
            commands,
            self.depth_image,
            depth_range,
            DEPTH_TO_READABLE,
        );
        change_layout(
            device,
            commands,
            self.image.handle(),
            subresource_range(vk::ImageAspectFlags::COLOR, 0, level_count),
            PYRAMID_TO_WRITABLE,
        );
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope and the pipeline belongs to this device.
        unsafe {
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, pipeline.pipeline);
        }
        let mut source_size = self.depth_size;
        for (level, set) in (0..level_count).zip(&self.level_sets) {
            let target_size = source_size.halved();
            let constants = PyramidConstants {
                source_width: source_size.width,
                source_height: source_size.height,
            };
            // SAFETY: the set belongs to the layout of the pipeline bound
            // above and names the level before this one, which is readable,
            // and this one, which is writable; the push constants match the
            // layout.
            unsafe {
                device.cmd_bind_descriptor_sets(
                    commands,
                    vk::PipelineBindPoint::COMPUTE,
                    pipeline.layout,
                    0,
                    &[*set],
                    &[],
                );
                device.cmd_push_constants(
                    commands,
                    pipeline.layout,
                    vk::ShaderStageFlags::COMPUTE,
                    0,
                    bytemuck::bytes_of(&constants),
                );
                device.cmd_dispatch(
                    commands,
                    target_size.width.div_ceil(PYRAMID_GROUP_SIDE),
                    target_size.height.div_ceil(PYRAMID_GROUP_SIDE),
                    1,
                );
            }
            change_layout(
                device,
                commands,
                self.image.handle(),
                subresource_range(vk::ImageAspectFlags::COLOR, level, 1),
                LEVEL_TO_READABLE,
            );
            source_size = target_size;
        }
        change_layout(
            device,
            commands,
            self.depth_image,
            depth_range,
            DEPTH_BACK_TO_DRAWABLE,
        );
        Ok(())
    }
}

impl Drop for DepthPyramid {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        // SAFETY: every object belongs to this device, destroying a null
        // pool is allowed and frees its sets, and the renderer waits for
        // the device to be idle before dropping or replacing a pyramid.
        unsafe {
            device.destroy_descriptor_pool(self.descriptor_pool, None);
            for view in &self.level_views {
                device.destroy_image_view(*view, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn the_embedded_shader_is_whole_spirv_words() {
        assert!(ash::util::read_spv(&mut Cursor::new(REDUCE_SHADER)).is_ok());
    }
}
