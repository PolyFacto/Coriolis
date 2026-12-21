//! The shadow maps of the sun and the moon on the graphics card: an array
//! of the fine cascades, two maps of the far cascade, the passes that draw
//! into them and the values the passes that read them share, as
//! `cascades.rs` places them. Each frame draws the fine cascades whole and
//! a share of the casters of the far cascade into the map of it that is
//! not read, which is read from the frame that draws its last share.
//!
//! The shadows are drawn after the geometry passes of the camera, which
//! leave the level of detail of each instance for them, and before the
//! lighting pass, which reads them. A selection pass on the graphics card
//! first lists, for each batch, the runs that may cast into each cascade
//! drawn, apart for those drawn into depth alone, with no fragment shader;
//! indirect draw calls then draw each list, as `shaders/shadow_casting.slang`
//! says.

use std::ops::Range;
use std::sync::Arc;

use ash::vk;
use gpu_allocator::MemoryLocation;

use crate::atmosphere::SkyLights;
use crate::buffer::Buffer;
use crate::cascades::{
    CASCADE_BLEND_SHARE, Cascade, CascadeView, DEFAULT_SHADOW_RESOLUTIONS, FAR_LAYERS,
    FINE_CASCADES, FarCascade, FarDrawing, FarFrame, LightBasis, SMALL_CASTER_TEXELS,
    ShadowResolutions, ShadowSettings, ShadowedLight, far_fade, fine_cascades, fine_slice_planes,
};
use crate::cluster_pipeline::ClusterPipeline;
use crate::depth_pyramid::DEPTH_READ_LAYOUT;
use crate::error::RenderError;
use crate::gpu::{DEPTH_FORMAT, Gpu};
use crate::interface::{
    BATCH_SET, DRAW_CASCADE_SHIFT, DRAW_DEPTH_ONLY, DRAWN_FAR_CASCADE, DrawConstants, FAR_CASCADE,
    FINE_CASCADE_COUNT, FRAME_SET, GEOMETRY_SET, SHADOW_ARGS_BINDING, SHADOW_COUNTS_BINDING,
    SHADOW_LIST_SET, SHADOW_LISTS_BINDING, SHADOW_PATH_COUNT, SHADOW_PATH_DEPTH_ONLY,
    SHADOW_PATH_MASKED, SHADOW_SELECT_GROUP_SIZE, ShadowSelectConstants, ShadowUniforms,
};
use crate::pipeline::{
    Blend, DepthUse, PipelineDescription, Shape, create_compute_pipeline, create_graphics_pipeline,
    size_as_u32,
};
use crate::projection::pixels_as_f32;
use crate::renderer::{Camera, DEPTH_RANGE, NEAR_PLANE};
use crate::texture::{
    DEPTH_STAGES, GpuImage, ImageDescription, ImageKind, LayoutChange, change_layout,
    subresource_range,
};
use crate::timing::Mark;

/// Compiled selection of the casters, in `shaders/shadow_casting.slang`.
const SHADOW_SELECT_SHADER: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/shadow_select.comp.spv"));

/// Compiled task stage of `shaders/shadow_casting.slang`.
const SHADOW_TASK_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shadow.task.spv"));

/// Compiled mesh stage of `shaders/shadow_casting.slang` for what is drawn
/// into depth alone.
const SHADOW_DEPTH_MESH_SHADER: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/shadow_depth.mesh.spv"));

/// Compiled mesh stage of `shaders/shadow_casting.slang` for what is drawn
/// through the fragment shader.
const SHADOW_MESH_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shadow.mesh.spv"));

/// Compiled fragment stage of `shaders/shadow_casting.slang`.
const SHADOW_FRAGMENT_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shadow.frag.spv"));

/// Number of sets of the layout of the passes of the shadows: those of the
/// cluster pipeline, then the set of the lists of casters.
const SHADOW_SET_COUNT: usize = SHADOW_LIST_SET as usize + 1;

/// Rows of the matrix of a cascade the shaders get: across, up and depth.
const CASCADE_ROWS: usize = 3;

/// Depth a shadow map is cleared to: the farthest from the light, where
/// nothing casts.
pub(crate) const CLEARED_DEPTH: f32 = 0.0;

/// How thick what the depth buffer holds is taken to be when a contact
/// shadow passes behind it, in metres: behind more than that, the step has
/// passed behind it rather than into it.
const CONTACT_THICKNESS: f32 = 0.1;

/// How much farther than the depth buffer, as a share of the distance from
/// the camera, a step of a contact shadow must be to be behind it: what
/// keeps a surface from shadowing itself through the precision of depth.
const CONTACT_DEPTH_TOLERANCE: f32 = 0.002;

/// Number of ways a caster is drawn: depth alone, or through the fragment
/// shader.
pub(crate) const SHADOW_PATHS: usize = SHADOW_PATH_COUNT as usize;

/// Number of lists of casters of a batch: one per cascade drawn and way.
const LISTS_PER_BATCH: u32 = (FINE_CASCADE_COUNT + 1) * SHADOW_PATH_COUNT;

/// The values of an indirect draw call before the selection counts into
/// it: no group along x, one along y and z.
const EMPTY_CALL: [u32; 3] = [0, 1, 1];

/// The largest update of a buffer one command may make, in bytes.
const MAX_BUFFER_UPDATE: usize = 65_536;

/// The stages that read the values pushed by the passes of the shadows:
/// those of the draw calls and those of the selection.
pub(crate) const SHADOW_CONSTANT_STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::TASK_EXT.as_raw()
        | vk::ShaderStageFlags::MESH_EXT.as_raw()
        | vk::ShaderStageFlags::FRAGMENT.as_raw()
        | vk::ShaderStageFlags::COMPUTE.as_raw(),
);

/// The stages that read the lists of casters: the selection that writes
/// them and the task shader that draws from them.
const LIST_STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::TASK_EXT.as_raw() | vk::ShaderStageFlags::COMPUTE.as_raw(),
);

/// A shadow map whose previous picture is discarded once the frames before
/// are done reading it, about to be drawn to.
pub(crate) const SHADOW_MAP_TO_DRAWABLE: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
    source_access: vk::AccessFlags::empty(),
    destination_access: DEPTH_ACCESS,
    source_stage: vk::PipelineStageFlags::FRAGMENT_SHADER,
    destination_stage: DEPTH_STAGES,
};

/// A map of the far cascade drawn in part by earlier frames, about to be
/// drawn to further.
const SHADOW_MAP_TO_DRAWN_FURTHER: LayoutChange = LayoutChange {
    old_layout: DEPTH_READ_LAYOUT,
    new_layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
    source_access: vk::AccessFlags::empty(),
    destination_access: DEPTH_ACCESS,
    source_stage: vk::PipelineStageFlags::FRAGMENT_SHADER,
    destination_stage: DEPTH_STAGES,
};

