//! The images shown in the window, and the depth buffer that goes with them.

use std::sync::Arc;

use ash::vk;

use crate::error::RenderError;
use crate::gpu::{DEPTH_FORMAT, Gpu};
use crate::renderer::Pacing;
use crate::texture::{GpuImage, ImageDescription};

/// Colour formats the renderer prefers to present in, best first. Both store
/// sRGB, so shaders can output linear light.
const PREFERRED_FORMATS: [vk::Format; 2] = [vk::Format::B8G8R8A8_SRGB, vk::Format::R8G8B8A8_SRGB];

/// Images kept ready beyond the minimum the driver needs, so that drawing
/// does not wait for the driver to release one.
const EXTRA_IMAGE_COUNT: u32 = 1;

/// Whether shaders writing to this format must output linear light.
pub(crate) fn is_srgb(format: vk::Format) -> bool {
    PREFERRED_FORMATS.contains(&format)
}

/// One image of the swapchain, ready to be drawn to.
#[derive(Clone, Copy)]
pub(crate) struct Target {
    pub(crate) image: vk::Image,
    pub(crate) view: vk::ImageView,
    /// Signalled when drawing to this image is finished.
    pub(crate) drawn: vk::Semaphore,
}

/// The chain of images presented to the window.
pub(crate) struct Swapchain {
    gpu: Arc<Gpu>,
    handle: vk::SwapchainKHR,
    format: vk::Format,
    extent: vk::Extent2D,
    targets: Vec<Target>,
    depth: GpuImage,
}

impl Swapchain {
    /// Creates a swapchain as close as possible to `requested_extent`.
    ///
    /// Returns `None` when the window currently has no drawable area, as when
    /// it is minimised. `previous` is the swapchain being replaced, if any.
    pub(crate) fn new(
        gpu: &Arc<Gpu>,
        requested_extent: vk::Extent2D,
        pacing: Pacing,
        previous: Option<&Self>,
    ) -> Result<Option<Self>, RenderError> {
        let (surface_loader, surface) = gpu.surface();
        // SAFETY: the surface and the physical device belong to the same
        // live instance.
        let (capabilities, present_modes) = unsafe {
            (
                surface_loader
                    .get_physical_device_surface_capabilities(gpu.physical_device, surface)?,
                surface_loader
                    .get_physical_device_surface_present_modes(gpu.physical_device, surface)?,
            )
        };
        let extent = choose_extent(&capabilities, requested_extent);
        if extent.width == 0 || extent.height == 0 {
            return Ok(None);
        }
        let surface_format = surface_format(gpu)?;

        let depth = GpuImage::new(
            gpu,
            &ImageDescription {
                name: "depth buffer",
                format: DEPTH_FORMAT,
                extent,
                mip_levels: 1,
                // The pyramid of depths is built by reading it.
                usage: vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
                aspect: vk::ImageAspectFlags::DEPTH,
            },
        )?;

        let create_info = vk::SwapchainCreateInfoKHR::default()
            .surface(surface)
            .min_image_count(choose_image_count(&capabilities))
            .image_format(surface_format.format)
            .image_color_space(surface_format.color_space)
            .image_extent(extent)
            .image_array_layers(1)
            .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
            .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
            .pre_transform(capabilities.current_transform)
            .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
            .present_mode(choose_present_mode(&present_modes, pacing))
            .clipped(true)
            .old_swapchain(previous.map_or(vk::SwapchainKHR::null(), |previous| previous.handle));
        // SAFETY: the surface is alive, supports presentation from the chosen
        // queue family, and `previous` is a swapchain of the same surface.
        let handle = unsafe { gpu.swapchain_loader.create_swapchain(&create_info, None)? };
        let mut swapchain = Self {
            gpu: Arc::clone(gpu),
            handle,
            format: surface_format.format,
            extent,
            targets: Vec::new(),
            depth,
        };
        swapchain.create_targets()?;
        Ok(Some(swapchain))
    }

