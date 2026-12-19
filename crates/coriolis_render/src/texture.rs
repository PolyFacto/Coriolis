//! Textures sampled by shaders, and the image plumbing shared with the
//! depth buffer.

use std::sync::Arc;

use ash::vk;
use coriolis_core::image::Image;
use gpu_allocator::MemoryLocation;
use gpu_allocator::vulkan::{Allocation, AllocationCreateDesc, AllocationScheme};

use crate::buffer::{Buffer, free_allocation};
use crate::error::RenderError;
use crate::gpu::{DEPTH_FORMAT, Gpu, TEXTURE_FORMAT};

/// A change of layout of part of an image, with the accesses and pipeline
/// stages on each side of it.
#[derive(Clone, Copy)]
pub(crate) struct LayoutChange {
    pub(crate) old_layout: vk::ImageLayout,
    pub(crate) new_layout: vk::ImageLayout,
    pub(crate) source_access: vk::AccessFlags,
    pub(crate) destination_access: vk::AccessFlags,
    pub(crate) source_stage: vk::PipelineStageFlags,
    pub(crate) destination_stage: vk::PipelineStageFlags,
}

/// Pipeline stages that read or write the depth buffer.
pub(crate) const DEPTH_STAGES: vk::PipelineStageFlags = vk::PipelineStageFlags::from_raw(
    vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS.as_raw()
        | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS.as_raw(),
);

/// Fresh image about to receive copied data.
const PREPARE_FOR_COPY: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: vk::ImageLayout::TRANSFER_DST_OPTIMAL,
    source_access: vk::AccessFlags::empty(),
    destination_access: vk::AccessFlags::TRANSFER_WRITE,
    source_stage: vk::PipelineStageFlags::TOP_OF_PIPE,
    destination_stage: vk::PipelineStageFlags::TRANSFER,
};

/// Mip level just written, about to be read to build the next one.
const WRITTEN_TO_COPY_SOURCE: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::TRANSFER_DST_OPTIMAL,
    new_layout: vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
    source_access: vk::AccessFlags::TRANSFER_WRITE,
    destination_access: vk::AccessFlags::TRANSFER_READ,
    source_stage: vk::PipelineStageFlags::TRANSFER,
    destination_stage: vk::PipelineStageFlags::TRANSFER,
};

/// Mip level that served as a copy source, now ready for shaders.
const COPY_SOURCE_TO_SAMPLED: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
    new_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
    source_access: vk::AccessFlags::TRANSFER_READ,
    destination_access: vk::AccessFlags::SHADER_READ,
    source_stage: vk::PipelineStageFlags::TRANSFER,
    destination_stage: vk::PipelineStageFlags::FRAGMENT_SHADER,
};

/// Last mip level, written but never read back, now ready for shaders.
const WRITTEN_TO_SAMPLED: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::TRANSFER_DST_OPTIMAL,
    new_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
    source_access: vk::AccessFlags::TRANSFER_WRITE,
    destination_access: vk::AccessFlags::SHADER_READ,
    source_stage: vk::PipelineStageFlags::TRANSFER,
    destination_stage: vk::PipelineStageFlags::FRAGMENT_SHADER,
};

/// What a new image looks like.
pub(crate) struct ImageDescription<'a> {
    pub(crate) name: &'a str,
    pub(crate) format: vk::Format,
    pub(crate) extent: vk::Extent2D,
    pub(crate) mip_levels: u32,
    pub(crate) usage: vk::ImageUsageFlags,
    pub(crate) aspect: vk::ImageAspectFlags,
}

/// A Vulkan image, the memory behind it and a view of all of it.
pub(crate) struct GpuImage {
    gpu: Arc<Gpu>,
    handle: vk::Image,
    view: vk::ImageView,
    allocation: Allocation,
}

