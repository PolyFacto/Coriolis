//! The image a renderer without a window draws into, and reading it back.

use std::sync::Arc;

use ash::vk;
use coriolis_core::image::{BYTES_PER_PIXEL, Image, Rgba8};

use crate::buffer::Buffer;
use crate::error::RenderError;
use crate::gpu::{Gpu, IMAGE_FORMAT};
use crate::texture::{GpuImage, ImageDescription, ImageKind, depth_buffer};

/// Alpha of every pixel read back: a window shows its pixels opaque,
/// whatever the shaders wrote in alpha.
const OPAQUE: u8 = u8::MAX;

/// A picture drawn without a window: its colour image, the depth buffer
/// that goes with it, and where the picture is copied for the CPU to read.
pub(crate) struct ImageTarget {
    gpu: Arc<Gpu>,
    color: GpuImage,
    depth: GpuImage,
    extent: vk::Extent2D,
    readback: Buffer,
    /// Whether a frame was drawn into it.
    has_frame: bool,
}

impl ImageTarget {
    /// Creates the images a frame of `extent` is drawn into.
    pub(crate) fn new(gpu: &Arc<Gpu>, extent: vk::Extent2D) -> Result<Self, RenderError> {
        let color = GpuImage::new(
            gpu,
            &ImageDescription {
                name: "drawn picture",
                format: IMAGE_FORMAT,
                extent,
                mip_levels: 1,
                usage: vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
                aspect: vk::ImageAspectFlags::COLOR,
                kind: ImageKind::Flat,
            },
        )?;
        let depth = depth_buffer(gpu, extent)?;
        let readback = Buffer::cpu_readable(
            gpu,
            "drawn picture read back",
            picture_bytes(extent)?,
            vk::BufferUsageFlags::TRANSFER_DST,
        )?;
        Ok(Self {
            gpu: Arc::clone(gpu),
            color,
            depth,
            extent,
            readback,
            has_frame: false,
        })
    }

    /// Size of the picture, in pixels.
    pub(crate) fn extent(&self) -> vk::Extent2D {
        self.extent
    }

    /// The colour image frames are drawn into.
    pub(crate) fn color(&self) -> &GpuImage {
        &self.color
    }

    /// The depth buffer frames are drawn with.
    pub(crate) fn depth(&self) -> &GpuImage {
        &self.depth
    }

    /// Notes that a frame was drawn into it, and left it ready to be
    /// copied from.
    pub(crate) fn note_frame(&mut self) {
        self.has_frame = true;
    }

    /// Copies the latest frame drawn into it to main memory. The graphics
    /// card must be done with every frame.
    pub(crate) fn read(&self, pool: vk::CommandPool) -> Result<Image, RenderError> {
        if !self.has_frame {
            return Err(RenderError::NoPicture);
        }
        let region = vk::BufferImageCopy::default()
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            })
            .image_extent(self.extent.into());
        let device = &self.gpu.device;
        self.gpu.run_commands(pool, |commands| {
            // SAFETY: the image was left by its last frame in the layout of
            // a copy source, was created for it, and the buffer holds the
            // whole picture. The barrier makes the copy visible to the CPU.
            unsafe {
                device.cmd_copy_image_to_buffer(
                    commands,
                    self.color.handle(),
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    self.readback.handle(),
                    &[region],
                );
                device.cmd_pipeline_barrier(
                    commands,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::HOST,
                    vk::DependencyFlags::empty(),
                    &[vk::MemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(vk::AccessFlags::HOST_READ)],
                    &[],
                    &[],
                );
            }
        })?;
        let bytes = self.readback.read(picture_bytes(self.extent)?)?;
        Image::from_pixels(self.extent.width, self.extent.height, rgba_from_bgra(bytes))
            .map_err(|_| RenderError::ResourceTooLarge)
    }
}

/// Size of a picture of `extent`, in bytes.
fn picture_bytes(extent: vk::Extent2D) -> Result<usize, RenderError> {
    usize::try_from(u64::from(extent.width) * u64::from(extent.height))
        .ok()
        .and_then(|pixels| pixels.checked_mul(BYTES_PER_PIXEL))
        .ok_or(RenderError::ResourceTooLarge)
}

/// Pixels stored blue, green, red and alpha, as [`IMAGE_FORMAT`] holds
/// them, turned into red, green, blue and an opaque alpha.
fn rgba_from_bgra(bytes: &[u8]) -> Vec<u8> {
    bytes
        .chunks_exact(BYTES_PER_PIXEL)
        .flat_map(|pixel| -> Rgba8 { [pixel[2], pixel[1], pixel[0], OPAQUE] })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_read_back_are_reordered_and_opaque() {
        assert_eq!(IMAGE_FORMAT, vk::Format::B8G8R8A8_SRGB);
        let read = rgba_from_bgra(&[10, 20, 30, 0, 1, 2, 3, 128]);
        assert_eq!(read, [30, 20, 10, OPAQUE, 3, 2, 1, OPAQUE]);
    }

    #[test]
    fn a_picture_takes_four_bytes_a_pixel() {
        let extent = vk::Extent2D {
            width: 1920,
            height: 1080,
        };
        assert_eq!(picture_bytes(extent).unwrap(), 1920 * 1080 * 4);
    }
}
