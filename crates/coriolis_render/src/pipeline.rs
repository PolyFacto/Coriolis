//! The pipeline that draws textured, sun-lit meshes.

use std::io::Cursor;
use std::mem::{offset_of, size_of};
use std::sync::Arc;

use ash::vk;
use bytemuck::{Pod, Zeroable};
use coriolis_core::mesh::Vertex;

use crate::error::RenderError;
use crate::gpu::{DEPTH_FORMAT, Gpu};

/// Compiled vertex stage of `shaders/mesh.slang`.
const VERTEX_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mesh.vert.spv"));

/// Compiled fragment stage of `shaders/mesh.slang`.
const FRAGMENT_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mesh.frag.spv"));

/// Name `slangc` gives to the entry point of every compiled stage.
const SHADER_ENTRY_POINT: &std::ffi::CStr = c"main";

/// Descriptor set that holds the values shared by a whole frame.
pub(crate) const FRAME_SET: u32 = 0;

/// Descriptor set that holds the texture of the mesh being drawn.
pub(crate) const TEXTURE_SET: u32 = 1;

/// Most textures that can exist at once.
const MAX_TEXTURES: u32 = 1024;

/// Sharpest anisotropic filtering asked for, when the card allows it.
const MAX_ANISOTROPY: f32 = 16.0;

/// Anisotropy level that amounts to no anisotropic filtering.
const NO_ANISOTROPY: f32 = 1.0;

/// Width of rasterised lines, in pixels; Vulkan wants a value even for
/// filled triangles.
const LINE_WIDTH: f32 = 1.0;

/// Depth of the far plane with reversed depth; also what the depth buffer is
/// cleared to.
pub(crate) const FAR_DEPTH: f32 = 0.0;

/// Values shared by every mesh of a frame; mirrors `FrameUniforms` in the
/// shader.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct FrameUniforms {
    pub(crate) direction_to_sun: [f32; 4],
    pub(crate) sun_radiance: [f32; 4],
    pub(crate) ambient_radiance: [f32; 4],
}

/// Values that change with each mesh drawn; mirrors `ObjectConstants` in the
/// shader.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct ObjectConstants {
    pub(crate) clip_from_local: [f32; 16],
    pub(crate) world_axes: [[f32; 4]; 3],
    pub(crate) tint: [f32; 4],
}

/// The mesh pipeline with the layouts, sampler and descriptor pool it needs.
pub(crate) struct MeshPipeline {
    gpu: Arc<Gpu>,
    frame_set_layout: vk::DescriptorSetLayout,
    texture_set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    descriptor_pool: vk::DescriptorPool,
    sampler: vk::Sampler,
    pipeline: vk::Pipeline,
}

