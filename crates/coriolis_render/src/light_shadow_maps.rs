//! The shadow maps of point and spot lights on the graphics card: an array
//! of the maps of spots, one layer each, and an array of cubes for point
//! lights, six layers each, both of depths as the cascades of the sun are;
//! the lists of what casts into each view, which the CPU draws up; and the
//! values the passes that light surfaces read them with. Which lights cast,
//! where each map looks from and when a kept map is drawn again are the
//! rules of `light_shadows.rs`.
//!
//! A frame draws, after the shadows of the sun and before the lighting
//! pass, the maps of its moving lights whole, and the shadow of the scenery
//! of each immobile light whose kept map no longer holds it. Then, for each
//! immobile light that something moving may shadow, it copies the kept map
//! into a map of its own and draws what moves over it: the light reads that
//! copy, and its kept map stays free of what moves. The casters are drawn
//! by the passes of the shadows of the sun, with the levels of detail the
//! camera chose: the CPU lists, for each view, every opaque run of each
//! instance whose ball may cast into it, apart for depth alone and through
//! the fragment shader, and the task shader keeps the runs of the level
//! shown. Glass casts nothing; a cut-out casts through its alpha.
//!
//! Each array grows, a few maps at a time, when a frame needs more maps
//! than it holds; it never shrinks, and growing waits for the graphics card
//! and forgets every kept map.

use std::ops::Range;
use std::sync::Arc;

use ash::vk;
use coriolis_core::math::{Mat4, Vec3};

use crate::buffer::Buffer;
use crate::cascades::ShadowResolutions;
use crate::cluster_pipeline::ClusterPipeline;
use crate::depth_pyramid::DEPTH_READ_LAYOUT;
use crate::error::RenderError;
use crate::gpu::{DEPTH_FORMAT, Gpu};
use crate::interface::{
    BATCH_SET, CUBE_FACE_COUNT, DRAW_CASCADE_SHIFT, DRAW_DEPTH_ONLY, DRAW_LIGHT_VIEW,
    DrawConstants, INSTANCE_FADES, LIGHT_SHADOW_IS_POINT, LightShadowRecord, LightViewRecord,
    MATERIAL_CUTOUT, MAX_LIGHT_VIEWS, NO_LIGHT_SHADOW, SHADOW_ARGS_BINDING, SHADOW_COUNTS_BINDING,
    SHADOW_LISTS_BINDING, SHADOW_PATH_DEPTH_ONLY, SHADOW_PATH_MASKED,
};
use crate::light_shadows::{
    KeptMap, LIGHT_SHADOW_NEAR, LightShadowFigures, LightShadowSettings, LightView,
    MAX_SHADOWED_LIGHTS, MapClaim, MapPool, ShadowCandidate, ShadowMapKind, light_views,
    reserve_shadows, texel_slope,
};
use crate::lights::{LightShadow, SeenLight};
use crate::material::MaterialTable;
use crate::projection::pixels_as_f32;
use crate::scene::Batch;
use crate::shadow::{
    CasterPasses, DEPTH_ACCESS, SHADOW_CONSTANT_STAGES, SHADOW_MAP_TO_DRAWABLE,
    SHADOW_MAP_TO_READABLE, SHADOW_PATHS, ShadowBatch, begin_map, layer_range, layer_view,
};
use crate::texture::{
    DEPTH_STAGES, GpuImage, ImageDescription, ImageKind, LayoutChange, change_layout,
};

/// Number of batches of casters a frame draws: the scene, then what moves.
pub(crate) const CASTER_BATCHES: usize = 2;

/// Place of the way of depth alone among the ways a caster is drawn.
const DEPTH_WAY: usize = SHADOW_PATH_DEPTH_ONLY as usize;

/// Place of the way through the fragment shader.
const MASKED_WAY: usize = SHADOW_PATH_MASKED as usize;

/// Number of kinds of shadow maps of lights, each in an array of its own.
const MAP_KINDS: usize = ShadowMapKind::ALL.len();

/// Number of maps an array grows by at once, at least.
const MAP_GROWTH: usize = 4;

/// Number of maps of each array before any light needs one: what the
/// passes that light surfaces read when no light casts.
const FIRST_MAPS: usize = 1;

/// Number of runs the lists of a frame in flight hold at first; they grow
/// to what a frame needs.
const FIRST_LIST_RUNS: usize = 4096;

/// Number of storage buffers of a set of lists: the lists, then the counts
/// and the indirect calls the selection of the sun's shadows fills, which
/// the passes of lights do not read and point at the lists.
const LIST_SET_BUFFERS: u32 = 3;

/// A map of the scenery about to be copied into the map of a frame.
const KEPT_MAP_TO_COPY_SOURCE: LayoutChange = LayoutChange {
    old_layout: DEPTH_READ_LAYOUT,
    new_layout: vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
    source_access: vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
    destination_access: vk::AccessFlags::TRANSFER_READ,
    source_stage: vk::PipelineStageFlags::from_raw(
        DEPTH_STAGES.as_raw() | vk::PipelineStageFlags::FRAGMENT_SHADER.as_raw(),
    ),
    destination_stage: vk::PipelineStageFlags::TRANSFER,
};