/// How a depth attachment is used: read and written.
pub(crate) const DEPTH_ACCESS: vk::AccessFlags = vk::AccessFlags::from_raw(
    vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ.as_raw()
        | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE.as_raw(),
);

/// A shadow map just drawn, about to be read by the passes that light.
pub(crate) const SHADOW_MAP_TO_READABLE: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
    new_layout: DEPTH_READ_LAYOUT,
    source_access: vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
    destination_access: vk::AccessFlags::SHADER_READ,
    source_stage: DEPTH_STAGES,
    destination_stage: vk::PipelineStageFlags::FRAGMENT_SHADER,
};

/// What the shadows of a frame are drawn from.
pub(crate) struct ShadowFrame<'a> {
    /// Where the scene is seen from.
    pub(crate) camera: &'a Camera,
    /// Width over height of the picture.
    pub(crate) aspect_ratio: f32,
    /// The sun and the moon.
    pub(crate) sky: &'a SkyLights,
    /// How shadows are drawn.
    pub(crate) settings: &'a ShadowSettings,
    /// Which copy of the state of each instance holds the level of detail
    /// the passes of the camera chose in the frame.
    pub(crate) level_parity: u32,
    /// Number of the opaque runs of each batch the frame draws, the scene
    /// first: those that may cast.
    pub(crate) run_counts: &'a [u32],
}

/// What a frame draws into the shadow maps.
#[derive(Clone, Copy)]
pub(crate) struct ShadowPass {
    /// Which frame in flight draws them.
    slot: usize,
    /// What it draws into the far cascade.
    far: FarDrawing,
}

/// A batch whose opaque runs cast shadows.
#[derive(Clone, Copy)]
pub(crate) struct ShadowBatch {
    /// Its set of the cluster pipeline.
    pub(crate) set: vk::DescriptorSet,
    /// Number of its opaque runs, from the first.
    pub(crate) run_count: u32,
    /// Place of its first instance among the instances of both batches.
    pub(crate) instance_offset: u32,
}

/// Where the lists of casters of the batches lie in the buffers of a frame
/// in flight: for each batch, a list per cascade drawn and way, each able
/// to hold every opaque run of the batch, and the indirect draw calls of
/// each list, each drawing up to as many runs as one call may.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ListLayout {
    /// Number of runs each list of each batch may hold, the scene first.
    capacities: Vec<u32>,
    /// Number of runs one draw call may draw.
    chunk_runs: u32,
}

impl ListLayout {
    /// Number of draw calls of each list.
    fn chunk_count(&self) -> u32 {
        self.capacities
            .iter()
            .map(|capacity| capacity.div_ceil(self.chunk_runs))
            .max()
            .unwrap_or(0)
            .max(1)
    }

    /// Place of the first list of batch `batch` among all lists.
    fn first_list(batch: u32) -> u32 {
        batch * LISTS_PER_BATCH
    }

    /// Place of the first entry of the lists of batch `batch`.
    fn first_entry(&self, batch: usize) -> u32 {
        self.capacities
            .iter()
            .take(batch)
            .map(|capacity| capacity * LISTS_PER_BATCH)
            .sum()
    }

    /// Number of entries of all lists, at least one.
    fn entry_count(&self) -> u32 {
        self.first_entry(self.capacities.len()).max(1)
    }

    /// Number of lists of all batches, at least one.
    fn list_count(&self) -> u32 {
        (u32::try_from(self.capacities.len()).unwrap_or(u32::MAX) * LISTS_PER_BATCH).max(1)
    }

    /// Number of indirect draw calls of all lists.
    fn call_count(&self) -> u32 {
        self.list_count() * self.chunk_count()
    }

    /// Place, among the lists of batch `batch`, of the list of the cascade
    /// drawn at `slot`, the fine ones first then the far one, and of way
    /// `path`.
    fn local_list(slot: u32, path: u32) -> u32 {
        slot * SHADOW_PATH_COUNT + path
    }

    /// The draw calls of the list of the cascade drawn at `slot` and way
    /// `path` of batch `batch`: for each, the place of its first entry
    /// and of its indirect call.
    fn calls(&self, batch: usize, slot: u32, path: u32) -> impl Iterator<Item = (u32, u32)> + '_ {
        let local = Self::local_list(slot, path);
        let batch_place = u32::try_from(batch).unwrap_or(u32::MAX);
        let capacity = self.capacities.get(batch).copied().unwrap_or(0);
        let first_entry = self.first_entry(batch) + local * capacity;
        let list = Self::first_list(batch_place) + local;
        let chunk_count = self.chunk_count();
        (0..capacity.div_ceil(self.chunk_runs)).map(move |chunk| {
            (
                first_entry + chunk * self.chunk_runs,
                list * chunk_count + chunk,
            )
        })
    }

    /// What the selection of batch `batch` of `run_count` runs is told,
    /// drawing share `far_part` of `far_part_count` of the far cascade.
    fn select_constants(
        &self,
        batch: usize,
        run_count: u32,
        far: &FarDrawing,
    ) -> ShadowSelectConstants {
        ShadowSelectConstants {
            run_count,
            first_list: Self::first_list(u32::try_from(batch).unwrap_or(u32::MAX)),
            first_entry: self.first_entry(batch),
            list_capacity: self.capacities.get(batch).copied().unwrap_or(0),
            chunk_runs: self.chunk_runs,
            chunk_count: self.chunk_count(),
            far_part: far.part,
            far_part_count: far.part_count,
        }
    }

    /// Whether lists of this layout hold the runs `run_counts`.
    fn holds(&self, run_counts: &[u32]) -> bool {
        run_counts.len() <= self.capacities.len()
            && run_counts
                .iter()
                .zip(&self.capacities)
                .all(|(count, capacity)| count <= capacity)
    }

    /// A layout that holds `run_counts` and what `self` holds, with room
    /// to grow so that it is seldom made again.
    fn grown(&self, run_counts: &[u32]) -> Self {
        let length = run_counts.len().max(self.capacities.len());
        let capacities = (0..length)
            .map(|batch| {
                let needed = run_counts
                    .get(batch)
                    .copied()
                    .unwrap_or(0)
                    .next_power_of_two();
                needed.max(self.capacities.get(batch).copied().unwrap_or(0))
            })
            .collect();
        Self {
            capacities,
            chunk_runs: self.chunk_runs,
        }
    }
}

/// The lists of casters of a frame in flight, the counts of their entries
/// and their indirect draw calls, and the set that names them.
struct ShadowLists {
    layout: ListLayout,
    lists: Buffer,
    counts: Buffer,
    calls: Buffer,
    /// The values the indirect calls start each frame from.
    empty_calls: Vec<u32>,
    set: vk::DescriptorSet,
}

