//! The passes after the lighting, which bring the light of the scene to the
//! screen: the histogram of the picture and the adaptation of the eye, the
//! bloom, and the present pass that exposes the picture, adds its bloom,
//! applies the filmic curve and writes to the image shown. Their rules are
//! those of `exposure.rs`; their shaders are `shaders/post.slang`.
//!
//! The state of the exposure stays on the graphics card from one frame to
//! the next, and is read back a couple of frames late: for the figures, and
//! for the pre-exposure every light written into the scene colour is
//! multiplied by.

use std::sync::Arc;
use std::time::Instant;

use ash::vk;
use bytemuck::Zeroable;

use crate::buffer::Buffer;
use crate::cluster_pipeline::FULLSCREEN_SHADER;
use crate::error::RenderError;
use crate::exposure::{
    BlurPass, ExposureFigures, Eye, FilmCurve, Picture, REFLECTED_METER_SCALE, SATURATION_RATIO,
    UNREAL_FILM, base_ev100, bloom_ceiling, blur_passes, exposure_of, histogram_start,
    measured_shares, shader_matrix, stops_per_bin,
};
use crate::gpu::Gpu;
use crate::interface::{
    BLOOM_BINDING, BLOOM_CEILED, BLOOM_GROUP_SIDE, BLOOM_LEVELS, BLOOM_REPLACES, EXPOSURE_BINDING,
    ExposureState, HISTOGRAM_BINDING, HISTOGRAM_BINS, HISTOGRAM_GROUP_SIDE, POST_SET,
    POST_SOURCE_BINDING, POST_TARGET_BINDING, POST_UNIFORMS_BINDING, PostConstants, PostUniforms,
};
use crate::pipeline::{
    Blend, DepthUse, PipelineDescription, SHADER_ENTRY_POINT, ShaderModule, Shape,
    create_graphics_pipeline, size_as_u32,
};
use crate::texture::{
    GpuImage, ImageDescription, ImageKind, LayoutChange, change_layout, subresource_range,
};

/// Compiled stage of `shaders/post.slang` that counts the luminance of the
/// picture.
const HISTOGRAM_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/histogram.comp.spv"));

/// Compiled stage that adapts the eye.
const ADAPT_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/adapt.comp.spv"));

/// Compiled stage that halves an image of the bloom.
const DOWNSAMPLE_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/downsample.comp.spv"));

/// Compiled stage that blurs an image of the bloom along one direction.
const BLUR_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/blur.comp.spv"));

/// Compiled stage that adds a blurred image to the bloom.
const COMBINE_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/combine.comp.spv"));

/// Compiled fragment stage of the present pass.
const PRESENT_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/present.frag.spv"));

/// Format of the images of the bloom: linear light in half floats, as the
/// scene colour.
const BLOOM_FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;

/// Layout the images of the bloom stay in: each is written by one pass and
/// read by the next.
const BLOOM_LAYOUT: vk::ImageLayout = vk::ImageLayout::GENERAL;

/// Longest time the eye adapts over between two frames, in seconds: after a
/// frame that took long, as while loading, it does not jump.
const LONGEST_FRAME_SECONDS: f32 = 0.25;

/// Number of descriptor sets of the pipeline layout: the frame's, which the
/// present pass reads, then the one of these passes.
const SET_COUNT: usize = 2;

/// Number of descriptor sets of each level of the bloom: its halving, its
/// blur across, its blur down and its combination into the bloom.
const SETS_PER_LEVEL: u32 = 4;

/// Number of uniform buffers in a set of these passes: their values.
const UNIFORMS_PER_SET: u32 = 1;

/// Number of sampled images in a set: the image a pass reads and the bloom.
const SAMPLED_PER_SET: u32 = 2;

/// Number of storage buffers in a set: the exposure and the histogram.
const BUFFERS_PER_SET: u32 = 2;

/// Number of storage images in a set: the image a pass writes.
const TARGETS_PER_SET: u32 = 1;

/// Size of the state of the exposure, in bytes.
const EXPOSURE_BYTES: usize = size_of::<ExposureState>();

/// Size of the histogram, in bytes.
const HISTOGRAM_BYTES: usize = HISTOGRAM_BINS as usize * size_of::<u32>();

/// Stages that read what the passes write: the passes themselves, the
/// present pass, and the copy of the exposure for the CPU.
const POST_READERS: vk::PipelineStageFlags = vk::PipelineStageFlags::from_raw(
    vk::PipelineStageFlags::COMPUTE_SHADER.as_raw()
        | vk::PipelineStageFlags::FRAGMENT_SHADER.as_raw()
        | vk::PipelineStageFlags::TRANSFER.as_raw(),
);

/// What shaders and copies may do to what the passes write.
const POST_ACCESS: vk::AccessFlags = vk::AccessFlags::from_raw(
    vk::AccessFlags::SHADER_READ.as_raw()
        | vk::AccessFlags::SHADER_WRITE.as_raw()
        | vk::AccessFlags::TRANSFER_READ.as_raw(),
);

/// What a shader may do to what an earlier one wrote.
const SHADER_ACCESS: vk::AccessFlags = vk::AccessFlags::from_raw(
    vk::AccessFlags::SHADER_READ.as_raw() | vk::AccessFlags::SHADER_WRITE.as_raw(),
);

