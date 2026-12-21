//! The images the geometry passes draw into besides the depth buffer: what
//! each pixel is made of, the G-buffer the lighting pass reads, and the
//! scene colour in high dynamic range, which holds the light the surfaces
//! emit and to which the lighting pass adds the light they reflect; the
//! motion of each pixel since the previous frame, which the temporal
//! anti-aliasing reprojects its history with. With
//! them, the count of how many times each pixel was drawn, which the
//! overdraw view shows. They are the size of the images drawn, and replaced
//! with them.

use std::sync::Arc;

use ash::vk;
use gpu_allocator::MemoryLocation;

use crate::buffer::Buffer;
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

/// Format of the subsurface colour of foliage, stored as sRGB.
pub(crate) const SUBSURFACE_FORMAT: vk::Format = vk::Format::R8G8B8A8_SRGB;

/// Format of the motion of each pixel since the previous frame, in shares
/// of the screen across and down: two half floats.
pub(crate) const MOTION_FORMAT: vk::Format = vk::Format::R16G16_SFLOAT;

/// Format of the scene colour: linear light in half floats.
pub(crate) const SCENE_COLOUR_FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;

/// Formats of the images the geometry passes draw into, in the order of
/// the outputs of their fragment shader.
pub(crate) const GEOMETRY_FORMATS: [vk::Format; GEOMETRY_IMAGE_COUNT] = [
    BASE_COLOUR_FORMAT,
    NORMAL_FORMAT,
    SURFACE_FORMAT,
    SUBSURFACE_FORMAT,
    MOTION_FORMAT,
    SCENE_COLOUR_FORMAT,
];

/// Number of images the geometry passes draw into besides the depth
/// buffer.
pub(crate) const GEOMETRY_IMAGE_COUNT: usize = 6;

/// Names of those images, for the memory allocator, in the same order.
const NAMES: [&str; GEOMETRY_IMAGE_COUNT] = [
    "G-buffer base colour",
    "G-buffer normal",
    "G-buffer surface",
    "G-buffer subsurface",
    "G-buffer motion",
    "scene colour",
];

/// Bytes the count of one pixel takes: one 32-bit word.
const OVERDRAW_BYTES_PER_PIXEL: usize = size_of::<u32>();

/// The images the geometry passes draw into besides the depth buffer, and
/// the count of what drew each pixel.
pub(crate) struct GBuffer {
    /// In the order of [`GEOMETRY_FORMATS`].
    images: Vec<GpuImage>,
    /// One word per pixel, row by row.
    overdraw: Buffer,
}

impl GBuffer {
    /// Creates the images for frames of `extent`, with nothing in them.
    pub(crate) fn new(gpu: &Arc<Gpu>, extent: vk::Extent2D) -> Result<Self, RenderError> {
        let mut images = Vec::with_capacity(GEOMETRY_IMAGE_COUNT);
        for (name, format) in NAMES.into_iter().zip(GEOMETRY_FORMATS) {
            let mut usage = vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED;
            // The temporal anti-aliasing writes the picture of the frame
            // into the scene colour.
            if format == SCENE_COLOUR_FORMAT {
                usage |= vk::ImageUsageFlags::STORAGE;
            }
            images.push(GpuImage::new(
                gpu,
                &ImageDescription {
                    name,
                    format,
                    extent,
                    mip_levels: 1,
                    usage,
                    aspect: vk::ImageAspectFlags::COLOR,
                    kind: ImageKind::Flat,
                },
            )?);
        }
        let pixels = usize::try_from(u64::from(extent.width) * u64::from(extent.height))
            .map_err(|_| RenderError::ResourceTooLarge)?;
        let overdraw = Buffer::new(
            gpu,
            "overdraw counts",
            pixels * OVERDRAW_BYTES_PER_PIXEL,
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
            MemoryLocation::GpuOnly,
        )?;
        Ok(Self { images, overdraw })
    }

    /// The images, in the order of [`GEOMETRY_FORMATS`].
    pub(crate) fn images(&self) -> impl Iterator<Item = vk::Image> + '_ {
        self.images.iter().map(GpuImage::handle)
    }

    /// Views of the images, in the order of [`GEOMETRY_FORMATS`].
    pub(crate) fn views(&self) -> impl Iterator<Item = vk::ImageView> + '_ {
        self.images.iter().map(GpuImage::view)
    }

    /// The count of how many times each pixel was drawn.
    pub(crate) fn overdraw(&self) -> vk::Buffer {
        self.overdraw.handle()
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
    fn the_images_take_twenty_eight_bytes_a_pixel() {
        let per_pixel: u64 = GEOMETRY_FORMATS.into_iter().map(texel_bytes).sum();
        assert_eq!(per_pixel, 28);
        // About 58 MB at 1920 by 1080, the depth buffer's 8 MB and the
        // overdraw counts' 8 MB besides.
        assert_eq!(per_pixel * 1920 * 1080, 58_060_800);
        assert_eq!(OVERDRAW_BYTES_PER_PIXEL * 1920 * 1080, 8_294_400);
        // The scene colour is the last: the lighting pass adds to it.
        assert_eq!(GEOMETRY_FORMATS.last(), Some(&SCENE_COLOUR_FORMAT));
    }
}