impl ShadowLists {
    /// Lists laid out as `layout`, named by `set`.
    fn new(
        gpu: &Arc<Gpu>,
        layout: ListLayout,
        set: vk::DescriptorSet,
    ) -> Result<Self, RenderError> {
        let words = |count: u32| -> Result<usize, RenderError> {
            usize::try_from(count)
                .map_err(|_| RenderError::ResourceTooLarge)?
                .checked_mul(size_of::<u32>())
                .ok_or(RenderError::ResourceTooLarge)
        };
        let storage = vk::BufferUsageFlags::STORAGE_BUFFER;
        let transfer = vk::BufferUsageFlags::TRANSFER_DST;
        let lists = Buffer::new(
            gpu,
            "shadow caster lists",
            words(layout.entry_count())?,
            storage,
            MemoryLocation::GpuOnly,
        )?;
        let counts = Buffer::new(
            gpu,
            "shadow caster counts",
            words(layout.list_count())?,
            storage | transfer,
            MemoryLocation::GpuOnly,
        )?;
        let call_words = layout.call_count() * u32::try_from(EMPTY_CALL.len()).unwrap_or(0);
        let calls = Buffer::new(
            gpu,
            "shadow draw calls",
            words(call_words)?,
            storage | transfer | vk::BufferUsageFlags::INDIRECT_BUFFER,
            MemoryLocation::GpuOnly,
        )?;
        let empty_calls = EMPTY_CALL
            .iter()
            .copied()
            .cycle()
            .take(usize::try_from(call_words).map_err(|_| RenderError::ResourceTooLarge)?)
            .collect();
        let shadow_lists = Self {
            layout,
            lists,
            counts,
            calls,
            empty_calls,
            set,
        };
        let infos = [
            (SHADOW_LISTS_BINDING, shadow_lists.lists.handle()),
            (SHADOW_COUNTS_BINDING, shadow_lists.counts.handle()),
            (SHADOW_ARGS_BINDING, shadow_lists.calls.handle()),
        ]
        .map(|(binding, buffer)| {
            (
                binding,
                [vk::DescriptorBufferInfo::default()
                    .buffer(buffer)
                    .range(vk::WHOLE_SIZE)],
            )
        });
        let writes = infos.each_ref().map(|(binding, info)| {
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(*binding)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(info)
        });
        // SAFETY: the set and the buffers belong to this device, and no
        // frame that uses the set is drawing: its slot was waited for.
        unsafe { gpu.device.update_descriptor_sets(&writes, &[]) };
        Ok(shadow_lists)
    }

    /// Records the clearing of the counts and of the indirect calls, before
    /// the selection.
    fn record_reset(&self, device: &ash::Device, commands: vk::CommandBuffer) {
        let bytes: &[u8] = bytemuck::cast_slice(&self.empty_calls);
        // SAFETY: the command buffer is recording outside a rendering scope,
        // the buffers were created for transfers, and every piece of the
        // update lies within the buffer of the calls, at a multiple of four
        // bytes and no larger than one update may be.
        unsafe {
            device.cmd_fill_buffer(commands, self.counts.handle(), 0, vk::WHOLE_SIZE, 0);
            for (place, piece) in (0..).zip(bytes.chunks(MAX_BUFFER_UPDATE)) {
                let offset = vk::DeviceSize::try_from(place * MAX_BUFFER_UPDATE).unwrap_or(0);
                device.cmd_update_buffer(commands, self.calls.handle(), offset, piece);
            }
        }
    }
}

/// The images of the shadow maps, at the resolutions of the client.
struct Targets {
    gpu: Arc<Gpu>,
    resolutions: ShadowResolutions,
    /// The fine cascades, one layer each, nearest first.
    fine: GpuImage,
    /// A view of each layer of `fine`, to draw into.
    fine_layers: [vk::ImageView; FINE_CASCADES],
    /// The maps of the far cascade, one read while the other is drawn.
    far: GpuImage,
    /// A view of each layer of `far`, to draw into.
    far_layers: [vk::ImageView; FAR_MAPS],
}

/// Number of maps of the far cascade.
const FAR_MAPS: usize = FAR_LAYERS as usize;

impl Targets {
    fn new(gpu: &Arc<Gpu>, resolutions: ShadowResolutions) -> Result<Self, RenderError> {
        let usage = vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED;
        let square = |side| vk::Extent2D {
            width: side,
            height: side,
        };
        let layers = u32::try_from(FINE_CASCADES).map_err(|_| RenderError::ResourceTooLarge)?;
        let fine = GpuImage::new(
            gpu,
            &ImageDescription {
                name: "fine shadow cascades",
                format: DEPTH_FORMAT,
                extent: square(resolutions.cascades),
                mip_levels: 1,
                usage,
                aspect: vk::ImageAspectFlags::DEPTH,
                kind: ImageKind::Layers(layers),
            },
        )?;
        let far = GpuImage::new(
            gpu,
            &ImageDescription {
                name: "far shadow cascades",
                format: DEPTH_FORMAT,
                extent: square(resolutions.far),
                mip_levels: 1,
                usage,
                aspect: vk::ImageAspectFlags::DEPTH,
                kind: ImageKind::Layers(FAR_LAYERS),
            },
        )?;
        let mut targets = Self {
            gpu: Arc::clone(gpu),
            resolutions,
            fine,
            fine_layers: [vk::ImageView::null(); FINE_CASCADES],
            far,
            far_layers: [vk::ImageView::null(); FAR_MAPS],
        };
        for (layer, view) in (0..).zip(&mut targets.fine_layers) {
            *view = layer_view(gpu, targets.fine.handle(), DEPTH_FORMAT, layer)?;
        }
        for (layer, view) in (0..).zip(&mut targets.far_layers) {
            *view = layer_view(gpu, targets.far.handle(), DEPTH_FORMAT, layer)?;
        }
        Ok(targets)
    }

    /// The view of the map of the far cascade in layer `layer`.
    fn far_layer(&self, layer: u32) -> vk::ImageView {
        usize::try_from(layer)
            .ok()
            .and_then(|layer| self.far_layers.get(layer))
            .copied()
            .unwrap_or_default()
    }
}

/// A view of layer `layer` of the depth image `image` of `format`, to draw
/// into.
pub(crate) fn layer_view(
    gpu: &Gpu,
    image: vk::Image,
    format: vk::Format,
    layer: u32,
) -> Result<vk::ImageView, RenderError> {
    let view_info = vk::ImageViewCreateInfo::default()
        .image(image)
        .view_type(vk::ImageViewType::TYPE_2D)
        .format(format)
        .subresource_range(
            subresource_range(vk::ImageAspectFlags::DEPTH, 0, 1)
                .base_array_layer(layer)
                .layer_count(1),
        );
    // SAFETY: the image belongs to this device, is of this format and has
    // this layer; callers store the view at once, so that a later failure
    // still destroys it on drop.
    Ok(unsafe { gpu.device.create_image_view(&view_info, None)? })
}