impl GpuImage {
    /// Creates an image with undefined content.
    pub(crate) fn new(
        gpu: &Arc<Gpu>,
        description: &ImageDescription<'_>,
    ) -> Result<Self, RenderError> {
        let create_info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(description.format)
            .extent(description.extent.into())
            .mip_levels(description.mip_levels)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(description.usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        // SAFETY: the device is alive and `create_info` is fully initialised.
        let handle = unsafe { gpu.device.create_image(&create_info, None)? };
        let mut image = Self {
            gpu: Arc::clone(gpu),
            handle,
            view: vk::ImageView::null(),
            allocation: Allocation::default(),
        };

        // SAFETY: `handle` was just created from this device.
        let requirements = unsafe { gpu.device.get_image_memory_requirements(handle) };
        image.allocation = gpu.allocator()?.allocate(&AllocationCreateDesc {
            name: description.name,
            requirements,
            location: MemoryLocation::GpuOnly,
            linear: false,
            allocation_scheme: AllocationScheme::GpuAllocatorManaged,
        })?;
        let view_info = vk::ImageViewCreateInfo::default()
            .image(handle)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(description.format)
            .subresource_range(subresource_range(
                description.aspect,
                0,
                description.mip_levels,
            ));
        // SAFETY: the allocation satisfies the image's requirements, is bound
        // only to it and is freed after it; the view covers existing levels.
        unsafe {
            gpu.device.bind_image_memory(
                handle,
                image.allocation.memory(),
                image.allocation.offset(),
            )?;
            image.view = gpu.device.create_image_view(&view_info, None)?;
        }
        Ok(image)
    }

    /// The Vulkan handle of the image.
    pub(crate) fn handle(&self) -> vk::Image {
        self.handle
    }

    /// A view of every mip level of the image.
    pub(crate) fn view(&self) -> vk::ImageView {
        self.view
    }
}

impl Drop for GpuImage {
    fn drop(&mut self) {
        // SAFETY: both objects belong to this device, destroying a null view
        // is allowed, and the renderer waits for the device to be idle before
        // dropping resources.
        unsafe {
            self.gpu.device.destroy_image_view(self.view, None);
            self.gpu.device.destroy_image(self.handle, None);
        }
        free_allocation(&self.gpu, std::mem::take(&mut self.allocation));
    }
}

/// A depth buffer of the size of the images drawn, which the pyramid of
/// depths is built by reading.
pub(crate) fn depth_buffer(gpu: &Arc<Gpu>, extent: vk::Extent2D) -> Result<GpuImage, RenderError> {
    GpuImage::new(
        gpu,
        &ImageDescription {
            name: "depth buffer",
            format: DEPTH_FORMAT,
            extent,
            mip_levels: 1,
            usage: vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
            aspect: vk::ImageAspectFlags::DEPTH,
        },
    )
}

/// Mip levels `first_level..first_level + level_count` of a single-layer image.
pub(crate) fn subresource_range(
    aspect: vk::ImageAspectFlags,
    first_level: u32,
    level_count: u32,
) -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::default()
        .aspect_mask(aspect)
        .base_mip_level(first_level)
        .level_count(level_count)
        .layer_count(1)
}

/// Records a layout change of part of an image.
pub(crate) fn change_layout(
    device: &ash::Device,
    commands: vk::CommandBuffer,
    image: vk::Image,
    range: vk::ImageSubresourceRange,
    change: LayoutChange,
) {
    let barrier = vk::ImageMemoryBarrier::default()
        .old_layout(change.old_layout)
        .new_layout(change.new_layout)
        .src_access_mask(change.source_access)
        .dst_access_mask(change.destination_access)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(range);
    // SAFETY: callers pass a command buffer being recorded and an image of
    // the same device whose levels in `range` are in `change.old_layout`.
    unsafe {
        device.cmd_pipeline_barrier(
            commands,
            change.source_stage,
            change.destination_stage,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier],
        );
    }
}

/// Number of mip levels of a full chain down to one pixel.
fn mip_level_count(extent: vk::Extent2D) -> u32 {
    u32::BITS - extent.width.max(extent.height).leading_zeros()
}

/// Size of a mip level, as the far corner of a blit region.
fn mip_corner(extent: vk::Extent2D, level: u32) -> Result<vk::Offset3D, RenderError> {
    let side = |full: u32| {
        i32::try_from((full >> level).max(1)).map_err(|_| RenderError::ResourceTooLarge)
    };
    Ok(vk::Offset3D {
        x: side(extent.width)?,
        y: side(extent.height)?,
        z: 1,
    })
}