/// Stages that read the scene colour once it is drawn: these passes and
/// the present pass.
const SCENE_COLOUR_READERS: vk::PipelineStageFlags = vk::PipelineStageFlags::from_raw(
    vk::PipelineStageFlags::COMPUTE_SHADER.as_raw()
        | vk::PipelineStageFlags::FRAGMENT_SHADER.as_raw(),
);

/// Scene colour fully drawn, about to be read by the passes after the
/// lighting.
pub(crate) const SCENE_COLOUR_TO_POST: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    new_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
    source_access: vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
    destination_access: vk::AccessFlags::SHADER_READ,
    source_stage: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
    destination_stage: SCENE_COLOUR_READERS,
};

/// Image of the bloom just created, about to be written.
const BLOOM_CREATED: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: BLOOM_LAYOUT,
    source_access: vk::AccessFlags::empty(),
    destination_access: vk::AccessFlags::SHADER_WRITE,
    source_stage: vk::PipelineStageFlags::TOP_OF_PIPE,
    destination_stage: vk::PipelineStageFlags::COMPUTE_SHADER,
};

/// The pipelines of the passes after the lighting, with their layouts and
/// sampler.
struct PostPipelines {
    gpu: Arc<Gpu>,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    /// Samples the images these passes read: filtered, clamped to their
    /// edges.
    sampler: vk::Sampler,
    histogram: vk::Pipeline,
    adapt: vk::Pipeline,
    downsample: vk::Pipeline,
    blur: vk::Pipeline,
    combine: vk::Pipeline,
    present: vk::Pipeline,
}

impl PostPipelines {
    /// Builds the pipelines; the present pass draws to images of
    /// `color_format` and reads the frame set of `frame_set_layout`.
    fn new(
        gpu: &Arc<Gpu>,
        frame_set_layout: vk::DescriptorSetLayout,
        color_format: vk::Format,
    ) -> Result<Self, RenderError> {
        let mut pipelines = Self {
            gpu: Arc::clone(gpu),
            set_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            sampler: vk::Sampler::null(),
            histogram: vk::Pipeline::null(),
            adapt: vk::Pipeline::null(),
            downsample: vk::Pipeline::null(),
            blur: vk::Pipeline::null(),
            combine: vk::Pipeline::null(),
            present: vk::Pipeline::null(),
        };
        let compute = vk::ShaderStageFlags::COMPUTE;
        let fragment = vk::ShaderStageFlags::FRAGMENT;
        let both = compute | fragment;
        let binding = |place: u32, descriptor_type: vk::DescriptorType, stages| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(place)
                .descriptor_type(descriptor_type)
                .descriptor_count(1)
                .stage_flags(stages)
        };
        let bindings = [
            binding(
                POST_UNIFORMS_BINDING,
                vk::DescriptorType::UNIFORM_BUFFER,
                both,
            ),
            binding(
                POST_SOURCE_BINDING,
                vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                compute,
            ),
            binding(
                POST_TARGET_BINDING,
                vk::DescriptorType::STORAGE_IMAGE,
                compute,
            ),
            binding(EXPOSURE_BINDING, vk::DescriptorType::STORAGE_BUFFER, both),
            binding(
                HISTOGRAM_BINDING,
                vk::DescriptorType::STORAGE_BUFFER,
                compute,
            ),
            binding(
                BLOOM_BINDING,
                vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                fragment,
            ),
        ];
        // Each set names only what its pass reads and writes.
        let flags = [vk::DescriptorBindingFlags::PARTIALLY_BOUND; 6];
        let mut flags_info =
            vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&flags);
        let set_layout_info = vk::DescriptorSetLayoutCreateInfo::default()
            .bindings(&bindings)
            .push_next(&mut flags_info);
        let push_constants = [vk::PushConstantRange::default()
            .stage_flags(compute)
            .size(size_as_u32::<PostConstants>()?)];
        let sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE);
        // SAFETY: the device is alive and every structure given to it lives
        // until the call it is given to returns. Each object is stored as
        // soon as it exists, so a later failure still destroys it on drop.
        unsafe {
            pipelines.set_layout = gpu
                .device
                .create_descriptor_set_layout(&set_layout_info, None)?;
            let mut set_layouts = [vk::DescriptorSetLayout::null(); SET_COUNT];
            set_layouts[0] = frame_set_layout;
            set_layouts[POST_SET as usize] = pipelines.set_layout;
            let layout_info = vk::PipelineLayoutCreateInfo::default()
                .set_layouts(&set_layouts)
                .push_constant_ranges(&push_constants);
            pipelines.layout = gpu.device.create_pipeline_layout(&layout_info, None)?;
            pipelines.sampler = gpu.device.create_sampler(&sampler_info, None)?;
        }
        pipelines.histogram = pipelines.compute_pipeline(HISTOGRAM_SHADER)?;
        pipelines.adapt = pipelines.compute_pipeline(ADAPT_SHADER)?;
        pipelines.downsample = pipelines.compute_pipeline(DOWNSAMPLE_SHADER)?;
        pipelines.blur = pipelines.compute_pipeline(BLUR_SHADER)?;
        pipelines.combine = pipelines.compute_pipeline(COMBINE_SHADER)?;
        // The lines and the overlay follow in the same scope, with the
        // depth buffer attached.
        pipelines.present = create_graphics_pipeline(
            gpu,
            &PipelineDescription {
                shape: Shape::Fullscreen {
                    vertex_shader: FULLSCREEN_SHADER,
                },
                fragment_shader: Some(PRESENT_SHADER),
                cull_mode: vk::CullModeFlags::NONE,
                layout: pipelines.layout,
                color_formats: &[color_format],
                blend: Blend::Replace,
                depth: DepthUse::Ignored,
            },
        )?;
        Ok(pipelines)
    }

    /// Builds a compute pipeline of the layout from a compiled stage.
    fn compute_pipeline(&self, spirv: &[u8]) -> Result<vk::Pipeline, RenderError> {
        let module = ShaderModule::new(&self.gpu, spirv)?;
        let stage = vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::COMPUTE)
            .module(module.handle())
            .name(SHADER_ENTRY_POINT);
        let create_info = vk::ComputePipelineCreateInfo::default()
            .stage(stage)
            .layout(self.layout);
        // SAFETY: the device is alive, the module and the layout belong to
        // it, and the structures live until the call returns.
        unsafe {
            self.gpu
                .device
                .create_compute_pipelines(vk::PipelineCache::null(), &[create_info], None)
                .map_err(|(_, error)| error)?
                .first()
                .copied()
                .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))
        }
    }
}