impl Drop for Targets {
    fn drop(&mut self) {
        // SAFETY: the views belong to this device, destroying a null view is
        // allowed, and the renderer waits for the device to be idle before
        // dropping resources.
        unsafe {
            for view in self.fine_layers.into_iter().chain(self.far_layers) {
                self.gpu.device.destroy_image_view(view, None);
            }
        }
    }
}

/// The range of the layers `layers` of a depth image.
pub(crate) fn layer_range(layers: Range<u32>) -> vk::ImageSubresourceRange {
    subresource_range(vk::ImageAspectFlags::DEPTH, 0, 1)
        .base_array_layer(layers.start)
        .layer_count(layers.end - layers.start)
}

/// What one cascade a frame draws is drawn into.
struct DrawnMap {
    view: vk::ImageView,
    side: u32,
    /// Its place among the cascades the shaders read.
    cascade: u32,
    /// Its place among the lists of casters.
    list_slot: u32,
    /// Whether it starts from a cleared map.
    clears: bool,
}

/// What the passes that draw the shadow maps of the sun and the moon share
/// with those that draw the shadow maps of lights: the layout of the passes,
/// that of their set of lists of casters, the pipelines of each way, and the
/// sampler that compares a depth with a shadow map.
#[derive(Clone, Copy)]
pub(crate) struct CasterPasses {
    pub(crate) layout: vk::PipelineLayout,
    pub(crate) list_set_layout: vk::DescriptorSetLayout,
    pub(crate) pipelines: [vk::Pipeline; SHADOW_PATHS],
    pub(crate) sampler: vk::Sampler,
}

impl CasterPasses {
    /// Records the binding of the frame set, the geometry set and the set
    /// of the lists `list_set` at `bind_point`.
    pub(crate) fn bind_sets(
        &self,
        device: &ash::Device,
        commands: vk::CommandBuffer,
        bind_point: vk::PipelineBindPoint,
        (frame_set, geometry_set): (vk::DescriptorSet, vk::DescriptorSet),
        list_set: vk::DescriptorSet,
    ) {
        for (set, descriptors) in [
            (FRAME_SET, frame_set),
            (GEOMETRY_SET, geometry_set),
            (SHADOW_LIST_SET, list_set),
        ] {
            // SAFETY: callers record outside or inside a rendering scope as
            // the bind point allows, and every set belongs to the layout of
            // the passes at its place.
            unsafe {
                device.cmd_bind_descriptor_sets(
                    commands,
                    bind_point,
                    self.layout,
                    set,
                    &[descriptors],
                    &[],
                );
            }
        }
    }
}

/// Records the start of the drawing of a shadow map, `view` of a depth
/// image `side` texels wide in the layout of an attachment, cleared first
/// when it `clears`, and sets the viewport and the scissor to the whole
/// map. The caller ends the rendering scope.
pub(crate) fn begin_map(
    device: &ash::Device,
    commands: vk::CommandBuffer,
    view: vk::ImageView,
    side: u32,
    clears: bool,
) {
    let extent = vk::Extent2D {
        width: side,
        height: side,
    };
    let depth_attachment = vk::RenderingAttachmentInfo::default()
        .image_view(view)
        .image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
        .load_op(if clears {
            vk::AttachmentLoadOp::CLEAR
        } else {
            vk::AttachmentLoadOp::LOAD
        })
        .store_op(vk::AttachmentStoreOp::STORE)
        .clear_value(vk::ClearValue {
            depth_stencil: vk::ClearDepthStencilValue {
                depth: CLEARED_DEPTH,
                stencil: 0,
            },
        });
    let rendering_info = vk::RenderingInfo::default()
        .render_area(extent.into())
        .layer_count(1)
        .depth_attachment(&depth_attachment);
    let viewport = vk::Viewport::default()
        .width(pixels_as_f32(side))
        .height(pixels_as_f32(side))
        .min_depth(DEPTH_RANGE.0)
        .max_depth(DEPTH_RANGE.1);
    // SAFETY: callers record outside a rendering scope, with the view in
    // the layout of an attachment, and end the scope this starts.
    unsafe {
        device.cmd_begin_rendering(commands, &rendering_info);
        device.cmd_set_viewport(commands, 0, &[viewport]);
        device.cmd_set_scissor(commands, 0, &[extent.into()]);
    }
}

/// The shadow maps, the passes that draw them and the values each frame in
/// flight reads them with.
pub(crate) struct ShadowMaps {
    gpu: Arc<Gpu>,
    /// The layout of the passes: the sets of the cluster pipeline, then the
    /// set of the lists of casters.
    layout: vk::PipelineLayout,
    /// The layout of the set of the lists of casters.
    list_set_layout: vk::DescriptorSetLayout,
    /// Where the sets of the lists of casters come from.
    pool: vk::DescriptorPool,
    /// Lists, for each batch, the runs that cast into each cascade drawn.
    select: vk::Pipeline,
    /// Draw the depth of what casts into a cascade, each way.
    pipelines: [vk::Pipeline; SHADOW_PATHS],
    /// Compares a depth with the shadow maps, filtered bilinearly when the
    /// graphics card can.
    sampler: vk::Sampler,
    targets: Targets,
    /// The values of the shadows of each frame in flight.
    uniforms: Vec<Buffer>,
    /// The lists of casters of each frame in flight.
    lists: Vec<ShadowLists>,
    far: FarCascade,
}