/// A map of the scenery copied, read again by the passes that light.
const KEPT_MAP_COPIED: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
    new_layout: DEPTH_READ_LAYOUT,
    source_access: vk::AccessFlags::empty(),
    destination_access: vk::AccessFlags::SHADER_READ,
    source_stage: vk::PipelineStageFlags::TRANSFER,
    destination_stage: vk::PipelineStageFlags::FRAGMENT_SHADER,
};

/// The map of a frame, whose previous picture is discarded once the frames
/// before are done reading it, about to receive the copy of the scenery.
const FRAME_MAP_TO_COPY_DESTINATION: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: vk::ImageLayout::TRANSFER_DST_OPTIMAL,
    source_access: vk::AccessFlags::empty(),
    destination_access: vk::AccessFlags::TRANSFER_WRITE,
    source_stage: vk::PipelineStageFlags::FRAGMENT_SHADER,
    destination_stage: vk::PipelineStageFlags::TRANSFER,
};

/// The map of a frame that holds the copy of the scenery, about to have
/// what moves drawn over it.
const FRAME_MAP_COPIED: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::TRANSFER_DST_OPTIMAL,
    new_layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
    source_access: vk::AccessFlags::TRANSFER_WRITE,
    destination_access: DEPTH_ACCESS,
    source_stage: vk::PipelineStageFlags::TRANSFER,
    destination_stage: DEPTH_STAGES,
};

/// The maps of a new array, which hold nothing yet, made readable all at
/// once: the passes that light read the whole array.
const NEW_MAPS_TO_READABLE: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: DEPTH_READ_LAYOUT,
    source_access: vk::AccessFlags::empty(),
    destination_access: vk::AccessFlags::SHADER_READ,
    source_stage: vk::PipelineStageFlags::TOP_OF_PIPE,
    destination_stage: vk::PipelineStageFlags::FRAGMENT_SHADER,
};

/// What one opaque instance of a batch may cast.
#[derive(Debug, Clone, PartialEq)]
struct Caster {
    /// Its place in its batch.
    instance: u32,
    /// The centre of a ball that holds it, in the world.
    centre: Vec3,
    /// The radius of that ball, in metres.
    radius: f32,
    /// Its opaque runs among those of the batch: every cluster of every
    /// level.
    runs: Range<u32>,
    /// Whether its runs are listed for the way of depth alone, then for the
    /// way through the fragment shader: the first unless it is cut out, the
    /// second when it is cut out or may fade between two levels.
    ways: [bool; SHADOW_PATHS],
}

/// What the opaque instances of a batch may cast into the shadow maps of
/// lights.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Casters {
    casters: Vec<Caster>,
}

/// The runs of each batch and way listed for one view: for the scene then
/// what moves, depth alone then through the fragment shader, a range of
/// the words of the lists of the frame.
type ViewLists = [[Range<u32>; SHADOW_PATHS]; CASTER_BATCHES];

impl Casters {
    /// What the opaque instances of `batch`, whose materials are in
    /// `materials`, may cast.
    pub(crate) fn of(batch: &Batch, materials: &MaterialTable) -> Self {
        let opaque_runs = usize::try_from(batch.opaque_run_count).unwrap_or(usize::MAX);
        let mut casters: Vec<Caster> = Vec::new();
        for (place, run) in (0_u32..).zip(batch.runs.iter().take(opaque_runs)) {
            if let Some(last) = casters
                .last_mut()
                .filter(|last| last.instance == run.instance)
            {
                last.runs.end = place + 1;
                continue;
            }
            let Some(instance) = usize::try_from(run.instance)
                .ok()
                .and_then(|place| batch.instances.get(place))
            else {
                continue;
            };
            let [x, y, z, w] = instance.bounds;
            let axis = |axis: [f32; 4]| Vec3::new(axis[0], axis[1], axis[2]);
            let origin = axis(instance.translation_scale);
            let centre = origin
                + axis(instance.world_x_axis) * x
                + axis(instance.world_y_axis) * y
                + axis(instance.world_z_axis) * z;
            let is_cut_out = materials
                .record(instance.material)
                .is_some_and(|material| material.flags & MATERIAL_CUTOUT != 0);
            let may_fade = instance.flags & INSTANCE_FADES != 0 && instance.level_count > 1;
            let mut ways = [false; SHADOW_PATHS];
            ways[DEPTH_WAY] = !is_cut_out;
            ways[MASKED_WAY] = is_cut_out || may_fade;
            casters.push(Caster {
                instance: run.instance,
                centre,
                radius: w * instance.translation_scale[3],
                runs: place..place + 1,
                ways,
            });
        }
        Self { casters }
    }

    /// The casters whose ball touches that of a light at `position` that
    /// reaches `radius` metres.
    fn near(&self, position: Vec3, radius: f32) -> Vec<&Caster> {
        self.casters
            .iter()
            .filter(|caster| caster.centre.distance(position) < caster.radius + radius)
            .collect()
    }
}