/// Creates a sampled texture from an image, with a full chain of mip levels.
/// Blocks until the upload is done.
pub(crate) fn upload_texture(
    gpu: &Arc<Gpu>,
    upload_pool: vk::CommandPool,
    image: &Image,
) -> Result<GpuImage, RenderError> {
    let extent = vk::Extent2D {
        width: image.width(),
        height: image.height(),
    };
    if extent.width == 0 || extent.height == 0 {
        return Err(RenderError::EmptyResource);
    }
    let mip_levels = mip_level_count(extent);
    let mut corners = Vec::new();
    for level in 0..mip_levels {
        corners.push(mip_corner(extent, level)?);
    }

    let mut staging = Buffer::cpu_writable(
        gpu,
        "texture upload",
        image.pixels().len(),
        vk::BufferUsageFlags::TRANSFER_SRC,
    )?;
    staging.write(image.pixels())?;
    let texture = GpuImage::new(
        gpu,
        &ImageDescription {
            name: "texture",
            format: TEXTURE_FORMAT,
            extent,
            mip_levels,
            usage: vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_DST
                | vk::ImageUsageFlags::TRANSFER_SRC,
            aspect: vk::ImageAspectFlags::COLOR,
        },
    )?;

    gpu.run_commands(upload_pool, |commands| {
        record_upload(
            &gpu.device,
            commands,
            staging.handle(),
            texture.handle(),
            extent,
            &corners,
        );
    })?;
    Ok(texture)
}

/// Records the copy of the pixels into the first mip level, then the
/// successive halvings that fill the others.
fn record_upload(
    device: &ash::Device,
    commands: vk::CommandBuffer,
    staging: vk::Buffer,
    texture: vk::Image,
    extent: vk::Extent2D,
    corners: &[vk::Offset3D],
) {
    let color = vk::ImageAspectFlags::COLOR;
    let layers = |level: u32| {
        vk::ImageSubresourceLayers::default()
            .aspect_mask(color)
            .mip_level(level)
            .layer_count(1)
    };
    let level_range = |level: u32| subresource_range(color, level, 1);

    change_layout(
        device,
        commands,
        texture,
        subresource_range(color, 0, vk::REMAINING_MIP_LEVELS),
        PREPARE_FOR_COPY,
    );
    let copy = vk::BufferImageCopy::default()
        .image_subresource(layers(0))
        .image_extent(extent.into());
    // SAFETY: the staging buffer holds one tightly packed pixel per texel of
    // level 0, which is in the layout the copy expects.
    unsafe {
        device.cmd_copy_buffer_to_image(
            commands,
            staging,
            texture,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            &[copy],
        );
    }

    let mut last_level = 0;
    for (level, pair) in (1u32..).zip(corners.windows(2)) {
        let source = level - 1;
        change_layout(
            device,
            commands,
            texture,
            level_range(source),
            WRITTEN_TO_COPY_SOURCE,
        );
        let blit = vk::ImageBlit::default()
            .src_subresource(layers(source))
            .src_offsets([vk::Offset3D::default(), pair[0]])
            .dst_subresource(layers(level))
            .dst_offsets([vk::Offset3D::default(), pair[1]]);
        // SAFETY: both levels exist, are in the layouts given here, and the
        // format was checked to support linear blits at device selection.
        unsafe {
            device.cmd_blit_image(
                commands,
                texture,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                texture,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[blit],
                vk::Filter::LINEAR,
            );
        }
        change_layout(
            device,
            commands,
            texture,
            level_range(source),
            COPY_SOURCE_TO_SAMPLED,
        );
        last_level = level;
    }
    change_layout(
        device,
        commands,
        texture,
        level_range(last_level),
        WRITTEN_TO_SAMPLED,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mip_chain_goes_down_to_one_pixel() {
        let level_count = |width, height| mip_level_count(vk::Extent2D { width, height });
        assert_eq!(level_count(1, 1), 1);
        assert_eq!(level_count(512, 512), 10);
        assert_eq!(level_count(300, 20), 9);
    }

    #[test]
    fn mip_levels_halve_and_never_reach_zero() {
        let extent = vk::Extent2D {
            width: 8,
            height: 2,
        };
        let corner = mip_corner(extent, 2).unwrap();
        assert_eq!((corner.x, corner.y, corner.z), (2, 1, 1));
    }
}