impl ShadowMaps {
    /// Builds the shadow maps at the resolutions the renderer starts with,
    /// drawn through the sets of `clusters`, and points the set of each
    /// frame in flight, `frame_sets` in the order of the frames, to them
    /// and to values of its own.
    pub(crate) fn new(
        gpu: &Arc<Gpu>,
        clusters: &ClusterPipeline,
        frame_sets: &[vk::DescriptorSet],
    ) -> Result<Self, RenderError> {
        let filter = if gpu
            .optimal_features(DEPTH_FORMAT)
            .contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR)
        {
            vk::Filter::LINEAR
        } else {
            vk::Filter::NEAREST
        };
        let sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(filter)
            .min_filter(filter)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .compare_enable(true)
            // Lit where the point is at least as near the light as what
            // the map holds: depth grows towards the light.
            .compare_op(vk::CompareOp::GREATER_OR_EQUAL);
        let targets = Targets::new(gpu, DEFAULT_SHADOW_RESOLUTIONS)?;
        let mut uniforms = Vec::with_capacity(frame_sets.len());
        for _ in frame_sets {
            uniforms.push(Buffer::cpu_writable(
                gpu,
                "shadow uniforms",
                size_of::<ShadowUniforms>(),
                vk::BufferUsageFlags::UNIFORM_BUFFER,
            )?);
        }
        let mut shadows = Self {
            gpu: Arc::clone(gpu),
            layout: vk::PipelineLayout::null(),
            list_set_layout: vk::DescriptorSetLayout::null(),
            pool: vk::DescriptorPool::null(),
            select: vk::Pipeline::null(),
            pipelines: [vk::Pipeline::null(); SHADOW_PATHS],
            sampler: vk::Sampler::null(),
            targets,
            uniforms,
            lists: Vec::with_capacity(frame_sets.len()),
            far: FarCascade::new(),
        };
        // SAFETY: the device is alive and `sampler_info` is fully
        // initialised; the sampler is stored at once, so that a later
        // failure still destroys it on drop.
        shadows.sampler = unsafe { gpu.device.create_sampler(&sampler_info, None)? };
        shadows.create_layouts(clusters, frame_sets.len())?;
        shadows.create_pipelines()?;
        let empty = ListLayout {
            capacities: Vec::new(),
            chunk_runs: gpu.max_task_groups,
        };
        for set in shadows.allocate_list_sets(frame_sets.len())? {
            shadows
                .lists
                .push(ShadowLists::new(gpu, empty.clone(), set)?);
        }
        shadows.write_sets(clusters, frame_sets);
        Ok(shadows)
    }

    /// Creates the layout of the set of the lists, the layout of the passes
    /// and a pool of a set of lists for each of `frame_count` frames.
    fn create_layouts(
        &mut self,
        clusters: &ClusterPipeline,
        frame_count: usize,
    ) -> Result<(), RenderError> {
        let storage = vk::DescriptorType::STORAGE_BUFFER;
        let compute = vk::ShaderStageFlags::COMPUTE;
        let bindings = [
            (SHADOW_LISTS_BINDING, LIST_STAGES),
            (SHADOW_COUNTS_BINDING, compute),
            (SHADOW_ARGS_BINDING, compute),
        ]
        .map(|(binding, stages)| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(binding)
                .descriptor_type(storage)
                .descriptor_count(1)
                .stage_flags(stages)
        });
        let set_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        let device = &self.gpu.device;
        // SAFETY: the device is alive and `set_info` is fully initialised;
        // the layout is stored at once, so that a later failure still
        // destroys it on drop.
        self.list_set_layout = unsafe { device.create_descriptor_set_layout(&set_info, None)? };
        let [frame, geometry, batch] = clusters.set_layouts();
        let mut set_layouts = [vk::DescriptorSetLayout::null(); SHADOW_SET_COUNT];
        for (set, layout) in [
            (FRAME_SET, frame),
            (GEOMETRY_SET, geometry),
            (BATCH_SET, batch),
            (SHADOW_LIST_SET, self.list_set_layout),
        ] {
            let place = usize::try_from(set)
                .ok()
                .and_then(|set| set_layouts.get_mut(set))
                .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
            *place = layout;
        }
        let push_constants = [vk::PushConstantRange::default()
            .stage_flags(SHADOW_CONSTANT_STAGES)
            .size(size_as_u32::<DrawConstants>()?.max(size_as_u32::<ShadowSelectConstants>()?))];
        let layout_info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&set_layouts)
            .push_constant_ranges(&push_constants);
        let set_count = u32::try_from(frame_count).map_err(|_| RenderError::ResourceTooLarge)?;
        let pool_sizes = [vk::DescriptorPoolSize::default()
            .ty(storage)
            .descriptor_count(set_count * u32::try_from(bindings.len()).unwrap_or(0))];
        let pool_info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(set_count)
            .pool_sizes(&pool_sizes);
        // SAFETY: the device is alive, both infos are fully initialised and
        // the set layouts they name are alive; each object is stored at
        // once, so that a later failure still destroys it on drop.
        unsafe {
            self.layout = device.create_pipeline_layout(&layout_info, None)?;
            self.pool = device.create_descriptor_pool(&pool_info, None)?;
        }
        Ok(())
    }

    /// Allocates a set of lists for each of `frame_count` frames.
    fn allocate_list_sets(
        &self,
        frame_count: usize,
    ) -> Result<Vec<vk::DescriptorSet>, RenderError> {
        let layouts = vec![self.list_set_layout; frame_count];
        let allocate_info = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(self.pool)
            .set_layouts(&layouts);
        // SAFETY: the pool was made for this many sets of this layout.
        Ok(unsafe { self.gpu.device.allocate_descriptor_sets(&allocate_info)? })
    }

    /// Creates the selection and the pipelines that draw each way. Every
    /// surface casts from both sides, and nothing is written but depth.
    fn create_pipelines(&mut self) -> Result<(), RenderError> {
        self.select = create_compute_pipeline(&self.gpu, self.layout, SHADOW_SELECT_SHADER)?;
        let ways = [
            (SHADOW_PATH_DEPTH_ONLY, SHADOW_DEPTH_MESH_SHADER, None),
            (
                SHADOW_PATH_MASKED,
                SHADOW_MESH_SHADER,
                Some(SHADOW_FRAGMENT_SHADER),
            ),
        ];
        for (path, mesh_shader, fragment_shader) in ways {
            let pipeline = usize::try_from(path)
                .ok()
                .and_then(|path| self.pipelines.get_mut(path))
                .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
            *pipeline = create_graphics_pipeline(
                &self.gpu,
                &PipelineDescription {
                    shape: Shape::Clusters {
                        task_shader: SHADOW_TASK_SHADER,
                        mesh_shader,
                    },
                    fragment_shader,
                    cull_mode: vk::CullModeFlags::NONE,
                    layout: self.layout,
                    color_formats: &[],
                    blend: Blend::Replace,
                    depth: DepthUse::TestedAndWritten,
                },
            )?;
        }
        Ok(())
    }

    /// What the passes of the shadows of lights share with these.
    pub(crate) fn caster_passes(&self) -> CasterPasses {
        CasterPasses {
            layout: self.layout,
            list_set_layout: self.list_set_layout,
            pipelines: self.pipelines,
            sampler: self.sampler,
        }
    }

    /// Points the set of each frame in flight, in the order of the frames,
    /// to its values and to the shadow maps. No frame that uses them may
    /// still be drawing.
    fn write_sets(&self, clusters: &ClusterPipeline, frame_sets: &[vk::DescriptorSet]) {
        for (set, uniforms) in frame_sets.iter().zip(&self.uniforms) {
            clusters.write_shadows(
                *set,
                uniforms.handle(),
                [self.targets.fine.view(), self.targets.far.view()],
                self.sampler,
            );
        }
    }

    /// Makes the shadow maps of the cascades as wide as `resolutions` says,
    /// once every frame is drawn, and points the sets of the frames in
    /// flight to them. Nothing happens when they already are.
    ///
    /// # Errors
    ///
    /// Fails when the graphics card has no room for the new maps, or when
    /// the driver reports an error.
    pub(crate) fn set_resolutions(
        &mut self,
        resolutions: ShadowResolutions,
        clusters: &ClusterPipeline,
        frame_sets: &[vk::DescriptorSet],
    ) -> Result<(), RenderError> {
        let current = self.targets.resolutions;
        if (resolutions.cascades, resolutions.far) == (current.cascades, current.far) {
            return Ok(());
        }
        // SAFETY: the device is alive; waiting has no other requirement.
        unsafe { self.gpu.device.device_wait_idle()? };
        self.targets = Targets::new(&self.gpu, resolutions)?;
        self.write_sets(clusters, frame_sets);
        self.far.forget();
        Ok(())
    }

    /// Places the cascades of a frame drawn into slot `slot`, writes the
    /// values its passes read them with, makes room in its lists for the
    /// runs that may cast, and says what it draws. The frame of the slot
    /// before must be done drawing.
    pub(crate) fn prepare(
        &mut self,
        slot: usize,
        frame: &ShadowFrame<'_>,
    ) -> Result<ShadowPass, RenderError> {
        let camera = frame.camera;
        let light = ShadowedLight::of(frame.sky, camera.position);
        let basis = LightBasis::towards(light.direction(frame.sky));
        let view = CascadeView {
            position: camera.position,
            forward: camera.forward.normalize_or_zero(),
            vertical_fov: camera.vertical_fov,
            aspect_ratio: frame.aspect_ratio,
        };
        let fine = fine_cascades(
            &view,
            basis,
            frame.settings,
            self.targets.resolutions.cascades,
        );
        let far = self.far.next(
            camera.position,
            basis,
            frame.settings,
            self.targets.resolutions.far,
        );
        let uniforms = shadow_uniforms(
            &fine,
            &far,
            &view,
            frame.settings,
            light,
            frame.level_parity,
        );
        self.uniforms
            .get_mut(slot)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?
            .write(bytemuck::bytes_of(&uniforms))?;
        let lists = self
            .lists
            .get_mut(slot)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        if !lists.layout.holds(frame.run_counts) {
            *lists = ShadowLists::new(&self.gpu, lists.layout.grown(frame.run_counts), lists.set)?;
        }
        Ok(ShadowPass {
            slot,
            far: far.drawing,
        })
    }

    /// Records the drawing of the shadow maps of `pass`: the selection of
    /// the casters of `batches`, the scene first, then their drawing into
    /// each cascade, through `frame_set` and `geometry_set` of the cluster
    /// pipeline; then leaves the maps to be read. `mark` records the
    /// timestamps of the passes. The command buffer must be outside a
    /// rendering scope, after the geometry passes of the frame.
    pub(crate) fn record(
        &self,
        commands: vk::CommandBuffer,
        pass: ShadowPass,
        (frame_set, geometry_set): (vk::DescriptorSet, vk::DescriptorSet),
        batches: &[Option<ShadowBatch>],
        mark: &dyn Fn(Mark),
    ) {
        mark(Mark::ShadowsStart);
        let Some(lists) = self.lists.get(pass.slot) else {
            return;
        };
        self.record_selection(commands, &pass, (frame_set, geometry_set), lists, batches);
        let device = &self.gpu.device;
        let fine_range = layer_range(0..u32::try_from(FINE_CASCADES).unwrap_or(0));
        let far_range = if pass.far.part_count <= 1 {
            // Drawn whole: nothing in either map is kept.
            layer_range(0..FAR_LAYERS)
        } else {
            layer_range(pass.far.layer..pass.far.layer + 1)
        };
        let far_change = if pass.far.starts() {
            SHADOW_MAP_TO_DRAWABLE
        } else {
            SHADOW_MAP_TO_DRAWN_FURTHER
        };
        change_layout(
            device,
            commands,
            self.targets.fine.handle(),
            fine_range,
            SHADOW_MAP_TO_DRAWABLE,
        );
        change_layout(
            device,
            commands,
            self.targets.far.handle(),
            far_range,
            far_change,
        );
        let fine = (0_u32..)
            .zip(self.targets.fine_layers)
            .map(|(cascade, view)| DrawnMap {
                view,
                side: self.targets.resolutions.cascades,
                cascade,
                list_slot: cascade,
                clears: true,
            });
        let far = DrawnMap {
            view: self.targets.far_layer(pass.far.layer),
            side: self.targets.resolutions.far,
            cascade: DRAWN_FAR_CASCADE,
            list_slot: FINE_CASCADE_COUNT,
            clears: pass.far.starts(),
        };
        for map in fine.chain([far]) {
            if map.cascade == DRAWN_FAR_CASCADE {
                mark(Mark::FarCascadeStart);
            }
            self.record_map(commands, &map, (frame_set, geometry_set), lists, batches);
        }
        change_layout(
            device,
            commands,
            self.targets.fine.handle(),
            fine_range,
            SHADOW_MAP_TO_READABLE,
        );
        change_layout(
            device,
            commands,
            self.targets.far.handle(),
            far_range,
            SHADOW_MAP_TO_READABLE,
        );
        mark(Mark::ShadowsEnd);
    }

    /// Records the selection of the casters of `batches` into `lists`, and
    /// the barriers that order it after the geometry passes, which chose
    /// the levels it reads, and before the draw calls that read the lists.
    fn record_selection(
        &self,
        commands: vk::CommandBuffer,
        pass: &ShadowPass,
        (frame_set, geometry_set): (vk::DescriptorSet, vk::DescriptorSet),
        lists: &ShadowLists,
        batches: &[Option<ShadowBatch>],
    ) {
        let device = &self.gpu.device;
        lists.record_reset(device, commands);
        let before = vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE | vk::AccessFlags::SHADER_WRITE)
            .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE);
        let after = vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::SHADER_WRITE)
            .dst_access_mask(vk::AccessFlags::INDIRECT_COMMAND_READ | vk::AccessFlags::SHADER_READ);
        // SAFETY: the command buffer is recording outside a rendering scope,
        // the pipeline and the sets belong to the layout of the passes, the
        // constants match it, and each batch's set names its runs.
        unsafe {
            device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::TRANSFER | vk::PipelineStageFlags::TASK_SHADER_EXT,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &[before],
                &[],
                &[],
            );
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, self.select);
            self.bind_sets(
                commands,
                vk::PipelineBindPoint::COMPUTE,
                (frame_set, geometry_set),
                lists.set,
            );
            for (batch_place, batch) in batches.iter().enumerate() {
                let Some(batch) = batch.filter(|batch| batch.run_count > 0) else {
                    continue;
                };
                let constants =
                    lists
                        .layout
                        .select_constants(batch_place, batch.run_count, &pass.far);
                device.cmd_bind_descriptor_sets(
                    commands,
                    vk::PipelineBindPoint::COMPUTE,
                    self.layout,
                    BATCH_SET,
                    &[batch.set],
                    &[],
                );
                device.cmd_push_constants(
                    commands,
                    self.layout,
                    SHADOW_CONSTANT_STAGES,
                    0,
                    bytemuck::bytes_of(&constants),
                );
                device.cmd_dispatch(
                    commands,
                    batch.run_count.div_ceil(SHADOW_SELECT_GROUP_SIZE),
                    1,
                    1,
                );
            }
            device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::DRAW_INDIRECT | vk::PipelineStageFlags::TASK_SHADER_EXT,
                vk::DependencyFlags::empty(),
                &[after],
                &[],
                &[],
            );
        }
    }

    /// Records the binding of the frame set, the geometry set and the set
    /// of the lists `list_set` at `bind_point`.
    fn bind_sets(
        &self,
        commands: vk::CommandBuffer,
        bind_point: vk::PipelineBindPoint,
        sets: (vk::DescriptorSet, vk::DescriptorSet),
        list_set: vk::DescriptorSet,
    ) {
        self.caster_passes()
            .bind_sets(&self.gpu.device, commands, bind_point, sets, list_set);
    }

    /// Records the drawing of `map`: the casters of each batch listed for
    /// it, depth alone first, then through the fragment shader.
    fn record_map(
        &self,
        commands: vk::CommandBuffer,
        map: &DrawnMap,
        sets: (vk::DescriptorSet, vk::DescriptorSet),
        lists: &ShadowLists,
        batches: &[Option<ShadowBatch>],
    ) {
        let device = &self.gpu.device;
        let call_size = u32::try_from(size_of_val(&EMPTY_CALL)).unwrap_or(0);
        begin_map(device, commands, map.view, map.side, map.clears);
        // SAFETY: the command buffer is recording inside the rendering scope
        // of the map, the pipelines draw into depth alone of its format,
        // every set belongs to the layout of the passes, the constants match
        // it, and every indirect call lies within the buffer of the calls,
        // its groups counted by the selection within what one call may
        // start.
        unsafe {
            for (path, pipeline) in (0..).zip(self.pipelines) {
                device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::GRAPHICS, pipeline);
                self.bind_sets(commands, vk::PipelineBindPoint::GRAPHICS, sets, lists.set);
                let flags = (map.cascade << DRAW_CASCADE_SHIFT)
                    | if path == SHADOW_PATH_DEPTH_ONLY {
                        DRAW_DEPTH_ONLY
                    } else {
                        0
                    };
                for (batch_place, batch) in batches.iter().enumerate() {
                    let Some(batch) = batch.filter(|batch| batch.run_count > 0) else {
                        continue;
                    };
                    device.cmd_bind_descriptor_sets(
                        commands,
                        vk::PipelineBindPoint::GRAPHICS,
                        self.layout,
                        BATCH_SET,
                        &[batch.set],
                        &[],
                    );
                    for (first_run, call) in lists.layout.calls(batch_place, map.list_slot, path) {
                        let constants = DrawConstants {
                            first_run,
                            instance_offset: batch.instance_offset,
                            flags,
                        };
                        device.cmd_push_constants(
                            commands,
                            self.layout,
                            SHADOW_CONSTANT_STAGES,
                            0,
                            bytemuck::bytes_of(&constants),
                        );
                        self.gpu.mesh_shader_loader.cmd_draw_mesh_tasks_indirect(
                            commands,
                            lists.calls.handle(),
                            vk::DeviceSize::from(call * call_size),
                            1,
                            call_size,
                        );
                    }
                }
            }
            device.cmd_end_rendering(commands);
        }
    }
}

