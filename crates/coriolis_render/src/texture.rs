//! Textures sampled by shaders, and the image plumbing shared with the
//! depth buffer and the other images the renderer draws into.

use std::sync::Arc;

use ash::vk;
use coriolis_core::encoded_texture::{EncodedTexture, TextureEncoding};
use coriolis_core::texture::TextureRole;
use gpu_allocator::MemoryLocation;
use gpu_allocator::vulkan::{Allocation, AllocationCreateDesc, AllocationScheme};

use crate::buffer::{Buffer, free_allocation};
use crate::error::RenderError;
use crate::gpu::{
    BC4_FORMAT, BC5_FORMAT, DEPTH_FORMAT, Gpu, LINEAR_BC7_FORMAT, LINEAR_TEXTURE_FORMAT,
    SRGB_BC7_FORMAT, SRGB_TEXTURE_FORMAT,
};
use crate::interface::CUBE_FACE_COUNT;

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

/// Image whose every level was written, now ready for shaders.
const WRITTEN_TO_SAMPLED: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::TRANSFER_DST_OPTIMAL,
    new_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
    source_access: vk::AccessFlags::TRANSFER_WRITE,
    destination_access: vk::AccessFlags::SHADER_READ,
    source_stage: vk::PipelineStageFlags::TRANSFER,
    destination_stage: vk::PipelineStageFlags::FRAGMENT_SHADER,
};

/// Whether an image is one picture or the six faces of a cube.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImageKind {
    /// One picture, seen as such.
    Flat,
    /// Six faces of the same size, in Vulkan's order, seen as a cube that
    /// shaders sample along a direction.
    Cube,
    /// A volume of this many pictures one behind the other, sampled in
    /// three dimensions.
    Volume(u32),
    /// This many pictures of the same size, seen as an array whose
    /// shaders pick one by its place.
    Layers(u32),
    /// This many cubes, six faces each in Vulkan's order one cube after the
    /// other, seen as an array of cubes whose shaders pick one by its place
    /// and sample it along a direction.
    Cubes(u32),
}

/// Number of faces of a cube image.
const CUBE_FACES: u32 = CUBE_FACE_COUNT;

/// What a new image looks like.
pub(crate) struct ImageDescription<'a> {
    pub(crate) name: &'a str,
    pub(crate) format: vk::Format,
    pub(crate) extent: vk::Extent2D,
    pub(crate) mip_levels: u32,
    pub(crate) usage: vk::ImageUsageFlags,
    pub(crate) aspect: vk::ImageAspectFlags,
    pub(crate) kind: ImageKind,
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
        let ((layers, image_type, depth), flags, view_type) = match description.kind {
            ImageKind::Flat => (
                (1, vk::ImageType::TYPE_2D, 1),
                vk::ImageCreateFlags::empty(),
                vk::ImageViewType::TYPE_2D,
            ),
            ImageKind::Cube => (
                (CUBE_FACES, vk::ImageType::TYPE_2D, 1),
                vk::ImageCreateFlags::CUBE_COMPATIBLE,
                vk::ImageViewType::CUBE,
            ),
            ImageKind::Volume(depth) => (
                (1, vk::ImageType::TYPE_3D, depth),
                vk::ImageCreateFlags::empty(),
                vk::ImageViewType::TYPE_3D,
            ),
            ImageKind::Layers(layers) => (
                (layers, vk::ImageType::TYPE_2D, 1),
                vk::ImageCreateFlags::empty(),
                vk::ImageViewType::TYPE_2D_ARRAY,
            ),
            ImageKind::Cubes(cubes) => (
                (cubes * CUBE_FACES, vk::ImageType::TYPE_2D, 1),
                vk::ImageCreateFlags::CUBE_COMPATIBLE,
                vk::ImageViewType::CUBE_ARRAY,
            ),
        };
        let create_info = vk::ImageCreateInfo::default()
            .flags(flags)
            .image_type(image_type)
            .format(description.format)
            .extent(vk::Extent3D {
                width: description.extent.width,
                height: description.extent.height,
                depth,
            })
            .mip_levels(description.mip_levels)
            .array_layers(layers)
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
            .view_type(view_type)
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

    /// A view of every mip level and layer of the image.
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
            kind: ImageKind::Flat,
        },
    )
}

/// Mip levels `first_level..first_level + level_count` of every layer of an
/// image.
pub(crate) fn subresource_range(
    aspect: vk::ImageAspectFlags,
    first_level: u32,
    level_count: u32,
) -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::default()
        .aspect_mask(aspect)
        .base_mip_level(first_level)
        .level_count(level_count)
        .layer_count(vk::REMAINING_ARRAY_LAYERS)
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

/// The format a texture of `role` encoded as `encoding` is stored in on
/// the graphics card: sRGB for colours, linear for the rest. BC5 holds
/// normals only, which are never sRGB.
pub(crate) fn texture_format(encoding: TextureEncoding, role: TextureRole) -> vk::Format {
    match (encoding, role.is_srgb()) {
        (TextureEncoding::Rgba8, true) => SRGB_TEXTURE_FORMAT,
        (TextureEncoding::Rgba8, false) => LINEAR_TEXTURE_FORMAT,
        (TextureEncoding::Bc7, true) => SRGB_BC7_FORMAT,
        (TextureEncoding::Bc7, false) => LINEAR_BC7_FORMAT,
        (TextureEncoding::Bc5, _) => BC5_FORMAT,
        (TextureEncoding::Bc4, _) => BC4_FORMAT,
    }
}