    fn create_targets(&mut self) -> Result<(), RenderError> {
        let device = &self.gpu.device;
        // SAFETY: the swapchain was just created from this device.
        let images = unsafe {
            self.gpu
                .swapchain_loader
                .get_swapchain_images(self.handle)?
        };
        for image in images {
            let view_info = vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(self.format)
                .subresource_range(crate::texture::subresource_range(
                    vk::ImageAspectFlags::COLOR,
                    0,
                    1,
                ));
            // SAFETY: `image` belongs to this swapchain and the view matches
            // its format. A target is pushed as soon as its first object
            // exists, so a later failure still destroys it on drop.
            unsafe {
                let view = device.create_image_view(&view_info, None)?;
                self.targets.push(Target {
                    image,
                    view,
                    drawn: vk::Semaphore::null(),
                });
                let drawn = device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?;
                if let Some(target) = self.targets.last_mut() {
                    target.drawn = drawn;
                }
            }
        }
        Ok(())
    }

    /// The Vulkan handle of the swapchain.
    pub(crate) fn handle(&self) -> vk::SwapchainKHR {
        self.handle
    }

    /// Colour format of the images.
    pub(crate) fn format(&self) -> vk::Format {
        self.format
    }

    /// Size of the images in pixels.
    pub(crate) fn extent(&self) -> vk::Extent2D {
        self.extent
    }

    /// The image the driver handed out under `index`.
    pub(crate) fn target(&self, index: u32) -> Option<Target> {
        self.targets.get(usize::try_from(index).ok()?).copied()
    }

    /// The depth buffer shared by every image.
    pub(crate) fn depth(&self) -> &GpuImage {
        &self.depth
    }
}

impl Drop for Swapchain {
    fn drop(&mut self) {
        // SAFETY: every object belongs to this device, destroying a null
        // semaphore is allowed, and the renderer waits for the device to be
        // idle before dropping or replacing a swapchain.
        unsafe {
            for target in &self.targets {
                self.gpu.device.destroy_semaphore(target.drawn, None);
                self.gpu.device.destroy_image_view(target.view, None);
            }
            self.gpu
                .swapchain_loader
                .destroy_swapchain(self.handle, None);
        }
    }
}

/// The colour format and colour space the window is presented in.
pub(crate) fn surface_format(gpu: &Gpu) -> Result<vk::SurfaceFormatKHR, RenderError> {
    let (surface_loader, surface) = gpu.surface();
    // SAFETY: the surface and the physical device belong to the same live
    // instance.
    let formats = unsafe {
        surface_loader.get_physical_device_surface_formats(gpu.physical_device, surface)?
    };
    choose_format(&formats).ok_or(RenderError::NoSuitableDevice)
}

/// Picks the size of the images: the one the window system imposes, or else
/// the requested one within the limits of the surface.
fn choose_extent(
    capabilities: &vk::SurfaceCapabilitiesKHR,
    requested: vk::Extent2D,
) -> vk::Extent2D {
    if capabilities.current_extent.width != u32::MAX {
        return capabilities.current_extent;
    }
    let (min, max) = (capabilities.min_image_extent, capabilities.max_image_extent);
    vk::Extent2D {
        width: requested.width.clamp(min.width, max.width),
        height: requested.height.clamp(min.height, max.height),
    }
}

/// Picks a preferred sRGB format when the surface offers one, or else
/// whatever it lists first.
fn choose_format(available: &[vk::SurfaceFormatKHR]) -> Option<vk::SurfaceFormatKHR> {
    PREFERRED_FORMATS
        .iter()
        .find_map(|preferred| {
            available.iter().find(|candidate| {
                candidate.format == *preferred
                    && candidate.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
            })
        })
        .or(available.first())
        .copied()
}