/// Appends to `words` the runs of those of `casters` that `view` of a light
/// at `position` may see, those drawn depth alone first, and says where
/// each way's lie.
fn list_view(
    casters: &[&Caster],
    view: &LightView,
    position: Vec3,
    words: &mut Vec<u32>,
) -> [Range<u32>; SHADOW_PATHS] {
    let seen: Vec<&&Caster> = casters
        .iter()
        .filter(|caster| view.sees(caster.centre - position, caster.radius))
        .collect();
    [DEPTH_WAY, MASKED_WAY].map(|way| {
        let start = word_place(words.len());
        for caster in seen.iter().filter(|caster| caster.ways[way]) {
            words.extend(caster.runs.clone());
        }
        start..word_place(words.len())
    })
}

/// The place of a word of the lists of a frame, which never holds more
/// runs than 32 bits count.
fn word_place(place: usize) -> u32 {
    u32::try_from(place).unwrap_or(u32::MAX)
}

/// The images of the shadow maps of one kind of light.
struct MapArray {
    gpu: Arc<Gpu>,
    kind: ShadowMapKind,
    /// Texels along each side of each map, or of each face of a cube.
    resolution: u32,
    /// Number of maps it holds.
    capacity: usize,
    image: GpuImage,
    /// A view of each layer, to draw into.
    layers: Vec<vk::ImageView>,
    /// Which light holds each map, and what it keeps.
    pool: MapPool,
    /// Whether its layers have never been made readable.
    is_new: bool,
}

impl MapArray {
    /// An array of `capacity` maps of `kind`, `resolution` texels wide.
    fn new(
        gpu: &Arc<Gpu>,
        kind: ShadowMapKind,
        resolution: u32,
        capacity: usize,
    ) -> Result<Self, RenderError> {
        let maps = u32::try_from(capacity).map_err(|_| RenderError::ResourceTooLarge)?;
        let (name, image_kind) = match kind {
            ShadowMapKind::Spot => ("spot light shadow maps", ImageKind::Layers(maps)),
            ShadowMapKind::Point => ("point light shadow maps", ImageKind::Cubes(maps)),
        };
        let image = GpuImage::new(
            gpu,
            &ImageDescription {
                name,
                format: DEPTH_FORMAT,
                extent: vk::Extent2D {
                    width: resolution,
                    height: resolution,
                },
                mip_levels: 1,
                usage: vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
                    | vk::ImageUsageFlags::SAMPLED
                    | vk::ImageUsageFlags::TRANSFER_SRC
                    | vk::ImageUsageFlags::TRANSFER_DST,
                aspect: vk::ImageAspectFlags::DEPTH,
                kind: image_kind,
            },
        )?;
        let mut array = Self {
            gpu: Arc::clone(gpu),
            kind,
            resolution,
            capacity,
            image,
            layers: Vec::new(),
            pool: MapPool::new(capacity),
            is_new: true,
        };
        for layer in 0..maps * layers_per_map(kind) {
            let view = layer_view(gpu, array.image.handle(), DEPTH_FORMAT, layer)?;
            array.layers.push(view);
        }
        Ok(array)
    }

    /// Makes the array hold `capacity` maps, `resolution` texels wide, of
    /// which none holds anything. The graphics card must be done with it.
    fn rebuild(&mut self, resolution: u32, capacity: usize) -> Result<(), RenderError> {
        let mut pool = std::mem::take(&mut self.pool);
        *self = Self::new(&self.gpu, self.kind, resolution, capacity)?;
        pool.renew(capacity);
        self.pool = pool;
        Ok(())
    }

    /// The layers of map `map`.
    fn map_layers(&self, map: usize) -> Range<u32> {
        let per_map = layers_per_map(self.kind);
        let first = u32::try_from(map).unwrap_or(0) * per_map;
        first..first + per_map
    }
}

impl Drop for MapArray {
    fn drop(&mut self) {
        // SAFETY: the views belong to this device and the renderer waits for
        // the device to be idle before dropping or replacing resources.
        unsafe {
            for view in self.layers.drain(..) {
                self.gpu.device.destroy_image_view(view, None);
            }
        }
    }
}

/// Number of layers of one map of `kind`.
fn layers_per_map(kind: ShadowMapKind) -> u32 {
    match kind {
        ShadowMapKind::Spot => 1,
        ShadowMapKind::Point => CUBE_FACE_COUNT,
    }
}

/// One view of a map a frame draws, and what it draws into it.
#[derive(Debug, Clone)]
struct ViewDraw {
    /// Its place among the views of the frame.
    view: u32,
    lists: ViewLists,
}

/// A map a frame draws: the views of a light into it, after clearing it
/// when it `clears`, over the copy of map `copied` of its array otherwise.
#[derive(Debug, Clone)]
struct MapDraw {
    kind: ShadowMapKind,
    map: usize,
    copied: Option<usize>,
    views: Vec<ViewDraw>,
}

/// What the shadows of the lights of a frame are drawn into, as it is
/// planned light after light.
#[derive(Debug, Default)]
struct FrameDraws {
    /// The lists of runs of every view.
    words: Vec<u32>,
    /// The views of the shadow maps.
    views: Vec<LightViewRecord>,
    /// The shadows of the lights that cast one.
    shadows: Vec<LightShadowRecord>,
    /// The maps drawn from cleared.
    cleared: Vec<MapDraw>,
    /// The maps drawn over the copy of another.
    composed: Vec<MapDraw>,
}