impl MeshPipeline {
    /// Builds the pipeline for a colour target of the given format, with room
    /// for `frame_set_count` sets of per-frame values.
    pub(crate) fn new(
        gpu: &Arc<Gpu>,
        color_format: vk::Format,
        frame_set_count: u32,
    ) -> Result<Self, RenderError> {
        let mut pipeline = Self {
            gpu: Arc::clone(gpu),
            frame_set_layout: vk::DescriptorSetLayout::null(),
            texture_set_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            descriptor_pool: vk::DescriptorPool::null(),
            sampler: vk::Sampler::null(),
            pipeline: vk::Pipeline::null(),
        };
        pipeline.frame_set_layout = pipeline.create_set_layout(
            vk::DescriptorType::UNIFORM_BUFFER,
            vk::ShaderStageFlags::FRAGMENT,
        )?;
        pipeline.texture_set_layout = pipeline.create_set_layout(
            vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
            vk::ShaderStageFlags::FRAGMENT,
        )?;
        pipeline.create_layout_pool_and_sampler(frame_set_count)?;
        pipeline.pipeline = pipeline.create_pipeline(color_format)?;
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

    /// Creates the descriptor set that exposes a frame's uniform buffer.
    pub(crate) fn create_frame_set(
        &self,
        uniforms: vk::Buffer,
    ) -> Result<vk::DescriptorSet, RenderError> {
        let set = self.allocate_set(self.frame_set_layout)?;
        let buffer_info = [vk::DescriptorBufferInfo::default()
            .buffer(uniforms)
            .range(vk::WHOLE_SIZE)];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
            .buffer_info(&buffer_info);
        // SAFETY: the set was just allocated and is not in use; the buffer
        // belongs to this device.
        unsafe { self.gpu.device.update_descriptor_sets(&[write], &[]) };
        Ok(set)
    }

    /// Creates the descriptor set that exposes a texture to the shader.
    pub(crate) fn create_texture_set(
        &self,
        view: vk::ImageView,
    ) -> Result<vk::DescriptorSet, RenderError> {
        let set = self.allocate_set(self.texture_set_layout)?;
        let image_info = [vk::DescriptorImageInfo::default()
            .sampler(self.sampler)
            .image_view(view)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .image_info(&image_info);
        // SAFETY: the set was just allocated and is not in use; the view and
        // the sampler belong to this device.
        unsafe { self.gpu.device.update_descriptor_sets(&[write], &[]) };
        Ok(set)
    }

    fn allocate_set(
        &self,
        layout: vk::DescriptorSetLayout,
    ) -> Result<vk::DescriptorSet, RenderError> {
        let layouts = [layout];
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

    /// Creates the layout of a set with a single binding.
    fn create_set_layout(
        &self,
        descriptor_type: vk::DescriptorType,
        stages: vk::ShaderStageFlags,
    ) -> Result<vk::DescriptorSetLayout, RenderError> {
        let bindings = [vk::DescriptorSetLayoutBinding::default()
            .descriptor_type(descriptor_type)
            .descriptor_count(1)
            .stage_flags(stages)];
        let create_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        // SAFETY: the device is alive and `create_info` is fully initialised.
        Ok(unsafe {
            self.gpu
                .device
                .create_descriptor_set_layout(&create_info, None)?
        })
    }

    fn create_layout_pool_and_sampler(&mut self, frame_set_count: u32) -> Result<(), RenderError> {
        let set_layouts = [self.frame_set_layout, self.texture_set_layout];
        let push_constants = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT)
            .size(size_as_u32::<ObjectConstants>()?)];
        let layout_info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&set_layouts)
            .push_constant_ranges(&push_constants);

        let pool_sizes = [
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::UNIFORM_BUFFER)
                .descriptor_count(frame_set_count),
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .descriptor_count(MAX_TEXTURES),
        ];
        let pool_info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(frame_set_count + MAX_TEXTURES)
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

    fn create_pipeline(&self, color_format: vk::Format) -> Result<vk::Pipeline, RenderError> {
        let vertex_attributes = [
            vertex_attribute(
                0,
                vk::Format::R32G32B32_SFLOAT,
                offset_of!(Vertex, position),
            )?,
            vertex_attribute(1, vk::Format::R32G32B32_SFLOAT, offset_of!(Vertex, normal))?,
            vertex_attribute(2, vk::Format::R32G32_SFLOAT, offset_of!(Vertex, uv))?,
        ];
        create_graphics_pipeline(
            &self.gpu,
            &PipelineDescription {
                vertex_shader: VERTEX_SHADER,
                fragment_shader: FRAGMENT_SHADER,
                vertex_stride: size_as_u32::<Vertex>()?,
                vertex_attributes: &vertex_attributes,
                topology: vk::PrimitiveTopology::TRIANGLE_LIST,
                cull_mode: vk::CullModeFlags::BACK,
                layout: self.layout,
                color_format,
            },
        )
    }
}

/// What distinguishes one graphics pipeline of the renderer from another.
pub(crate) struct PipelineDescription<'a> {
    /// Compiled vertex stage.
    pub(crate) vertex_shader: &'a [u8],
    /// Compiled fragment stage.
    pub(crate) fragment_shader: &'a [u8],
    /// Size of one vertex, in bytes.
    pub(crate) vertex_stride: u32,
    /// Where each shader input is found in a vertex.
    pub(crate) vertex_attributes: &'a [vk::VertexInputAttributeDescription],
    /// What the vertices form: triangles or lines.
    pub(crate) topology: vk::PrimitiveTopology,
    /// Which side of a triangle is not drawn.
    pub(crate) cull_mode: vk::CullModeFlags,
    /// Layout the pipeline's descriptor sets and push constants follow.
    pub(crate) layout: vk::PipelineLayout,
    /// Format of the colour target.
    pub(crate) color_format: vk::Format,
}