/// Asks for a little more than the minimum number of images, within the
/// surface's limit; a limit of zero means there is none.
/// How images reach the window: in step with the display, which every
/// surface offers, or as soon as they are drawn when the surface can.
fn choose_present_mode(available: &[vk::PresentModeKHR], pacing: Pacing) -> vk::PresentModeKHR {
    let preferred: &[vk::PresentModeKHR] = match pacing {
        Pacing::Display => &[],
        Pacing::Unpaced => &[vk::PresentModeKHR::IMMEDIATE, vk::PresentModeKHR::MAILBOX],
    };
    preferred
        .iter()
        .copied()
        .find(|mode| available.contains(mode))
        .unwrap_or(vk::PresentModeKHR::FIFO)
}

fn choose_image_count(capabilities: &vk::SurfaceCapabilitiesKHR) -> u32 {
    let wanted = capabilities.min_image_count + EXTRA_IMAGE_COUNT;
    if capabilities.max_image_count == 0 {
        wanted
    } else {
        wanted.min(capabilities.max_image_count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUESTED: vk::Extent2D = vk::Extent2D {
        width: 5000,
        height: 10,
    };

    fn capabilities(current_width: u32) -> vk::SurfaceCapabilitiesKHR {
        vk::SurfaceCapabilitiesKHR::default()
            .current_extent(vk::Extent2D {
                width: current_width,
                height: 600,
            })
            .min_image_extent(vk::Extent2D {
                width: 100,
                height: 100,
            })
            .max_image_extent(vk::Extent2D {
                width: 4000,
                height: 4000,
            })
            .min_image_count(2)
    }

    fn format(format: vk::Format) -> vk::SurfaceFormatKHR {
        vk::SurfaceFormatKHR {
            format,
            color_space: vk::ColorSpaceKHR::SRGB_NONLINEAR,
        }
    }

    #[test]
    fn the_window_system_extent_wins_when_it_is_imposed() {
        let extent = choose_extent(&capabilities(800), REQUESTED);
        assert_eq!((extent.width, extent.height), (800, 600));
    }

    #[test]
    fn a_free_extent_is_limited_to_what_the_surface_accepts() {
        let extent = choose_extent(&capabilities(u32::MAX), REQUESTED);
        assert_eq!((extent.width, extent.height), (4000, 100));
    }

    #[test]
    fn an_srgb_format_is_preferred_whatever_the_order() {
        let available = [
            format(vk::Format::R8G8B8A8_UNORM),
            format(vk::Format::R8G8B8A8_SRGB),
            format(vk::Format::B8G8R8A8_SRGB),
        ];
        let chosen = choose_format(&available).unwrap();
        assert_eq!(chosen.format, vk::Format::B8G8R8A8_SRGB);
        assert!(is_srgb(chosen.format));
    }

    #[test]
    fn the_first_format_is_used_when_no_preferred_one_exists() {
        let available = [format(vk::Format::R8G8B8A8_UNORM)];
        let chosen = choose_format(&available).unwrap();
        assert_eq!(chosen.format, vk::Format::R8G8B8A8_UNORM);
        assert!(!is_srgb(chosen.format));
        assert!(choose_format(&[]).is_none());
    }

    #[test]
    fn frames_wait_for_the_display_unless_asked_not_to_and_the_surface_can() {
        use vk::PresentModeKHR as Mode;
        let every = [Mode::FIFO, Mode::MAILBOX, Mode::IMMEDIATE];
        assert_eq!(choose_present_mode(&every, Pacing::Display), Mode::FIFO);
        assert_eq!(
            choose_present_mode(&every, Pacing::Unpaced),
            Mode::IMMEDIATE
        );
        assert_eq!(
            choose_present_mode(&[Mode::FIFO, Mode::MAILBOX], Pacing::Unpaced),
            Mode::MAILBOX
        );
        assert_eq!(
            choose_present_mode(&[Mode::FIFO], Pacing::Unpaced),
            Mode::FIFO
        );
    }

    #[test]
    fn image_count_respects_the_surface_limit() {
        assert_eq!(choose_image_count(&capabilities(800)), 3);
        assert_eq!(choose_image_count(&capabilities(800).max_image_count(2)), 2);
    }
}
