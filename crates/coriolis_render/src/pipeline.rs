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
    /// Triangles a vertex shader makes up from the index of each vertex,
    /// reading no vertex buffer: the one triangle that covers the screen,
    /// of three vertices, or the squares the probes of indirect light are
    /// drawn on.
    Generated {
        /// Compiled vertex stage.
        vertex_shader: &'a [u8],
    },
}

/// What a pipeline does with the depth buffer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DepthUse {
    /// It draws without one.
    Absent,
    /// It draws with one attached, which it neither tests nor writes.
    Ignored,
    /// It keeps what is nearest, with the reversed depth test every
    /// pipeline of the renderer that tests shares, and writes it.
    TestedAndWritten,
    /// It draws only what is nearer than what the depth buffer holds, with
    /// the same test, and leaves the buffer as it is: what is seen through
    /// leaves the depth of what is behind it.
    Tested,
}

/// How a pipeline's colours meet what the images already hold.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Blend {
    /// They replace it.
    Replace,
    /// The fragment shader gives two colours: the first is added to what
    /// the image holds once that is multiplied by the second, what lets
    /// through each colour of the light from behind.
    Filter,
}

/// What distinguishes one graphics pipeline of the renderer from another.
pub(crate) struct PipelineDescription<'a> {
    /// Where what it draws comes from.
    pub(crate) shape: Shape<'a>,
    /// Compiled fragment stage; none for a pipeline that only writes depth,
    /// which the graphics card then draws at its fastest.
    pub(crate) fragment_shader: Option<&'a [u8]>,
    /// Which side of a triangle is not drawn.
    pub(crate) cull_mode: vk::CullModeFlags,
    /// Layout the pipeline's descriptor sets and push constants follow.
    pub(crate) layout: vk::PipelineLayout,
    /// Formats of the colour images, in the order of the fragment
    /// shader's outputs.
    pub(crate) color_formats: &'a [vk::Format],
    /// How its colours meet what the images hold.
    pub(crate) blend: Blend,
    /// What it does with the depth buffer.
    pub(crate) depth: DepthUse,
}

/// Builds a pipeline that draws into colour images and perhaps the depth
/// buffer of the renderer.
pub(crate) fn create_graphics_pipeline(
    gpu: &Arc<Gpu>,
    description: &PipelineDescription<'_>,
) -> Result<vk::Pipeline, RenderError> {
    let shaders = shader_stages(description);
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
    let (vertex_bindings, vertex_attributes, topology) = match description.shape {
        Shape::Vertices {
            vertex_stride,
            vertex_attributes,
            topology,
            ..
        } => (
            vec![
                vk::VertexInputBindingDescription::default()
                    .stride(vertex_stride)
                    .input_rate(vk::VertexInputRate::VERTEX),
            ],
            vertex_attributes,
            topology,
        ),
        Shape::Clusters { .. } | Shape::Generated { .. } => {
            (Vec::new(), &[][..], vk::PrimitiveTopology::TRIANGLE_LIST)
        }
    };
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
        .depth_test_enable(matches!(
            description.depth,
            DepthUse::TestedAndWritten | DepthUse::Tested
        ))
        .depth_write_enable(description.depth == DepthUse::TestedAndWritten)
        .depth_compare_op(vk::CompareOp::GREATER);
    let blend_attachments =
        vec![blend_attachment(description.blend); description.color_formats.len()];
    let color_blend =
        vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend_attachments);
    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let depth_format = match description.depth {
        DepthUse::Absent => vk::Format::UNDEFINED,
        DepthUse::Ignored | DepthUse::TestedAndWritten | DepthUse::Tested => DEPTH_FORMAT,
    };
    let mut rendering = vk::PipelineRenderingCreateInfo::default()
        .color_attachment_formats(description.color_formats)
        .depth_attachment_format(depth_format);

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
    if !matches!(description.shape, Shape::Clusters { .. }) {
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

/// The shaders of a pipeline, each with its stage, in the order they run.
fn shader_stages<'a>(
    description: &PipelineDescription<'a>,
) -> Vec<(vk::ShaderStageFlags, &'a [u8])> {
    let mut stages = match description.shape {
        Shape::Vertices { vertex_shader, .. } | Shape::Generated { vertex_shader } => {
            vec![(vk::ShaderStageFlags::VERTEX, vertex_shader)]
        }
        Shape::Clusters {
            task_shader,
            mesh_shader,
        } => vec![
            (vk::ShaderStageFlags::TASK_EXT, task_shader),
            (vk::ShaderStageFlags::MESH_EXT, mesh_shader),
        ],
    };
    stages.extend(
        description
            .fragment_shader
            .map(|fragment| (vk::ShaderStageFlags::FRAGMENT, fragment)),
    );
    stages
}

/// How one colour image of a pipeline meets what it already holds.
fn blend_attachment(blend: Blend) -> vk::PipelineColorBlendAttachmentState {
    match blend {
        Blend::Replace => vk::PipelineColorBlendAttachmentState::default(),
        Blend::Filter => vk::PipelineColorBlendAttachmentState::default()
            .blend_enable(true)
            .src_color_blend_factor(vk::BlendFactor::ONE)
            .dst_color_blend_factor(vk::BlendFactor::SRC1_COLOR)
            .color_blend_op(vk::BlendOp::ADD)
            .src_alpha_blend_factor(vk::BlendFactor::ZERO)
            .dst_alpha_blend_factor(vk::BlendFactor::ONE)
            .alpha_blend_op(vk::BlendOp::ADD),
    }
    .color_write_mask(vk::ColorComponentFlags::RGBA)
}

/// Builds a compute pipeline of `layout` from a compiled compute stage.
pub(crate) fn create_compute_pipeline(
    gpu: &Arc<Gpu>,
    layout: vk::PipelineLayout,
    spirv: &[u8],
) -> Result<vk::Pipeline, RenderError> {
    let module = ShaderModule::new(gpu, spirv)?;
    let stage = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .module(module.handle())
        .name(SHADER_ENTRY_POINT);
    let create_info = vk::ComputePipelineCreateInfo::default()
        .stage(stage)
        .layout(layout);
    // SAFETY: the module and the layout belong to this device and every
    // structure `create_info` points to lives until the call returns.
    let pipelines = unsafe {
        gpu.device
            .create_compute_pipelines(vk::PipelineCache::null(), &[create_info], None)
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