impl Drop for PostPipelines {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        // SAFETY: every object belongs to this device, destroying null
        // handles is allowed, and the renderer waits for the device to be
        // idle before dropping resources.
        unsafe {
            for pipeline in [
                self.histogram,
                self.adapt,
                self.downsample,
                self.blur,
                self.combine,
                self.present,
            ] {
                device.destroy_pipeline(pipeline, None);
            }
            device.destroy_sampler(self.sampler, None);
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_descriptor_set_layout(self.set_layout, None);
        }
    }
}

/// An image of the bloom with one level per halving, and a view of each.
struct LevelImage {
    image: GpuImage,
    views: Vec<vk::ImageView>,
}

impl LevelImage {
    /// Creates the image, with nothing in it, its first level of `extent`.
    fn new(
        gpu: &Arc<Gpu>,
        name: &str,
        extent: vk::Extent2D,
        levels: u32,
    ) -> Result<Self, RenderError> {
        let image = GpuImage::new(
            gpu,
            &ImageDescription {
                name,
                format: BLOOM_FORMAT,
                extent,
                mip_levels: levels,
                usage: vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED,
                aspect: vk::ImageAspectFlags::COLOR,
                kind: ImageKind::Flat,
            },
        )?;
        let mut level_image = Self {
            image,
            views: Vec::with_capacity(levels as usize),
        };
        for level in 0..levels {
            let view_info = vk::ImageViewCreateInfo::default()
                .image(level_image.image.handle())
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(BLOOM_FORMAT)
                .subresource_range(subresource_range(vk::ImageAspectFlags::COLOR, level, 1));
            // SAFETY: the image belongs to this device and holds that level.
            // The view is stored as soon as it exists, so a later failure
            // still destroys it.
            let view = unsafe { gpu.device.create_image_view(&view_info, None)? };
            level_image.views.push(view);
        }
        Ok(level_image)
    }

    /// The view of one level.
    fn view(&self, level: u32) -> Result<vk::ImageView, RenderError> {
        self.views
            .get(level as usize)
            .copied()
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))
    }

    /// Destroys the views of the levels; the image goes with the struct.
    fn destroy_views(&self, device: &ash::Device) {
        for view in &self.views {
            // SAFETY: the view belongs to this device and nothing draws with
            // it any more: the renderer waits for the device to be idle
            // before replacing or dropping the images.
            unsafe { device.destroy_image_view(*view, None) };
        }
    }
}

/// The sets of one level of the bloom.
#[derive(Clone, Copy)]
struct LevelSets {
    /// Halves the level before, or the picture, into this level.
    halving: vk::DescriptorSet,
    /// Blurs the level across into the image of blurs across.
    across: vk::DescriptorSet,
    /// Blurs that down into the image of blurs.
    down: vk::DescriptorSet,
    /// Adds the blur of this level to the bloom.
    combination: vk::DescriptorSet,
}

/// The images of the bloom for pictures of one size, and the descriptor
/// sets that name them.
struct PostTargets {
    gpu: Arc<Gpu>,
    /// The halvings of the picture, the first half its size.
    chain: LevelImage,
    /// Each halving blurred across.
    across: LevelImage,
    /// Each halving blurred across and down.
    blurred: LevelImage,
    /// The bloom: every blur added together, half the size of the picture.
    bloom: GpuImage,
    /// The size of the picture.
    extent: vk::Extent2D,
    /// The size of each halving, the first first.
    level_sizes: Vec<vk::Extent2D>,
    pool: vk::DescriptorPool,
    /// The set of each frame in flight: its uniforms, the scene colour, the
    /// exposure, the histogram and the bloom.
    frame_sets: Vec<vk::DescriptorSet>,
    level_sets: Vec<LevelSets>,
}

impl Drop for PostTargets {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        for image in [&self.chain, &self.across, &self.blurred] {
            image.destroy_views(device);
        }
        // SAFETY: the pool belongs to this device and destroying it frees
        // its sets, which no frame draws with any more: the renderer waits
        // for the device to be idle before replacing or dropping them.
        unsafe { device.destroy_descriptor_pool(self.pool, None) };
    }
}

