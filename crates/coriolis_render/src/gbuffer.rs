//! The images the geometry passes draw into besides the depth buffer: what
//! each pixel is made of, the G-buffer the lighting pass reads, and the
//! scene colour in high dynamic range, which holds the light the surfaces
//! emit and to which the lighting pass adds the light they reflect. They
//! are the size of the images drawn, and replaced with them.

use std::sync::Arc;

use ash::vk;

use crate::error::RenderError;
use crate::gpu::Gpu;
use crate::texture::{GpuImage, ImageDescription, ImageKind};

/// Format of the base colour, stored as sRGB, and of the ambient occlusion
/// in alpha.
pub(crate) const BASE_COLOUR_FORMAT: vk::Format = vk::Format::R8G8B8A8_SRGB;

/// Format of the normal in the axes of the world, ten bits a component.
pub(crate) const NORMAL_FORMAT: vk::Format = vk::Format::A2B10G10R10_UNORM_PACK32;

/// Format of the roughness, the metal and the shading model.
pub(crate) const SURFACE_FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;

/// Format of the scene colour: linear light in half floats.
pub(crate) const SCENE_COLOUR_FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;

/// Formats of the images the geometry passes draw into, in the order of
/// the outputs of their fragment shader.
pub(crate) const GEOMETRY_FORMATS: [vk::Format; GEOMETRY_IMAGE_COUNT] = [
    BASE_COLOUR_FORMAT,
    NORMAL_FORMAT,
    SURFACE_FORMAT,
    SCENE_COLOUR_FORMAT,
];

/// Number of images the geometry passes draw into besides the depth
/// buffer.
pub(crate) const GEOMETRY_IMAGE_COUNT: usize = 4;

/// Names of those images, for the memory allocator, in the same order.
const NAMES: [&str; GEOMETRY_IMAGE_COUNT] = [
    "G-buffer base colour",
    "G-buffer normal",
    "G-buffer surface",
    "scene colour",
];

/// The images the geometry passes draw into besides the depth buffer.
pub(crate) struct GBuffer {
    /// In the order of [`GEOMETRY_FORMATS`].
    images: Vec<GpuImage>,
}

impl GBuffer {
    /// Creates the images for frames of `extent`, with nothing in them.
    pub(crate) fn new(gpu: &Arc<Gpu>, extent: vk::Extent2D) -> Result<Self, RenderError> {
        let mut images = Vec::with_capacity(GEOMETRY_IMAGE_COUNT);
        for (name, format) in NAMES.into_iter().zip(GEOMETRY_FORMATS) {
            images.push(GpuImage::new(
                gpu,
                &ImageDescription {
                    name,
                    format,
                    extent,
                    mip_levels: 1,
                    usage: vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
                    aspect: vk::ImageAspectFlags::COLOR,
                    kind: ImageKind::Flat,
                },
            )?);
        }
        Ok(Self { images })
    }

    /// The images, in the order of [`GEOMETRY_FORMATS`].
    pub(crate) fn images(&self) -> impl Iterator<Item = vk::Image> + '_ {
        self.images.iter().map(GpuImage::handle)
    }

    /// Views of the images, in the order of [`GEOMETRY_FORMATS`].
    pub(crate) fn views(&self) -> impl Iterator<Item = vk::ImageView> + '_ {
        self.images.iter().map(GpuImage::view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes a texel of one of the formats takes.
    fn texel_bytes(format: vk::Format) -> u64 {
        match format {
            vk::Format::R16G16B16A16_SFLOAT => 8,
            _ => 4,
        }
    }

    #[test]
    fn the_images_take_twenty_bytes_a_pixel() {
        let per_pixel: u64 = GEOMETRY_FORMATS.into_iter().map(texel_bytes).sum();
        assert_eq!(per_pixel, 20);
        // About 41 MB at 1920 by 1080, the depth buffer's 8 MB besides.
        assert_eq!(per_pixel * 1920 * 1080, 41_472_000);
        // The scene colour is the last: the lighting pass adds to it.
        assert_eq!(GEOMETRY_FORMATS.last(), Some(&SCENE_COLOUR_FORMAT));
    }
}