/// Creates a sampled texture of `role` from every level of an encoded
/// texture, as they are. Blocks until the upload is done.
pub(crate) fn upload_texture(
    gpu: &Arc<Gpu>,
    upload_pool: vk::CommandPool,
    texture: &EncodedTexture,
    role: TextureRole,
) -> Result<GpuImage, RenderError> {
    let levels = texture.levels();
    if levels.is_empty() {
        return Err(RenderError::EmptyResource);
    }
    let mut parts = Vec::with_capacity(levels.len());
    for (level, texels) in (0..).zip(levels) {
        // A level smaller than a block is copied whole: its extent is the
        // level's own, as Vulkan asks of a copy that reaches the edge.
        let (width, height) = texture.level_size(level);
        parts.push(ImagePart {
            level,
            layer: 0,
            extent: vk::Extent2D { width, height },
            texels,
        });
    }
    upload_image(
        gpu,
        upload_pool,
        &ImageDescription {
            name: "texture",
            format: texture_format(texture.encoding(), role),
            extent: vk::Extent2D {
                width: texture.width(),
                height: texture.height(),
            },
            mip_levels: u32::try_from(levels.len()).map_err(|_| RenderError::ResourceTooLarge)?,
            usage: vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
            aspect: vk::ImageAspectFlags::COLOR,
            kind: ImageKind::Flat,
        },
        &parts,
    )
}

/// One level of one layer of an image to upload.
pub(crate) struct ImagePart<'a> {
    /// The mip level.
    pub(crate) level: u32,
    /// The layer: a face of a cube image, in Vulkan's order.
    pub(crate) layer: u32,
    /// Its size in texels.
    pub(crate) extent: vk::Extent2D,
    /// Its texels, row by row from the top, tightly packed in the format of
    /// the image.
    pub(crate) texels: &'a [u8],
}

/// Creates a sampled image and fills the levels and layers `parts` name.
/// Blocks until the upload is done.
pub(crate) fn upload_image(
    gpu: &Arc<Gpu>,
    upload_pool: vk::CommandPool,
    description: &ImageDescription<'_>,
    parts: &[ImagePart<'_>],
) -> Result<GpuImage, RenderError> {
    if description.extent.width == 0
        || description.extent.height == 0
        || parts.iter().any(|part| part.texels.is_empty())
    {
        return Err(RenderError::EmptyResource);
    }
    let bytes: Vec<u8> = parts
        .iter()
        .flat_map(|part| part.texels.iter().copied())
        .collect();
    let mut copies = Vec::with_capacity(parts.len());
    let mut offset = 0;
    for part in parts {
        copies.push(
            vk::BufferImageCopy::default()
                .buffer_offset(
                    vk::DeviceSize::try_from(offset).map_err(|_| RenderError::ResourceTooLarge)?,
                )
                .image_subresource(
                    vk::ImageSubresourceLayers::default()
                        .aspect_mask(vk::ImageAspectFlags::COLOR)
                        .mip_level(part.level)
                        .base_array_layer(part.layer)
                        .layer_count(1),
                )
                .image_extent(part.extent.into()),
        );
        offset += part.texels.len();
    }
    let mut staging = Buffer::cpu_writable(
        gpu,
        "image upload",
        bytes.len(),
        vk::BufferUsageFlags::TRANSFER_SRC,
    )?;
    staging.write(&bytes)?;
    let image = GpuImage::new(gpu, description)?;
    let whole = subresource_range(vk::ImageAspectFlags::COLOR, 0, vk::REMAINING_MIP_LEVELS);
    gpu.run_commands(upload_pool, |commands| {
        change_layout(
            &gpu.device,
            commands,
            image.handle(),
            whole,
            PREPARE_FOR_COPY,
        );
        // SAFETY: the staging buffer holds every part, tightly packed one
        // after the other at the offsets of the copies, and the image is in
        // the layout the copies expect.
        unsafe {
            gpu.device.cmd_copy_buffer_to_image(
                commands,
                staging.handle(),
                image.handle(),
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &copies,
            );
        }
        change_layout(
            &gpu.device,
            commands,
            image.handle(),
            whole,
            WRITTEN_TO_SAMPLED,
        );
    })?;
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_stored_as_srgb_and_data_as_linear() {
        for role in TextureRole::ALL {
            let (uncompressed, compressed) = if role.is_srgb() {
                (vk::Format::R8G8B8A8_SRGB, vk::Format::BC7_SRGB_BLOCK)
            } else {
                (vk::Format::R8G8B8A8_UNORM, vk::Format::BC7_UNORM_BLOCK)
            };
            assert_eq!(texture_format(TextureEncoding::Rgba8, role), uncompressed);
            assert_eq!(texture_format(TextureEncoding::Bc7, role), compressed);
        }
        assert_eq!(
            texture_format(TextureEncoding::Bc5, TextureRole::Normal),
            vk::Format::BC5_UNORM_BLOCK
        );
        assert_eq!(
            texture_format(TextureEncoding::Bc4, TextureRole::Height),
            vk::Format::BC4_UNORM_BLOCK
        );
    }
}