/// The sizes of the halvings of a picture of `extent`, the first half its
/// size, at most `BLOOM_LEVELS` of them and none smaller than a texel.
fn level_sizes(extent: vk::Extent2D) -> Vec<vk::Extent2D> {
    let mut sizes = Vec::with_capacity(BLOOM_LEVELS as usize);
    let mut size = extent;
    while sizes.len() < BLOOM_LEVELS as usize && (size.width > 1 || size.height > 1) {
        size = vk::Extent2D {
            width: (size.width / 2).max(1),
            height: (size.height / 2).max(1),
        };
        sizes.push(size);
    }
    sizes
}

/// What one frame in flight keeps for these passes.
struct PostSlot {
    /// The values of its passes.
    uniforms: Buffer,
    /// Where the state of the exposure is copied once its frame is drawn,
    /// for the CPU to read.
    read: Buffer,
    /// Whether its last frame copied the state, still to be read.
    awaited: bool,
}

/// The passes after the lighting and what they keep.
pub(crate) struct Post {
    targets: Option<PostTargets>,
    slots: Vec<PostSlot>,
    /// The state of the exposure, on the graphics card.
    exposure: Buffer,
    /// The histogram of the picture, emptied by the pass that reads it.
    histogram: Buffer,
    /// The state of the exposure of the latest frame read back.
    latest: Option<ExposureFigures>,
    /// When the latest frame was prepared.
    last_frame: Option<Instant>,
    /// Whether a frame was drawn since the state of the exposure was made.
    has_history: bool,
    film: FilmCurve,
    /// The blurs of the bloom of the frame being prepared.
    passes: Vec<BlurPass>,
    /// The ceiling of the light that feeds the bloom of the frame being
    /// prepared, in exposed luminance.
    bloom_ceiling: f32,
    pipelines: PostPipelines,
}

impl Post {
    /// Builds the passes for `slot_count` frames in flight; the present
    /// pass draws to images of `color_format` and reads the frame set of
    /// `frame_set_layout`.
    pub(crate) fn new(
        gpu: &Arc<Gpu>,
        upload_pool: vk::CommandPool,
        frame_set_layout: vk::DescriptorSetLayout,
        color_format: vk::Format,
        slot_count: usize,
    ) -> Result<Self, RenderError> {
        let pipelines = PostPipelines::new(gpu, frame_set_layout, color_format)?;
        let mut slots = Vec::with_capacity(slot_count);
        for _ in 0..slot_count {
            slots.push(PostSlot {
                uniforms: Buffer::cpu_writable(
                    gpu,
                    "post-processing uniforms",
                    size_of::<PostUniforms>(),
                    vk::BufferUsageFlags::UNIFORM_BUFFER,
                )?,
                read: Buffer::cpu_readable(
                    gpu,
                    "exposure read back",
                    EXPOSURE_BYTES,
                    vk::BufferUsageFlags::TRANSFER_DST,
                )?,
                awaited: false,
            });
        }
        let storage = vk::BufferUsageFlags::STORAGE_BUFFER;
        let exposure = Buffer::device_local(
            gpu,
            upload_pool,
            "exposure",
            &[0; EXPOSURE_BYTES],
            storage | vk::BufferUsageFlags::TRANSFER_SRC,
        )?;
        let histogram = Buffer::device_local(
            gpu,
            upload_pool,
            "luminance histogram",
            &[0; HISTOGRAM_BYTES],
            storage,
        )?;
        Ok(Self {
            targets: None,
            slots,
            exposure,
            histogram,
            latest: None,
            last_frame: None,
            has_history: false,
            film: FilmCurve::new(&UNREAL_FILM),
            passes: Vec::new(),
            bloom_ceiling: 0.0,
            pipelines,
        })
    }

    /// The exposure of the latest frame read back, if any yet.
    pub(crate) fn latest(&self) -> Option<ExposureFigures> {
        self.latest
    }

    /// Replaces the images of the bloom with those of pictures of `extent`,
    /// whose light is in the scene colour `scene_colour`. No frame may
    /// still be drawing.
    pub(crate) fn resize(
        &mut self,
        upload_pool: vk::CommandPool,
        extent: vk::Extent2D,
        scene_colour: vk::ImageView,
    ) -> Result<(), RenderError> {
        // The old images are released before the new ones are made.
        self.targets = None;
        let gpu = &self.pipelines.gpu;
        let sizes = level_sizes(extent);
        let (Some(first), Ok(levels)) = (sizes.first().copied(), u32::try_from(sizes.len())) else {
            return Ok(());
        };
        let bloom = GpuImage::new(
            gpu,
            &ImageDescription {
                name: "bloom",
                format: BLOOM_FORMAT,
                extent: first,
                mip_levels: 1,
                usage: vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED,
                aspect: vk::ImageAspectFlags::COLOR,
                kind: ImageKind::Flat,
            },
        )?;
        let mut targets = PostTargets {
            gpu: Arc::clone(gpu),
            chain: LevelImage::new(gpu, "bloom halvings", first, levels)?,
            across: LevelImage::new(gpu, "bloom blurs across", first, levels)?,
            blurred: LevelImage::new(gpu, "bloom blurs", first, levels)?,
            bloom,
            extent,
            level_sizes: sizes,
            pool: vk::DescriptorPool::null(),
            frame_sets: Vec::new(),
            level_sets: Vec::new(),
        };
        gpu.run_commands(upload_pool, |commands| {
            for image in [
                targets.chain.image.handle(),
                targets.across.image.handle(),
                targets.blurred.image.handle(),
            ] {
                change_layout(
                    &gpu.device,
                    commands,
                    image,
                    subresource_range(vk::ImageAspectFlags::COLOR, 0, levels),
                    BLOOM_CREATED,
                );
            }
            change_layout(
                &gpu.device,
                commands,
                targets.bloom.handle(),
                subresource_range(vk::ImageAspectFlags::COLOR, 0, 1),
                BLOOM_CREATED,
            );
        })?;
        self.create_sets(&mut targets, scene_colour)?;
        self.targets = Some(targets);
        Ok(())
    }