/// What a frame in flight draws of the shadows of lights.
#[derive(Debug, Clone, Default)]
struct LightShadowPass {
    /// Whether each array, spots then point lights, is new: its layers are
    /// made readable first.
    new_arrays: [bool; MAP_KINDS],
    /// The maps drawn from cleared, then those drawn over the copy of
    /// another.
    draws: Vec<MapDraw>,
}

/// The buffers of a frame in flight.
struct SlotBuffers {
    /// The set of the lists, which points at `lists`.
    list_set: vk::DescriptorSet,
    /// The runs listed for each view of the frame.
    lists: Buffer,
    /// Number of runs `lists` holds.
    list_capacity: usize,
    /// The shadow of each light that casts one.
    shadows: Buffer,
    /// Each view of the shadow maps of lights.
    views: Buffer,
    /// What the frame draws.
    pass: LightShadowPass,
}

/// What the shadows of the lights of a frame are drawn from.
pub(crate) struct LightShadowFrame<'a> {
    /// The lights in view, nearest first.
    pub(crate) seen: &'a [SeenLight],
    /// How many cast a shadow, and how shadows are read.
    pub(crate) settings: &'a LightShadowSettings,
    /// Where the camera is.
    pub(crate) camera: Vec3,
    /// What the moving instances of the frame may cast.
    pub(crate) moving: &'a Casters,
}

/// The shadow maps of point and spot lights, and the passes that draw them.
pub(crate) struct LightShadowMaps {
    gpu: Arc<Gpu>,
    passes: CasterPasses,
    pool: vk::DescriptorPool,
    slots: Vec<SlotBuffers>,
    spot: MapArray,
    point: MapArray,
    /// What the scene may cast.
    scene: Casters,
    /// Counts the changes of what the scene casts: what a kept map was
    /// drawn from.
    scenery: u64,
}

impl LightShadowMaps {
    /// Builds the shadow maps of lights at the resolutions of the shadows of
    /// `resolutions`, drawn by `passes` through the sets of `clusters`, and
    /// points the set of each frame in flight, `frame_sets` in the order of
    /// the frames, to them and to values of its own.
    pub(crate) fn new(
        gpu: &Arc<Gpu>,
        passes: CasterPasses,
        clusters: &ClusterPipeline,
        frame_sets: &[vk::DescriptorSet],
        resolutions: ShadowResolutions,
    ) -> Result<Self, RenderError> {
        let set_count =
            u32::try_from(frame_sets.len()).map_err(|_| RenderError::ResourceTooLarge)?;
        let pool_sizes = [vk::DescriptorPoolSize::default()
            .ty(vk::DescriptorType::STORAGE_BUFFER)
            .descriptor_count(set_count * LIST_SET_BUFFERS)];
        let pool_info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(set_count)
            .pool_sizes(&pool_sizes);
        let mut maps = Self {
            gpu: Arc::clone(gpu),
            passes,
            pool: vk::DescriptorPool::null(),
            slots: Vec::with_capacity(frame_sets.len()),
            spot: MapArray::new(gpu, ShadowMapKind::Spot, resolutions.spot, FIRST_MAPS)?,
            point: MapArray::new(gpu, ShadowMapKind::Point, resolutions.point, FIRST_MAPS)?,
            scene: Casters::default(),
            scenery: 0,
        };
        // SAFETY: the device is alive and `pool_info` is fully initialised;
        // the pool is stored at once, so that a later failure still
        // destroys it on drop.
        maps.pool = unsafe { gpu.device.create_descriptor_pool(&pool_info, None)? };
        let layouts = vec![passes.list_set_layout; frame_sets.len()];
        let allocate_info = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(maps.pool)
            .set_layouts(&layouts);
        // SAFETY: the pool was made for this many sets of this layout.
        let list_sets = unsafe { gpu.device.allocate_descriptor_sets(&allocate_info)? };
        for list_set in list_sets {
            let slot = SlotBuffers {
                list_set,
                lists: list_buffer(gpu, FIRST_LIST_RUNS)?,
                list_capacity: FIRST_LIST_RUNS,
                shadows: Buffer::cpu_writable(
                    gpu,
                    "light shadows",
                    size_of::<LightShadowRecord>() * MAX_SHADOWED_LIGHTS,
                    vk::BufferUsageFlags::STORAGE_BUFFER,
                )?,
                views: Buffer::cpu_writable(
                    gpu,
                    "light shadow views",
                    size_of::<LightViewRecord>() * MAX_LIGHT_VIEWS as usize,
                    vk::BufferUsageFlags::STORAGE_BUFFER,
                )?,
                pass: LightShadowPass::default(),
            };
            maps.write_list_set(&slot);
            maps.slots.push(slot);
        }
        maps.write_sets(clusters, frame_sets);
        Ok(maps)
    }

