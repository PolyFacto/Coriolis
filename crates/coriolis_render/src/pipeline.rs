//! What every pipeline of the renderer is built with.

use std::io::Cursor;
use std::mem::size_of;
use std::sync::Arc;

use ash::vk;

use crate::error::RenderError;
use crate::gpu::{DEPTH_FORMAT, Gpu};

/// Name `slangc` gives to the entry point of every compiled stage.
pub(crate) const SHADER_ENTRY_POINT: &std::ffi::CStr = c"main";

/// Width of rasterised lines, in pixels; Vulkan wants a value even for
/// filled triangles.
const LINE_WIDTH: f32 = 1.0;

/// Depth of the far plane with reversed depth; also what the depth buffer is
/// cleared to.
pub(crate) const FAR_DEPTH: f32 = 0.0;

/// Where the triangles or the lines a pipeline draws come from.
pub(crate) enum Shape<'a> {
    /// From a vertex buffer, through a vertex shader.
    Vertices {
        /// Compiled vertex stage.
        vertex_shader: &'a [u8],
        /// Size of one vertex, in bytes.
        vertex_stride: u32,
        /// Where each shader input is found in a vertex.
        vertex_attributes: &'a [vk::VertexInputAttributeDescription],
        /// What the vertices form: triangles or lines.
        topology: vk::PrimitiveTopology,
    },
    /// From clusters of triangles, through a task and a mesh shader.
    Clusters {
        /// Compiled task stage.
        task_shader: &'a [u8],
        /// Compiled mesh stage.
        mesh_shader: &'a [u8],
    },
}

/// What distinguishes one graphics pipeline of the renderer from another.
pub(crate) struct PipelineDescription<'a> {
    /// Where what it draws comes from.
    pub(crate) shape: Shape<'a>,
    /// Compiled fragment stage.
    pub(crate) fragment_shader: &'a [u8],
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
    let fragment = (vk::ShaderStageFlags::FRAGMENT, description.fragment_shader);
    let shaders = match description.shape {
        Shape::Vertices { vertex_shader, .. } => {
            vec![(vk::ShaderStageFlags::VERTEX, vertex_shader), fragment]
        }
        Shape::Clusters {
            task_shader,
            mesh_shader,
        } => vec![
            (vk::ShaderStageFlags::TASK_EXT, task_shader),
            (vk::ShaderStageFlags::MESH_EXT, mesh_shader),
            fragment,
        ],
    };
    let mut modules = Vec::with_capacity(shaders.len());
    for (stage, spirv) in shaders {
        modules.push((stage, ShaderModule::new(gpu, spirv)?));
    }
    let stages: Vec<_> = modules
        .iter()
        .map(|(stage, module)| {
            vk::PipelineShaderStageCreateInfo::default()
                .stage(*stage)
                .module(module.handle())
                .name(SHADER_ENTRY_POINT)
        })
        .collect();

    // Only a pipeline that reads a vertex buffer says how.
    let (vertex_stride, vertex_attributes, topology) = match description.shape {
        Shape::Vertices {
            vertex_stride,
            vertex_attributes,
            topology,
            ..
        } => (vertex_stride, vertex_attributes, topology),
        Shape::Clusters { .. } => (0, &[][..], vk::PrimitiveTopology::TRIANGLE_LIST),
    };
    let vertex_bindings = [vk::VertexInputBindingDescription::default()
        .stride(vertex_stride)
        .input_rate(vk::VertexInputRate::VERTEX)];
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_binding_descriptions(&vertex_bindings)
        .vertex_attribute_descriptions(vertex_attributes);
    let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(topology);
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

    let mut create_info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .viewport_state(&viewport)
        .rasterization_state(&rasterization)
        .multisample_state(&multisample)
        .depth_stencil_state(&depth_stencil)
        .color_blend_state(&color_blend)
        .dynamic_state(&dynamic)
        .layout(description.layout)
        .push_next(&mut rendering);
    if matches!(description.shape, Shape::Vertices { .. }) {
        create_info = create_info
            .vertex_input_state(&vertex_input)
            .input_assembly_state(&input_assembly);
    }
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

/// A compiled shader stage, needed only while a pipeline is being built.
pub(crate) struct ShaderModule {
    gpu: Arc<Gpu>,
    handle: vk::ShaderModule,
}

impl ShaderModule {
    /// Hands a compiled stage to the graphics card.
    pub(crate) fn new(gpu: &Arc<Gpu>, spirv: &[u8]) -> Result<Self, RenderError> {
        let code = ash::util::read_spv(&mut Cursor::new(spirv)).map_err(RenderError::Shader)?;
        let create_info = vk::ShaderModuleCreateInfo::default().code(&code);
        // SAFETY: `code` holds whole SPIR-V words produced by `slangc`.
        let handle = unsafe { gpu.device.create_shader_module(&create_info, None)? };
        Ok(Self {
            gpu: Arc::clone(gpu),
            handle,
        })
    }

    /// The Vulkan handle of the module.
    pub(crate) fn handle(&self) -> vk::ShaderModule {
        self.handle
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