impl Drop for ShadowMaps {
    fn drop(&mut self) {
        // SAFETY: every object belongs to this device, destroying null
        // handles is allowed, the sets go with their pool, and the renderer
        // waits for the device to be idle before dropping resources.
        unsafe {
            let device = &self.gpu.device;
            for pipeline in self.pipelines.into_iter().chain([self.select]) {
                device.destroy_pipeline(pipeline, None);
            }
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_descriptor_pool(self.pool, None);
            device.destroy_descriptor_set_layout(self.list_set_layout, None);
            device.destroy_sampler(self.sampler, None);
        }
    }
}

/// The values the passes of a frame seen as `view` read the shadows with:
/// the fine cascades `fine` and the far cascade of `far` of `light`, as
/// `settings` gives them, with the level of detail of each instance from
/// copy `level_parity` of its state.
fn shadow_uniforms(
    fine: &[Cascade; FINE_CASCADES],
    far: &FarFrame,
    view: &CascadeView,
    settings: &ShadowSettings,
    light: ShadowedLight,
    level_parity: u32,
) -> ShadowUniforms {
    let mut uniforms = ShadowUniforms {
        to_light: fine[0].basis.to_light.extend(0.0).to_array(),
        biases: [
            settings.depth_bias,
            settings.normal_bias,
            CASCADE_BLEND_SHARE,
            settings.filter_radius,
        ],
        cascade_ends: settings.cascade_ends,
        camera_forward: view.forward.extend(NEAR_PLANE).to_array(),
        contact: [
            settings.contact_length,
            CONTACT_THICKNESS,
            CONTACT_DEPTH_TOLERANCE,
            0.0,
        ],
        shadowed_light: light.code(),
        level_parity,
        far_layer: far.read_layer,
        small_caster_texels: SMALL_CASTER_TEXELS,
        ..bytemuck::Zeroable::zeroed()
    };
    // The fine cascades, the far one read, then the far one drawn.
    let cascades = fine.iter().chain([&far.read, &far.drawn]);
    let places = uniforms
        .cascade_rows
        .chunks_exact_mut(CASCADE_ROWS)
        .zip(&mut uniforms.cascade_texels);
    for ((rows, texels), cascade) in places.zip(cascades) {
        for (row, value) in rows.iter_mut().zip(cascade.rows(view.position)) {
            *row = value.to_array();
        }
        *texels = [cascade.texel(), 1.0 / cascade.depth_span(), 0.0, 0.0];
    }
    let (fade_start, fade_end) = far_fade(&far.read, settings);
    if let Some(texels) = uniforms.cascade_texels.get_mut(FAR_CASCADE as usize) {
        texels[2] = fade_start;
        texels[3] = fade_end;
    }
    let slices = fine_slice_planes(view, settings, fine);
    for (target, plane) in uniforms
        .slice_planes
        .iter_mut()
        .zip(slices.iter().flatten())
    {
        *target = plane.to_array();
    }
    uniforms
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::{Vec3, Vec4};

    use super::*;
    use crate::atmosphere::AtmosphereLight;
    use crate::cascades::SLICE_PLANES;
    use crate::cascades::far_cascade;
    use crate::interface::{CASCADE_COUNT, SHADOWED_LIGHT_MOON};

    /// Values of the shadows as shipped.
    const SETTINGS: ShadowSettings = ShadowSettings {
        cascade_ends: [4.0, 15.0, 50.0, 150.0],
        far_distance: 1000.0,
        far_interval: 4,
        depth_bias: 1.0,
        normal_bias: 1.5,
        filter_radius: 2.0,
        contact_length: 0.25,
    };

    #[test]
    fn the_shaders_get_the_rows_of_each_cascade_in_order() {
        let settings = SETTINGS;
        let view = CascadeView {
            position: Vec3::new(100.0, -20.0, 2.0),
            forward: Vec3::Y,
            vertical_fov: 1.0,
            aspect_ratio: 1.5,
        };
        let sky = SkyLights {
            sun: AtmosphereLight {
                direction: Vec3::new(0.0, 0.3, -1.0),
                illuminance_lux: 120_000.0,
            },
            moon: AtmosphereLight {
                direction: Vec3::new(0.2, 0.3, 1.0),
                illuminance_lux: 0.26,
            },
        };
        let light = ShadowedLight::of(&sky, view.position);
        assert_eq!(light, ShadowedLight::Moon);
        let basis = LightBasis::towards(light.direction(&sky));
        let resolutions = DEFAULT_SHADOW_RESOLUTIONS;
        let fine = fine_cascades(&view, basis, &settings, resolutions.cascades);
        let far = far_cascade(view.position, basis, &settings, resolutions.far);
        let drawn = far_cascade(view.position + Vec3::X, basis, &settings, resolutions.far);
        let far_frame = FarFrame {
            read: far,
            read_layer: 1,
            drawn,
            drawing: FarDrawing {
                layer: 0,
                part: 2,
                part_count: 4,
            },
        };
        let uniforms = shadow_uniforms(&fine, &far_frame, &view, &settings, light, 1);
        assert_eq!(
            uniforms.cascade_rows.len(),
            CASCADE_ROWS * (DRAWN_FAR_CASCADE as usize + 1)
        );
        let point = view.position + Vec3::new(3.0, 40.0, -1.0);
        let relative = (point - view.position).extend(1.0);
        for (place, cascade) in fine.iter().chain([&far, &drawn]).enumerate() {
            let rows = &uniforms.cascade_rows[place * CASCADE_ROWS..(place + 1) * CASCADE_ROWS];
            let clip = cascade.clip_of(point);
            for (row, expected) in rows.iter().zip(clip.to_array()) {
                assert!((Vec4::from_array(*row).dot(relative) - expected).abs() < 1e-4);
            }
            assert!((uniforms.cascade_texels[place][0] - cascade.texel()).abs() < f32::EPSILON);
        }
        let (fade_start, fade_end) = far_fade(&far, &settings);
        assert_eq!(
            uniforms.cascade_texels[FAR_CASCADE as usize][2..],
            [fade_start, fade_end]
        );
        assert_eq!(uniforms.shadowed_light, SHADOWED_LIGHT_MOON);
        assert_eq!(uniforms.level_parity, 1);
        assert_eq!(uniforms.far_layer, 1);
        assert_eq!(DRAWN_FAR_CASCADE as usize, CASCADE_COUNT as usize);
        let planes = fine_slice_planes(&view, &settings, &fine);
        assert!(
            Vec4::from_array(uniforms.slice_planes[SLICE_PLANES]).abs_diff_eq(planes[1][0], 1e-6)
        );
        assert!(
            uniforms
                .cascade_ends
                .iter()
                .zip(settings.cascade_ends)
                .all(|(given, end)| (given - end).abs() < f32::EPSILON)
        );
    }

    fn layout() -> ListLayout {
        ListLayout {
            capacities: vec![300, 40],
            chunk_runs: 128,
        }
    }

    #[test]
    fn the_lists_of_casters_never_overlap_and_their_calls_cover_them() {
        let layout = layout();
        assert_eq!(layout.chunk_count(), 3);
        let mut entries = vec![0_u32; layout.entry_count() as usize];
        let mut calls = vec![0_u32; layout.call_count() as usize];
        for (batch, capacity) in layout.capacities.iter().enumerate() {
            for slot in 0..=FINE_CASCADE_COUNT {
                for path in 0..SHADOW_PATH_COUNT {
                    let list_calls: Vec<_> = layout.calls(batch, slot, path).collect();
                    // Each call draws up to as many runs as one call may,
                    // from where the one before stops.
                    let first = list_calls[0].0;
                    for (place, (first_run, call)) in (0..).zip(&list_calls) {
                        assert_eq!(*first_run, first + place * layout.chunk_runs);
                        calls[*call as usize] += 1;
                    }
                    assert!(
                        u32::try_from(list_calls.len()).unwrap() * layout.chunk_runs >= *capacity
                    );
                    for entry in first..first + capacity {
                        entries[entry as usize] += 1;
                    }
                    // The selection finds the same list and the same calls.
                    let far = FarDrawing {
                        layer: 0,
                        part: 0,
                        part_count: 1,
                    };
                    let constants = layout.select_constants(batch, 10, &far);
                    let local = ListLayout::local_list(slot, path);
                    assert_eq!(
                        constants.first_entry + local * constants.list_capacity,
                        first
                    );
                    let list = constants.first_list + local;
                    assert_eq!(list * constants.chunk_count, list_calls[0].1);
                }
            }
        }
        assert!(entries.iter().all(|times| *times == 1));
        assert!(calls.iter().all(|times| *times <= 1));
    }

    #[test]
    fn the_lists_grow_to_hold_the_runs_and_keep_what_they_held() {
        let layout = layout();
        assert!(layout.holds(&[300, 40]));
        assert!(layout.holds(&[10]));
        assert!(!layout.holds(&[301, 0]));
        assert!(!layout.holds(&[0, 0, 1]));
        let grown = layout.grown(&[20, 1000]);
        assert_eq!(grown.capacities, vec![300, 1024]);
        assert!(grown.holds(&[300, 1000]));
        let empty = ListLayout {
            capacities: Vec::new(),
            chunk_runs: 128,
        };
        // Nothing to hold still makes buffers of one entry.
        assert_eq!(empty.entry_count(), 1);
        assert_eq!(empty.list_count(), 1);
        assert!(empty.holds(&[]));
    }
}