    /// Creates the sets of `targets`: one per frame in flight, and those of
    /// each level of the bloom.
    fn create_sets(
        &self,
        targets: &mut PostTargets,
        scene_colour: vk::ImageView,
    ) -> Result<(), RenderError> {
        let slot_count =
            u32::try_from(self.slots.len()).map_err(|_| RenderError::ResourceTooLarge)?;
        let level_count =
            u32::try_from(targets.level_sizes.len()).map_err(|_| RenderError::ResourceTooLarge)?;
        // Every set of the layout holds room for all its bindings, bound or
        // not.
        let set_count = slot_count + level_count * SETS_PER_LEVEL;
        let pool_sizes = [
            (vk::DescriptorType::UNIFORM_BUFFER, UNIFORMS_PER_SET),
            (vk::DescriptorType::COMBINED_IMAGE_SAMPLER, SAMPLED_PER_SET),
            (vk::DescriptorType::STORAGE_BUFFER, BUFFERS_PER_SET),
            (vk::DescriptorType::STORAGE_IMAGE, TARGETS_PER_SET),
        ]
        .map(|(ty, per_set)| {
            vk::DescriptorPoolSize::default()
                .ty(ty)
                .descriptor_count(set_count * per_set)
        });
        let pool_info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(set_count)
            .pool_sizes(&pool_sizes);
        let layouts = vec![self.pipelines.set_layout; set_count as usize];
        let device = &self.pipelines.gpu.device;
        // SAFETY: the device is alive, the pool has room for every set, and
        // it is stored as soon as it exists, so a later failure still
        // destroys it on drop.
        let mut sets = unsafe {
            targets.pool = device.create_descriptor_pool(&pool_info, None)?;
            let allocate_info = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(targets.pool)
                .set_layouts(&layouts);
            device.allocate_descriptor_sets(&allocate_info)?
        }
        .into_iter();
        let mut next = || {
            sets.next()
                .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))
        };
        let scene_colour_info = (scene_colour, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
        for slot in &self.slots {
            let set = next()?;
            self.write_frame_set(set, slot, scene_colour_info, targets.bloom.view());
            targets.frame_sets.push(set);
        }
        let sampled = vk::DescriptorType::COMBINED_IMAGE_SAMPLER;
        let storage = vk::DescriptorType::STORAGE_IMAGE;
        for level in 0..level_count {
            let halving_source = if level == 0 {
                scene_colour_info
            } else {
                (targets.chain.view(level - 1)?, BLOOM_LAYOUT)
            };
            let chain = (targets.chain.view(level)?, BLOOM_LAYOUT);
            let across = (targets.across.view(level)?, BLOOM_LAYOUT);
            let blurred = (targets.blurred.view(level)?, BLOOM_LAYOUT);
            let bloom = (targets.bloom.view(), BLOOM_LAYOUT);
            let level_sets = LevelSets {
                halving: next()?,
                across: next()?,
                down: next()?,
                combination: next()?,
            };
            for (set, source, target) in [
                (level_sets.halving, halving_source, chain),
                (level_sets.across, chain, across),
                (level_sets.down, across, blurred),
                (level_sets.combination, blurred, bloom),
            ] {
                self.write_image(set, POST_SOURCE_BINDING, sampled, source);
                self.write_image(set, POST_TARGET_BINDING, storage, target);
            }
            targets.level_sets.push(level_sets);
        }
        Ok(())
    }

    /// Points the set of a frame in flight to what its passes read and
    /// write: the uniforms of `slot`, the scene colour, the state of the
    /// exposure, the histogram and the bloom.
    fn write_frame_set(
        &self,
        set: vk::DescriptorSet,
        slot: &PostSlot,
        scene_colour: (vk::ImageView, vk::ImageLayout),
        bloom: vk::ImageView,
    ) {
        let uniform = vk::DescriptorType::UNIFORM_BUFFER;
        let storage = vk::DescriptorType::STORAGE_BUFFER;
        let sampled = vk::DescriptorType::COMBINED_IMAGE_SAMPLER;
        self.write_buffer(set, POST_UNIFORMS_BINDING, uniform, slot.uniforms.handle());
        self.write_buffer(set, EXPOSURE_BINDING, storage, self.exposure.handle());
        self.write_buffer(set, HISTOGRAM_BINDING, storage, self.histogram.handle());
        self.write_image(set, POST_SOURCE_BINDING, sampled, scene_colour);
        self.write_image(set, BLOOM_BINDING, sampled, (bloom, BLOOM_LAYOUT));
    }

    /// Points one binding of a set to the whole of a buffer.
    fn write_buffer(
        &self,
        set: vk::DescriptorSet,
        place: u32,
        descriptor_type: vk::DescriptorType,
        buffer: vk::Buffer,
    ) {
        let buffer_info = [vk::DescriptorBufferInfo::default()
            .buffer(buffer)
            .range(vk::WHOLE_SIZE)];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(place)
            .descriptor_type(descriptor_type)
            .buffer_info(&buffer_info);
        // SAFETY: the set and the buffer belong to this device, the binding
        // has this type in the layout of the set, and no frame draws with
        // the set yet.
        unsafe {
            self.pipelines
                .gpu
                .device
                .update_descriptor_sets(&[write], &[]);
        };
    }

    /// Points one binding of a set to an image in a layout, sampled with
    /// the sampler of these passes when the binding samples.
    fn write_image(
        &self,
        set: vk::DescriptorSet,
        place: u32,
        descriptor_type: vk::DescriptorType,
        (view, layout): (vk::ImageView, vk::ImageLayout),
    ) {
        let mut image_info = vk::DescriptorImageInfo::default()
            .image_view(view)
            .image_layout(layout);
        if descriptor_type == vk::DescriptorType::COMBINED_IMAGE_SAMPLER {
            image_info = image_info.sampler(self.pipelines.sampler);
        }
        let image_infos = [image_info];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(place)
            .descriptor_type(descriptor_type)
            .image_info(&image_infos);
        // SAFETY: the set, the view and the sampler belong to this device,
        // the binding has this type in the layout of the set, and no frame
        // draws with the set yet.
        unsafe {
            self.pipelines
                .gpu
                .device
                .update_descriptor_sets(&[write], &[]);
        };
    }

    /// Reads the state of the exposure the last frame of a slot left, once
    /// the graphics card is done with it.
    pub(crate) fn reclaim(&mut self, slot: usize) -> Result<(), RenderError> {
        let Some(slot) = self.slots.get_mut(slot) else {
            return Ok(());
        };
        if !slot.awaited {
            return Ok(());
        }
        slot.awaited = false;
        let state: ExposureState = bytemuck::pod_read_unaligned(slot.read.read(EXPOSURE_BYTES)?);
        let [ev100, measured_ev100, base_ev100, _] = state.ev100;
        self.latest = Some(ExposureFigures {
            ev100,
            base_ev100,
            measured_ev100,
        });
        Ok(())
    }

    /// Writes the values of the passes of a slot's frame, drawn as
    /// `picture` says, and gives its pre-exposure: the exposure of the
    /// latest frame read back, or the base in the first frame, where the eye
    /// settles at once. A view that does not show light holds the eye where
    /// it is.
    pub(crate) fn prepare(
        &mut self,
        slot: usize,
        picture: &Picture,
        shows_light: bool,
    ) -> Result<f32, RenderError> {
        let now = Instant::now();
        let seconds = self.last_frame.map_or(0.0, |last| {
            now.duration_since(last)
                .as_secs_f32()
                .min(LONGEST_FRAME_SECONDS)
        });
        self.last_frame = Some(now);
        let settings = &picture.exposure;
        let base = base_ev100(picture.illuminance_lux, settings);
        let has_history = self.has_history;
        self.has_history = true;
        let pre_exposure = match self.latest {
            Some(latest) if has_history => exposure_of(latest.ev100),
            _ => exposure_of(base),
        };
        let eye_settles = !has_history || (shows_light && picture.eye == Eye::Settles);
        let (low_share, high_share) = measured_shares(picture.illuminance_lux, settings);
        let uniforms = PostUniforms {
            working_from_srgb: shader_matrix(self.film.working_from_srgb),
            srgb_from_working: shader_matrix(self.film.srgb_from_working),
            film_curve: self.film.curve,
            film_clips: self.film.clips,
            exposure: [
                base,
                settings.light_adaptation_stops,
                settings.dark_adaptation_stops,
                settings.speed_up,
            ],
            measure: [
                low_share,
                high_share,
                if shows_light { seconds } else { 0.0 },
                pre_exposure,
            ],
            meter: [
                REFLECTED_METER_SCALE,
                SATURATION_RATIO,
                histogram_start(base),
                stops_per_bin(),
            ],
            speed_down: settings.speed_down,
            eye_settles: u32::from(eye_settles),
            shows_light: u32::from(shows_light),
            padding: 0,
        };
        self.bloom_ceiling = bloom_ceiling(&picture.bloom);
        self.passes = self.targets.as_ref().map_or_else(Vec::new, |targets| {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "at most BLOOM_LEVELS levels"
            )]
            let levels = targets.level_sizes.len() as u32;
            blur_passes(&picture.bloom, targets.extent.width, levels)
        });
        self.slots
            .get_mut(slot)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?
            .uniforms
            .write(bytemuck::bytes_of(&uniforms))?;
        Ok(pre_exposure)
    }

    /// Records the passes of a slot's frame, prepared just before: the
    /// histogram and the adaptation, the bloom, and the copy of the state
    /// of the exposure for the CPU. The scene colour must be readable by
    /// compute shaders, and the command buffer outside a rendering scope.
    pub(crate) fn record(
        &mut self,
        commands: vk::CommandBuffer,
        slot: usize,
    ) -> Result<(), RenderError> {
        let Some(targets) = &self.targets else {
            return Ok(());
        };
        let frame_set = *targets
            .frame_sets
            .get(slot)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        let device = &self.pipelines.gpu.device;
        // What the previous frame read and copied is written again.
        self.barrier(
            commands,
            (POST_READERS, POST_ACCESS),
            (vk::PipelineStageFlags::COMPUTE_SHADER, SHADER_ACCESS),
        );
        self.dispatch(
            commands,
            self.pipelines.histogram,
            frame_set,
            &PostConstants {
                sampling: [0.0; 4],
                target_width: targets.extent.width,
                target_height: targets.extent.height,
                tap_count: 0,
                flags: 0,
            },
            targets.extent.width.div_ceil(HISTOGRAM_GROUP_SIDE),
            targets.extent.height.div_ceil(HISTOGRAM_GROUP_SIDE),
        );
        self.compute_barrier(commands);
        self.dispatch(
            commands,
            self.pipelines.adapt,
            frame_set,
            &PostConstants::zeroed(),
            1,
            1,
        );
        let mut source = targets.extent;
        for (level, (sets, size)) in targets
            .level_sets
            .iter()
            .zip(&targets.level_sizes)
            .enumerate()
        {
            self.dispatch_level(
                commands,
                self.pipelines.downsample,
                sets.halving,
                *size,
                [
                    texel_of(source.width),
                    texel_of(source.height),
                    self.bloom_ceiling,
                    0.0,
                ],
                0,
                if level == 0 { BLOOM_CEILED } else { 0 },
            );
            self.compute_barrier(commands);
            source = *size;
        }
        self.record_blurs(commands, targets)?;
        // The present pass reads the bloom and the exposure; the copy reads
        // the exposure.
        self.barrier(
            commands,
            (
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::AccessFlags::SHADER_WRITE,
            ),
            (
                vk::PipelineStageFlags::FRAGMENT_SHADER | vk::PipelineStageFlags::TRANSFER,
                vk::AccessFlags::SHADER_READ | vk::AccessFlags::TRANSFER_READ,
            ),
        );
        let post_slot = self
            .slots
            .get_mut(slot)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        let whole = vk::BufferCopy::default().size(
            vk::DeviceSize::try_from(EXPOSURE_BYTES).map_err(|_| RenderError::ResourceTooLarge)?,
        );
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope, both buffers are that long and were created for this
        // transfer, and the barrier above made the state visible to it.
        unsafe {
            device.cmd_copy_buffer(
                commands,
                self.exposure.handle(),
                post_slot.read.handle(),
                &[whole],
            );
        }
        post_slot.awaited = true;
        Ok(())
    }

    /// Records the blurs of the bloom, each across, down, then added to
    /// the bloom, the first replacing what it held; or the bloom emptied
    /// when there is none.
    fn record_blurs(
        &self,
        commands: vk::CommandBuffer,
        targets: &PostTargets,
    ) -> Result<(), RenderError> {
        let level = |pass: &BlurPass| {
            let place = pass.level as usize;
            targets
                .level_sets
                .get(place)
                .copied()
                .zip(targets.level_sizes.get(place).copied())
                .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))
        };
        let bloom_size = *targets
            .level_sizes
            .first()
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        let first_sets = *targets
            .level_sets
            .first()
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        if self.passes.is_empty() {
            self.dispatch_level(
                commands,
                self.pipelines.combine,
                first_sets.combination,
                bloom_size,
                [0.0; 4],
                0,
                BLOOM_REPLACES,
            );
            self.compute_barrier(commands);
            return Ok(());
        }
        for (place, pass) in self.passes.iter().enumerate() {
            let (sets, size) = level(pass)?;
            self.dispatch_level(
                commands,
                self.pipelines.blur,
                sets.across,
                size,
                [texel_of(size.width), 0.0, pass.sigma, 0.0],
                pass.taps,
                0,
            );
            self.compute_barrier(commands);
            self.dispatch_level(
                commands,
                self.pipelines.blur,
                sets.down,
                size,
                [0.0, texel_of(size.height), pass.sigma, 0.0],
                pass.taps,
                0,
            );
            self.compute_barrier(commands);
            let flags = if place == 0 { BLOOM_REPLACES } else { 0 };
            self.dispatch_level(
                commands,
                self.pipelines.combine,
                sets.combination,
                bloom_size,
                [0.0, 0.0, 0.0, pass.weight],
                0,
                flags,
            );
            self.compute_barrier(commands);
        }
        Ok(())
    }

    /// Records one pass of the bloom over an image of `size`.
    #[expect(
        clippy::too_many_arguments,
        reason = "the values of one pass, each a value of its push constants"
    )]
    fn dispatch_level(
        &self,
        commands: vk::CommandBuffer,
        pipeline: vk::Pipeline,
        set: vk::DescriptorSet,
        size: vk::Extent2D,
        sampling: [f32; 4],
        tap_count: u32,
        flags: u32,
    ) {
        self.dispatch(
            commands,
            pipeline,
            set,
            &PostConstants {
                sampling,
                target_width: size.width,
                target_height: size.height,
                tap_count,
                flags,
            },
            size.width.div_ceil(BLOOM_GROUP_SIDE),
            size.height.div_ceil(BLOOM_GROUP_SIDE),
        );
    }

    /// Records a dispatch of a compute pipeline with one set and its push
    /// constants.
    fn dispatch(
        &self,
        commands: vk::CommandBuffer,
        pipeline: vk::Pipeline,
        set: vk::DescriptorSet,
        constants: &PostConstants,
        groups_x: u32,
        groups_y: u32,
    ) {
        let device = &self.pipelines.gpu.device;
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope; the pipeline, the set and the layout belong to this device,
        // the set to the layout's set of these passes, and the push
        // constants match its range.
        unsafe {
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, pipeline);
            device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::COMPUTE,
                self.pipelines.layout,
                POST_SET,
                &[set],
                &[],
            );
            device.cmd_push_constants(
                commands,
                self.pipelines.layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                bytemuck::bytes_of(constants),
            );
            device.cmd_dispatch(commands, groups_x, groups_y, 1);
        }
    }

    /// Records that the compute shaders that follow wait for those before
    /// them, and see what they wrote.
    fn compute_barrier(&self, commands: vk::CommandBuffer) {
        self.barrier(
            commands,
            (
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::AccessFlags::SHADER_WRITE,
            ),
            (vk::PipelineStageFlags::COMPUTE_SHADER, SHADER_ACCESS),
        );
    }

    /// Records that what follows, in the stages and with the accesses of
    /// `destination`, waits for what came before in those of `source`.
    fn barrier(
        &self,
        commands: vk::CommandBuffer,
        (source_stages, source_access): (vk::PipelineStageFlags, vk::AccessFlags),
        (destination_stages, destination_access): (vk::PipelineStageFlags, vk::AccessFlags),
    ) {
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope.
        unsafe {
            self.pipelines.gpu.device.cmd_pipeline_barrier(
                commands,
                source_stages,
                destination_stages,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(source_access)
                    .dst_access_mask(destination_access)],
                &[],
                &[],
            );
        }
    }

    /// Records the present pass of a slot's frame inside the rendering
    /// scope begun for it, which draws to the image shown: binds its
    /// pipeline, the frame set `frame_set` and the slot's set, and draws.
    pub(crate) fn record_present(
        &self,
        commands: vk::CommandBuffer,
        slot: usize,
        frame_set: vk::DescriptorSet,
        vertex_count: u32,
    ) -> Result<(), RenderError> {
        let post_set = *self
            .targets
            .as_ref()
            .and_then(|targets| targets.frame_sets.get(slot))
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        let device = &self.pipelines.gpu.device;
        // SAFETY: the command buffer is recording inside a rendering scope
        // whose attachments match the present pipeline; both sets belong to
        // this device and to the sets of its layout, and the frame set holds
        // the scene colour and the counts of overdraw in the layouts read.
        unsafe {
            device.cmd_bind_pipeline(
                commands,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipelines.present,
            );
            device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipelines.layout,
                0,
                &[frame_set, post_set],
                &[],
            );
            device.cmd_draw(commands, vertex_count, 1, 0, 0);
        }
        Ok(())
    }
}

