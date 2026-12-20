//! The pipeline that draws debug lines.

use std::mem::offset_of;
use std::sync::Arc;

use ash::vk;
use bytemuck::{Pod, Zeroable};

use crate::error::RenderError;
use crate::gpu::Gpu;
use crate::pipeline::{
    Blend, DepthUse, PipelineDescription, Shape, create_graphics_pipeline, size_as_u32,
    vertex_attribute,
};

/// Compiled vertex stage of `shaders/lines.slang`.
const VERTEX_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lines.vert.spv"));

/// Compiled fragment stage of `shaders/lines.slang`.
const FRAGMENT_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lines.frag.spv"));

/// Number of ends of a line.
pub(crate) const VERTICES_PER_LINE: usize = 2;

/// Most lines that can be drawn in one frame.
pub(crate) const MAX_LINES: usize = 8192;

/// One end of a line; mirrors `VertexInput` in the shader.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct LineVertex {
    /// Position relative to the camera, in world axes.
    pub(crate) position: [f32; 3],
    /// Linear colour.
    pub(crate) color: [f32; 3],
}

/// Values shared by every line of a frame; mirrors `LineConstants` in the
/// shader.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct LineConstants {
    pub(crate) clip_from_camera_relative: [f32; 16],
}

/// The line pipeline and its layout.
pub(crate) struct LinePipeline {
    gpu: Arc<Gpu>,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
}

impl LinePipeline {
    /// Builds the pipeline for a colour target of the given format.
    pub(crate) fn new(gpu: &Arc<Gpu>, color_format: vk::Format) -> Result<Self, RenderError> {
        let push_constants = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::VERTEX)
            .size(size_as_u32::<LineConstants>()?)];
        let layout_info =
            vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&push_constants);
        // SAFETY: the device is alive and `layout_info` is fully initialised.
        let layout = unsafe { gpu.device.create_pipeline_layout(&layout_info, None)? };
        // The layout is stored before anything else can fail, so that it is
        // destroyed on drop.
        let mut pipeline = Self {
            gpu: Arc::clone(gpu),
            layout,
            pipeline: vk::Pipeline::null(),
        };

        let vertex_attributes = [
            vertex_attribute(
                0,
                vk::Format::R32G32B32_SFLOAT,
                offset_of!(LineVertex, position),
            )?,
            vertex_attribute(
                1,
                vk::Format::R32G32B32_SFLOAT,
                offset_of!(LineVertex, color),
            )?,
        ];
        pipeline.pipeline = create_graphics_pipeline(
            gpu,
            &PipelineDescription {
                shape: Shape::Vertices {
                    vertex_shader: VERTEX_SHADER,
                    vertex_stride: size_as_u32::<LineVertex>()?,
                    vertex_attributes: &vertex_attributes,
                    topology: vk::PrimitiveTopology::LINE_LIST,
                },
                fragment_shader: Some(FRAGMENT_SHADER),
                cull_mode: vk::CullModeFlags::NONE,
                layout,
                color_formats: &[color_format],
                blend: Blend::Replace,
                depth: DepthUse::TestedAndWritten,
            },
        )?;
        Ok(pipeline)
    }

    /// The Vulkan handle of the pipeline.
    pub(crate) fn handle(&self) -> vk::Pipeline {
        self.pipeline
    }

    /// The layout push constants are bound against.
    pub(crate) fn layout(&self) -> vk::PipelineLayout {
        self.layout
    }
}

impl Drop for LinePipeline {
    fn drop(&mut self) {
        // SAFETY: both objects belong to this device, destroying a null
        // handle is allowed, and the renderer waits for the device to be idle
        // before dropping resources.
        unsafe {
            self.gpu.device.destroy_pipeline(self.pipeline, None);
            self.gpu.device.destroy_pipeline_layout(self.layout, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn embedded_shaders_are_whole_spirv_words() {
        for shader in [VERTEX_SHADER, FRAGMENT_SHADER] {
            assert!(ash::util::read_spv(&mut Cursor::new(shader)).is_ok());
        }
    }
}