/// Builds a pipeline that draws into the renderer's colour and depth targets,
/// with the reversed depth test every pipeline of the renderer shares.
pub(crate) fn create_graphics_pipeline(
    gpu: &Arc<Gpu>,
    description: &PipelineDescription<'_>,
) -> Result<vk::Pipeline, RenderError> {
    let vertex_module = ShaderModule::new(gpu, description.vertex_shader)?;
    let fragment_module = ShaderModule::new(gpu, description.fragment_shader)?;
    let stages = [
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::VERTEX)
            .module(vertex_module.handle)
            .name(SHADER_ENTRY_POINT),
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::FRAGMENT)
            .module(fragment_module.handle)
            .name(SHADER_ENTRY_POINT),
    ];

    let vertex_bindings = [vk::VertexInputBindingDescription::default()
        .stride(description.vertex_stride)
        .input_rate(vk::VertexInputRate::VERTEX)];
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_binding_descriptions(&vertex_bindings)
        .vertex_attribute_descriptions(description.vertex_attributes);
    let input_assembly =
        vk::PipelineInputAssemblyStateCreateInfo::default().topology(description.topology);
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let rasterization = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(description.cull_mode)
        .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
        .line_width(LINE_WIDTH);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let depth_stencil = vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(true)
        .depth_write_enable(true)
        .depth_compare_op(vk::CompareOp::GREATER);
    let blend_attachments = [vk::PipelineColorBlendAttachmentState::default()
        .color_write_mask(vk::ColorComponentFlags::RGBA)];
    let color_blend =
        vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend_attachments);
    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let color_formats = [description.color_format];
    let mut rendering = vk::PipelineRenderingCreateInfo::default()
        .color_attachment_formats(&color_formats)
        .depth_attachment_format(DEPTH_FORMAT);

    let create_info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&input_assembly)
        .viewport_state(&viewport)
        .rasterization_state(&rasterization)
        .multisample_state(&multisample)
        .depth_stencil_state(&depth_stencil)
        .color_blend_state(&color_blend)
        .dynamic_state(&dynamic)
        .layout(description.layout)
        .push_next(&mut rendering);
    // SAFETY: the shader modules and the layout belong to this device and
    // every structure `create_info` points to lives until the call returns.
    let pipelines = unsafe {
        gpu.device
            .create_graphics_pipelines(vk::PipelineCache::null(), &[create_info], None)
            .map_err(|(_, error)| error)?
    };
    pipelines
        .first()
        .copied()
        .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))
}

impl Drop for MeshPipeline {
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
            device.destroy_descriptor_set_layout(self.texture_set_layout, None);
            device.destroy_descriptor_set_layout(self.frame_set_layout, None);
        }
    }
}

/// A compiled shader stage, needed only while a pipeline is being built.
struct ShaderModule {
    gpu: Arc<Gpu>,
    handle: vk::ShaderModule,
}

impl ShaderModule {
    fn new(gpu: &Arc<Gpu>, spirv: &[u8]) -> Result<Self, RenderError> {
        let code = ash::util::read_spv(&mut Cursor::new(spirv)).map_err(RenderError::Shader)?;
        let create_info = vk::ShaderModuleCreateInfo::default().code(&code);
        // SAFETY: `code` holds whole SPIR-V words produced by `slangc`.
        let handle = unsafe { gpu.device.create_shader_module(&create_info, None)? };
        Ok(Self {
            gpu: Arc::clone(gpu),
            handle,
        })
    }
}

impl Drop for ShaderModule {
    fn drop(&mut self) {
        // SAFETY: the module belongs to this device and pipelines keep no
        // reference to it once created.
        unsafe { self.gpu.device.destroy_shader_module(self.handle, None) };
    }
}

/// Size of a type shared with shaders, as Vulkan wants it.
pub(crate) fn size_as_u32<T>() -> Result<u32, RenderError> {
    u32::try_from(size_of::<T>()).map_err(|_| RenderError::ResourceTooLarge)
}

/// Describes where one shader input is found in a vertex.
pub(crate) fn vertex_attribute(
    location: u32,
    format: vk::Format,
    offset: usize,
) -> Result<vk::VertexInputAttributeDescription, RenderError> {
    Ok(vk::VertexInputAttributeDescription::default()
        .location(location)
        .format(format)
        .offset(u32::try_from(offset).map_err(|_| RenderError::ResourceTooLarge)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Size Vulkan guarantees for push constants on every device.
    const GUARANTEED_PUSH_CONSTANT_SIZE: usize = 128;

    #[test]
    fn object_constants_fit_in_the_guaranteed_push_constant_size() {
        assert!(size_of::<ObjectConstants>() <= GUARANTEED_PUSH_CONSTANT_SIZE);
    }

    #[test]
    fn embedded_shaders_are_whole_spirv_words() {
        for shader in [VERTEX_SHADER, FRAGMENT_SHADER] {
            assert!(ash::util::read_spv(&mut Cursor::new(shader)).is_ok());
        }
    }
}