/// The size of a texel of an image `texels` wide, in coordinates of 0 to 1.
fn texel_of(texels: u32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "image sides, which a float holds exactly"
    )]
    let texels = texels.max(1) as f32;
    1.0 / texels
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    /// Size Vulkan guarantees for push constants on every device.
    const GUARANTEED_PUSH_CONSTANT_SIZE: usize = 128;

    #[test]
    fn embedded_shaders_are_whole_spirv_words() {
        for shader in [
            HISTOGRAM_SHADER,
            ADAPT_SHADER,
            DOWNSAMPLE_SHADER,
            BLUR_SHADER,
            COMBINE_SHADER,
            PRESENT_SHADER,
        ] {
            assert!(ash::util::read_spv(&mut Cursor::new(shader)).is_ok());
        }
    }

    #[test]
    fn the_constants_of_a_pass_fit_in_the_guaranteed_push_constant_size() {
        assert!(size_of::<PostConstants>() <= GUARANTEED_PUSH_CONSTANT_SIZE);
    }

    #[test]
    fn the_bloom_halves_the_picture_down_to_a_texel_at_most_eight_times() {
        let sizes = level_sizes(vk::Extent2D {
            width: 1920,
            height: 1080,
        });
        assert_eq!(sizes.len(), BLOOM_LEVELS as usize);
        assert_eq!(
            sizes[0],
            vk::Extent2D {
                width: 960,
                height: 540
            }
        );
        assert_eq!(
            sizes[7],
            vk::Extent2D {
                width: 7,
                height: 4
            }
        );
        let tiny = level_sizes(vk::Extent2D {
            width: 4,
            height: 1,
        });
        assert_eq!(
            tiny,
            [
                vk::Extent2D {
                    width: 2,
                    height: 1
                },
                vk::Extent2D {
                    width: 1,
                    height: 1
                }
            ]
        );
        assert!(
            level_sizes(vk::Extent2D {
                width: 1,
                height: 1
            })
            .is_empty()
        );
    }

    #[test]
    fn texels_are_measured_in_coordinates_of_zero_to_one() {
        assert!((texel_of(4) - 0.25).abs() < f32::EPSILON);
        assert!((texel_of(0) - 1.0).abs() < f32::EPSILON);
    }
}