    /// Points the set of lists of `slot` at its lists.
    fn write_list_set(&self, slot: &SlotBuffers) {
        let info = [vk::DescriptorBufferInfo::default()
            .buffer(slot.lists.handle())
            .range(vk::WHOLE_SIZE)];
        let writes = [
            SHADOW_LISTS_BINDING,
            SHADOW_COUNTS_BINDING,
            SHADOW_ARGS_BINDING,
        ]
        .map(|binding| {
            vk::WriteDescriptorSet::default()
                .dst_set(slot.list_set)
                .dst_binding(binding)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&info)
        });
        // SAFETY: the set and the buffer belong to this device, and no frame
        // that uses the set is still drawing.
        unsafe { self.gpu.device.update_descriptor_sets(&writes, &[]) };
    }

    /// Points the set of each frame in flight, in the order of the frames,
    /// to its values and to the shadow maps. No frame that uses them may
    /// still be drawing.
    fn write_sets(&self, clusters: &ClusterPipeline, frame_sets: &[vk::DescriptorSet]) {
        for (set, slot) in frame_sets.iter().zip(&self.slots) {
            clusters.write_light_shadows(
                *set,
                (slot.shadows.handle(), slot.views.handle()),
                [self.spot.image.view(), self.point.image.view()],
                self.passes.sampler,
            );
        }
    }

    /// Notes what the scene casts, `casters`: every kept map is drawn
    /// again.
    pub(crate) fn set_scene(&mut self, casters: Casters) {
        self.scene = casters;
        self.scenery += 1;
    }

    /// Makes the maps of spots and point lights as wide as `resolutions`
    /// says, once every frame is drawn, and points the sets of the frames
    /// in flight to them. Nothing happens when they already are.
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
        if (self.spot.resolution, self.point.resolution) == (resolutions.spot, resolutions.point) {
            return Ok(());
        }
        // SAFETY: the device is alive; waiting has no other requirement.
        unsafe { self.gpu.device.device_wait_idle()? };
        self.spot.rebuild(resolutions.spot, self.spot.capacity)?;
        self.point.rebuild(resolutions.point, self.point.capacity)?;
        self.write_sets(clusters, frame_sets);
        Ok(())
    }

    /// Chooses which lights of a frame drawn into slot `slot` cast a
    /// shadow, gives each its map, lists what is drawn into each, and
    /// writes the values its passes read them with. Says, for each light
    /// `frame` sees in its order, the place of its shadow, or
    /// `NO_LIGHT_SHADOW`, with the figures of the frame's shadows. The
    /// frame of the slot before must be done drawing; the arrays may grow,
    /// which waits for every frame and points the sets of `frame_sets` to
    /// them.
    ///
    /// # Errors
    ///
    /// Fails when the graphics card has no room for more maps or lists, or
    /// when the driver reports an error.
    pub(crate) fn prepare(
        &mut self,
        slot: usize,
        frame: &LightShadowFrame<'_>,
        clusters: &ClusterPipeline,
        frame_sets: &[vk::DescriptorSet],
    ) -> Result<(Vec<u32>, LightShadowFigures), RenderError> {
        let candidates: Vec<ShadowCandidate> = frame
            .seen
            .iter()
            .map(|seen| ShadowCandidate {
                shadow: seen.light.shadow,
                distance_squared: seen.distance_squared,
            })
            .collect();
        let chosen_places = reserve_shadows(&candidates, frame.settings);
        let chosen: Vec<&SeenLight> = chosen_places
            .iter()
            .filter_map(|place| frame.seen.get(*place))
            .collect();
        let mut figures = shadow_figures(frame.seen, &chosen);
        // An immobile light that something moving may shadow reads a copy
        // of its kept map with what moves drawn over it.
        let moving_near: Vec<Vec<&Caster>> = chosen
            .iter()
            .map(|seen| {
                frame
                    .moving
                    .near(seen.light.position, seen.light.attenuation_radius)
            })
            .collect();
        let composes: Vec<bool> = chosen
            .iter()
            .zip(&moving_near)
            .map(|(seen, near)| !seen.moves && !near.is_empty())
            .collect();
        let (claims, mut spares, new_arrays) =
            self.claim_maps(&chosen, &composes, clusters, frame_sets)?;
        let mut draws = FrameDraws::default();
        let mut places = vec![NO_LIGHT_SHADOW; frame.seen.len()];
        for (place, (claim, seen_place)) in claims.iter().zip(&chosen_places).enumerate() {
            let seen = chosen[place];
            let spare = composes[place]
                .then(|| spares[ShadowMapKind::of(seen.light.shape).place()].pop())
                .flatten();
            let shadow = self.plan_light(
                seen,
                *claim,
                (&moving_near[place], spare),
                frame.camera,
                &mut draws,
                &mut figures,
            );
            if let Some(entry) = places.get_mut(*seen_place) {
                *entry = shadow;
            }
        }
        self.write_slot(slot, &draws.words, &draws.views, &draws.shadows)?;
        draws.cleared.extend(draws.composed);
        self.slot_mut(slot)?.pass = LightShadowPass {
            new_arrays,
            draws: draws.cleared,
        };
        Ok((places, figures))
    }

    /// Gives each light of `chosen` a map of its kind, and those that
    /// `compose` a map of the frame besides, growing an array that holds
    /// too few, and says, with the map of each light in their order and the
    /// spare maps of each array, spots first, whether each array is new.
    #[expect(
        clippy::type_complexity,
        reason = "the three outcomes of giving out the maps, used at once"
    )]
    fn claim_maps(
        &mut self,
        chosen: &[&SeenLight],
        composes: &[bool],
        clusters: &ClusterPipeline,
        frame_sets: &[vk::DescriptorSet],
    ) -> Result<(Vec<MapClaim>, [Vec<usize>; MAP_KINDS], [bool; MAP_KINDS]), RenderError> {
        let mut claims = vec![MapClaim { map: 0, kept: None }; chosen.len()];
        let mut spares: [Vec<usize>; MAP_KINDS] = std::array::from_fn(|_| Vec::new());
        let mut new_arrays = [false; MAP_KINDS];
        for kind in ShadowMapKind::ALL {
            let array_place = kind.place();
            let of_kind: Vec<usize> = (0..chosen.len())
                .filter(|place| ShadowMapKind::of(chosen[*place].light.shape) == kind)
                .collect();
            let holders: Vec<_> = of_kind
                .iter()
                .map(|place| chosen[*place].light.key)
                .collect();
            let spare_count = of_kind.iter().filter(|place| composes[**place]).count();
            let array = self.array_mut(kind);
            let mut assignment = array.pool.assign(&holders, spare_count);
            if array.pool.len() > array.capacity {
                let capacity = array.pool.len().next_multiple_of(MAP_GROWTH);
                // SAFETY: the device is alive; waiting has no other
                // requirement.
                unsafe { self.gpu.device.device_wait_idle()? };
                let array = self.array_mut(kind);
                array.rebuild(array.resolution, capacity)?;
                for claim in &mut assignment.claims {
                    claim.kept = None;
                }
                self.write_sets(clusters, frame_sets);
            }
            new_arrays[array_place] = std::mem::take(&mut self.array_mut(kind).is_new);
            for (place, claim) in of_kind.into_iter().zip(assignment.claims) {
                claims[place] = claim;
            }
            spares[array_place] = assignment.spares;
        }
        Ok((claims, spares, new_arrays))
    }

    /// Plans the shadow of `seen`, which took the map of `claim`, into
    /// `draws`: its views, what is drawn into its map, and when it is
    /// immobile and `spare` is given, what moves drawn over a copy of its
    /// map in that map, from what `moving_near` may cast. Says the place of
    /// its shadow among those of the frame.
    fn plan_light(
        &mut self,
        seen: &SeenLight,
        claim: MapClaim,
        (moving_near, spare): (&[&Caster], Option<usize>),
        camera: Vec3,
        draws: &mut FrameDraws,
        figures: &mut LightShadowFigures,
    ) -> u32 {
        let light = &seen.light;
        let kind = ShadowMapKind::of(light.shape);
        let light_views = light_views(light);
        let first_view = word_place(draws.views.len());
        draws.views.extend(
            light_views
                .iter()
                .map(|view| view.record(camera - light.position)),
        );
        let scene_near = self.scene.near(light.position, light.attenuation_radius);
        let array = match kind {
            ShadowMapKind::Spot => &mut self.spot,
            ShadowMapKind::Point => &mut self.point,
        };
        let list = |casters: &[&Caster], words: &mut Vec<u32>| {
            light_views
                .iter()
                .map(|view| list_view(casters, view, light.position, words))
                .collect::<Vec<_>>()
        };
        let map_draw = |map, copied, scene: Vec<_>, moving: Vec<_>| MapDraw {
            kind,
            map,
            copied,
            views: (first_view..)
                .zip(scene.into_iter().zip(moving))
                .map(|(view, (scene, moving))| ViewDraw {
                    view,
                    lists: [scene, moving],
                })
                .collect(),
        };
        let nothing = || vec![[0..0, 0..0]; light_views.len()];
        let mut read_map = claim.map;
        if seen.moves {
            let scene = list(&scene_near, &mut draws.words);
            let moving = list(moving_near, &mut draws.words);
            draws.cleared.push(map_draw(claim.map, None, scene, moving));
        } else {
            let now = KeptMap::of(light, self.scenery, array.resolution, camera);
            if claim.kept.is_some_and(|kept| kept.holds(&now)) {
                figures.kept_reused += 1;
            } else {
                figures.kept_redrawn += 1;
                array.pool.keep(claim.map, now);
                let scene = list(&scene_near, &mut draws.words);
                draws
                    .cleared
                    .push(map_draw(claim.map, None, scene, nothing()));
            }
            if let Some(spare) = spare {
                let moving = list(moving_near, &mut draws.words);
                draws
                    .composed
                    .push(map_draw(spare, Some(claim.map), nothing(), moving));
                read_map = spare;
            }
        }
        draws.shadows.push(shadow_record(
            light,
            light_views.first(),
            camera,
            array.resolution,
            read_map,
        ));
        word_place(draws.shadows.len() - 1)
    }

    /// The array of the maps of `kind`.
    fn array_mut(&mut self, kind: ShadowMapKind) -> &mut MapArray {
        match kind {
            ShadowMapKind::Spot => &mut self.spot,
            ShadowMapKind::Point => &mut self.point,
        }
    }

    /// The array of the maps of `kind`.
    fn array(&self, kind: ShadowMapKind) -> &MapArray {
        match kind {
            ShadowMapKind::Spot => &self.spot,
            ShadowMapKind::Point => &self.point,
        }
    }

    /// The buffers of frame slot `slot`.
    fn slot_mut(&mut self, slot: usize) -> Result<&mut SlotBuffers, RenderError> {
        self.slots
            .get_mut(slot)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))
    }

    /// Writes the lists, the views and the shadows of the frame of `slot`,
    /// the lists grown when they do not fit.
    fn write_slot(
        &mut self,
        slot: usize,
        words: &[u32],
        views: &[LightViewRecord],
        shadows: &[LightShadowRecord],
    ) -> Result<(), RenderError> {
        let gpu = Arc::clone(&self.gpu);
        let buffers = self.slot_mut(slot)?;
        let grows = words.len() > buffers.list_capacity;
        if grows {
            buffers.list_capacity = words.len().next_power_of_two();
            buffers.lists = list_buffer(&gpu, buffers.list_capacity)?;
        }
        buffers.lists.write(bytemuck::cast_slice(words))?;
        buffers.views.write(bytemuck::cast_slice(views))?;
        buffers.shadows.write(bytemuck::cast_slice(shadows))?;
        if grows {
            let buffers = self
                .slots
                .get(slot)
                .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
            self.write_list_set(buffers);
        }
        Ok(())
    }

    /// Records the drawing of the shadow maps of lights of the frame of
    /// `slot`, outside a rendering scope, after the shadows of the sun:
    /// the casters of `batches`, the scene then what moves, through the
    /// frame set and the geometry set `sets`.
    pub(crate) fn record(
        &self,
        commands: vk::CommandBuffer,
        slot: usize,
        sets: (vk::DescriptorSet, vk::DescriptorSet),
        batches: &[Option<ShadowBatch>; CASTER_BATCHES],
    ) {
        let Some(buffers) = self.slots.get(slot) else {
            return;
        };
        let device = &self.gpu.device;
        let pass = &buffers.pass;
        for (kind, is_new) in ShadowMapKind::ALL.into_iter().zip(pass.new_arrays) {
            let array = self.array(kind);
            if is_new {
                let layers = u32::try_from(array.layers.len()).unwrap_or(0);
                change_layout(
                    device,
                    commands,
                    array.image.handle(),
                    layer_range(0..layers),
                    NEW_MAPS_TO_READABLE,
                );
            }
        }
        for draw in &pass.draws {
            let array = self.array(draw.kind);
            let image = array.image.handle();
            let layers = array.map_layers(draw.map);
            if let Some(kept) = draw.copied {
                self.record_copy(commands, array, kept, draw.map);
            } else {
                change_layout(
                    device,
                    commands,
                    image,
                    layer_range(layers.clone()),
                    SHADOW_MAP_TO_DRAWABLE,
                );
            }
            for (layer, view) in layers.clone().zip(&draw.views) {
                let Some(target) = usize::try_from(layer)
                    .ok()
                    .and_then(|layer| array.layers.get(layer))
                else {
                    continue;
                };
                begin_map(
                    device,
                    commands,
                    *target,
                    array.resolution,
                    draw.copied.is_none(),
                );
                self.record_view(commands, view, sets, buffers.list_set, batches);
                // SAFETY: the rendering scope was begun just above.
                unsafe { device.cmd_end_rendering(commands) };
            }
            change_layout(
                device,
                commands,
                image,
                layer_range(layers),
                SHADOW_MAP_TO_READABLE,
            );
        }
    }

    /// Records the copy of map `kept` of `array` into its map `map`, which
    /// is then ready to be drawn over.
    fn record_copy(&self, commands: vk::CommandBuffer, array: &MapArray, kept: usize, map: usize) {
        let device = &self.gpu.device;
        let image = array.image.handle();
        let (from, to) = (array.map_layers(kept), array.map_layers(map));
        change_layout(
            device,
            commands,
            image,
            layer_range(from.clone()),
            KEPT_MAP_TO_COPY_SOURCE,
        );
        change_layout(
            device,
            commands,
            image,
            layer_range(to.clone()),
            FRAME_MAP_TO_COPY_DESTINATION,
        );
        let layers = |layers: Range<u32>| {
            vk::ImageSubresourceLayers::default()
                .aspect_mask(vk::ImageAspectFlags::DEPTH)
                .mip_level(0)
                .base_array_layer(layers.start)
                .layer_count(layers.end - layers.start)
        };
        let region = vk::ImageCopy::default()
            .src_subresource(layers(from.clone()))
            .dst_subresource(layers(to.clone()))
            .extent(vk::Extent3D {
                width: array.resolution,
                height: array.resolution,
                depth: 1,
            });
        // SAFETY: the command buffer is recording outside a rendering scope,
        // both ranges are layers of the image, apart from each other, in
        // the layouts given, and the image allows copies both ways.
        unsafe {
            device.cmd_copy_image(
                commands,
                image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[region],
            );
        }
        change_layout(device, commands, image, layer_range(from), KEPT_MAP_COPIED);
        change_layout(device, commands, image, layer_range(to), FRAME_MAP_COPIED);
    }

    /// Records the draw calls of one view, inside the rendering scope of
    /// its map: depth alone first, then through the fragment shader.
    fn record_view(
        &self,
        commands: vk::CommandBuffer,
        view: &ViewDraw,
        sets: (vk::DescriptorSet, vk::DescriptorSet),
        list_set: vk::DescriptorSet,
        batches: &[Option<ShadowBatch>; CASTER_BATCHES],
    ) {
        let device = &self.gpu.device;
        let max_groups = self.gpu.max_task_groups.max(1);
        for (path, pipeline) in (0..).zip(self.passes.pipelines) {
            let way = usize::try_from(path).unwrap_or(DEPTH_WAY);
            let flags = DRAW_LIGHT_VIEW
                | (view.view << DRAW_CASCADE_SHIFT)
                | if path == SHADOW_PATH_DEPTH_ONLY {
                    DRAW_DEPTH_ONLY
                } else {
                    0
                };
            let calls: Vec<(&ShadowBatch, Range<u32>)> = batches
                .iter()
                .zip(&view.lists)
                .filter_map(|(batch, lists)| Some((batch.as_ref()?, lists[way].clone())))
                .filter(|(_, runs)| !runs.is_empty())
                .collect();
            if calls.is_empty() {
                continue;
            }
            // SAFETY: the command buffer is recording inside a rendering
            // scope of a depth map of the format the pipelines draw into,
            // every set belongs to the layout of the passes, the constants
            // match it, and every call starts no more groups than one may,
            // each reading a word of the lists the frame wrote.
            unsafe {
                device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::GRAPHICS, pipeline);
                self.passes.bind_sets(
                    device,
                    commands,
                    vk::PipelineBindPoint::GRAPHICS,
                    sets,
                    list_set,
                );
                for (batch, runs) in calls {
                    device.cmd_bind_descriptor_sets(
                        commands,
                        vk::PipelineBindPoint::GRAPHICS,
                        self.passes.layout,
                        BATCH_SET,
                        &[batch.set],
                        &[],
                    );
                    for first_run in runs
                        .clone()
                        .step_by(usize::try_from(max_groups).unwrap_or(1))
                    {
                        let constants = DrawConstants {
                            first_run,
                            instance_offset: batch.instance_offset,
                            flags,
                        };
                        device.cmd_push_constants(
                            commands,
                            self.passes.layout,
                            SHADOW_CONSTANT_STAGES,
                            0,
                            bytemuck::bytes_of(&constants),
                        );
                        self.gpu.mesh_shader_loader.cmd_draw_mesh_tasks(
                            commands,
                            (runs.end - first_run).min(max_groups),
                            1,
                            1,
                        );
                    }
                }
            }
        }
    }
}

impl Drop for LightShadowMaps {
    fn drop(&mut self) {
        // SAFETY: the pool belongs to this device, its sets go with it, and
        // the renderer waits for the device to be idle before dropping
        // resources.
        unsafe { self.gpu.device.destroy_descriptor_pool(self.pool, None) };
    }
}

/// A buffer of lists that holds `runs` runs.
fn list_buffer(gpu: &Arc<Gpu>, runs: usize) -> Result<Buffer, RenderError> {
    Buffer::cpu_writable(
        gpu,
        "light shadow lists",
        size_of::<u32>() * runs,
        vk::BufferUsageFlags::STORAGE_BUFFER,
    )
}

/// The shadow of `light`, whose first view is `first_view`, as the passes
/// that light read it: its map `map` of an array `resolution` texels wide,
/// seen from a camera at `camera`.
fn shadow_record(
    light: &crate::lights::Light,
    first_view: Option<&LightView>,
    camera: Vec3,
    resolution: u32,
    map: usize,
) -> LightShadowRecord {
    let is_point = ShadowMapKind::of(light.shape) == ShadowMapKind::Point;
    let clip_from_camera_relative =
        first_view
            .filter(|_| !is_point)
            .map_or(Mat4::ZERO.to_cols_array(), |view| {
                view.record(camera - light.position)
                    .clip_from_camera_relative
            });
    LightShadowRecord {
        clip_from_camera_relative,
        projection: [
            LIGHT_SHADOW_NEAR,
            texel_slope(light, resolution),
            pixels_as_f32(resolution),
            0.0,
        ],
        layer: u32::try_from(map).unwrap_or(0),
        flags: if is_point { LIGHT_SHADOW_IS_POINT } else { 0 },
        padding_0: 0,
        padding_1: 0,
    }
}

/// The figures of the shadows of the lights `seen` of a frame, of which
/// `chosen` cast one, before what their maps took.
fn shadow_figures(seen: &[SeenLight], chosen: &[&SeenLight]) -> LightShadowFigures {
    let count = |lights: &mut dyn Iterator<Item = &SeenLight>, shadow: LightShadow| {
        lights.filter(|seen| seen.light.shadow == shadow).count() as u64
    };
    let priority_in_view = count(&mut seen.iter(), LightShadow::Priority);
    let priority_shadowed = count(&mut chosen.iter().copied(), LightShadow::Priority);
    let others_in_view = count(&mut seen.iter(), LightShadow::Cast);
    let others_shadowed = count(&mut chosen.iter().copied(), LightShadow::Cast);
    LightShadowFigures {
        priority_in_view,
        priority_shadowed,
        others_in_view,
        others_shadowed,
        others_unshadowed: others_in_view - others_shadowed,
        kept_reused: 0,
        kept_redrawn: 0,
    }
}
