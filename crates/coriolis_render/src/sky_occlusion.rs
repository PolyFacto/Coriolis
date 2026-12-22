//! Sky occlusion: how much of the sky each pixel sees, in the role of
//! Unreal's Distance Field Ambient Occlusion, so that until indirect light
//! exists a room gets the sky through its windows and darkens towards its
//! back, and a covered passage is dark. It darkens the light of the sky,
//! never the sun's nor the moon's; it is not light that bounces.
//!
//! Each pixel of an image half the size of the picture casts a few rays
//! by hardware ray tracing over the hemisphere of its surface, spread as
//! the cosine, and counts those that meet nothing within a distance: the
//! share of the sky it sees. The directions of a pixel are its share of a
//! pattern spread over a square of pixels, shifted from each frame of the
//! cycle of the temporal anti-aliasing to the next, so that over the cycle
//! a pixel casts as many times more directions as the cycle has frames and
//! the anti-aliasing gathers them; with the anti-aliasing off, every frame
//! is the first of the cycle and the pattern stands still. A blur that the
//! depth and the normal stop gathers the rays of neighbouring pixels in
//! each frame without mixing a wall with the floor, and each pixel of the
//! picture takes the traced pixels around it that stand on its surface.
//! The blur stays under the temporal anti-aliasing, as Unreal's denoisers
//! do.
//!
//! Before the blur, each traced pixel gathers its rays over the frames, as
//! Unreal's Distance Field Ambient Occlusion keeps a history of its own:
//! it finds where its surface was in the previous frame by the motion of
//! the picture, keeps what was gathered there where the surface is the
//! same, by the thresholds of the blur, and weighs the rays of this frame
//! one over the frames gathered, up to a number of frames; a surface just
//! uncovered starts afresh. The history is kept only while the temporal
//! anti-aliasing is on and follows on from the previous frame: without it
//! the rays stand still and there would be nothing to gather.
//!
//! The graphics card applies these rules in `shaders/sky_occlusion.slang`.
//! They are written here too, in the same terms, so that they are tested
//! without a graphics card. A change to one side is a change to the other.

use std::f32::consts::TAU;
use std::sync::Arc;

use ash::vk;
use coriolis_core::math::{Vec2, Vec3};

use crate::acceleration::{Acceleration, TracedBindings};
use crate::cluster_pipeline::ClusterPipeline;
use crate::error::RenderError;
use crate::gpu::Gpu;
use crate::interface::{
    FRAME_SET, GEOMETRY_SET, SKY_BLUR_DOWN, SKY_HISTORY_RESTARTS, SKY_OCCLUSION_BLURRED_BINDING,
    SKY_OCCLUSION_CORNERS_BINDING, SKY_OCCLUSION_GROUP_SIDE, SKY_OCCLUSION_GUIDE_BINDING,
    SKY_OCCLUSION_HISTORY_BINDING, SKY_OCCLUSION_PREVIOUS_GUIDE_BINDING,
    SKY_OCCLUSION_RESOLUTION_SHIFT, SKY_OCCLUSION_SCENE_BINDING, SKY_OCCLUSION_SET,
    SKY_OCCLUSION_SURFACES_BINDING, SKY_OCCLUSION_TRACED_BINDING, SKY_OCCLUSION_VISIBILITY_BINDING,
    SKY_RAY_TILE_SIDE, SkyOcclusionConstants,
};
use crate::pipeline::{create_compute_pipeline, size_as_u32};
use crate::projection::pixels_as_f32;
use crate::renderer::FRAMES_IN_FLIGHT;
use crate::shading::hammersley;
use crate::temporal::TEMPORAL_CYCLE;
use crate::texture::{
    GpuImage, ImageDescription, ImageKind, LayoutChange, change_layout, subresource_range,
};

/// Compiled stages of `shaders/sky_occlusion.slang`, in the order they run.
const TRACE_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sky_trace.comp.spv"));
const BLUR_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sky_blur.comp.spv"));
const UPSAMPLE_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sky_upsample.comp.spv"));

/// Format of what a traced pixel stands on: its normal and its distance
/// from the camera, in half floats.
pub(crate) const GUIDE_FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;

/// Format of how much of the sky a traced pixel sees, gathered over the
/// frames, then over how many (unused once blurred): two half floats, which
/// hold every count of frames exactly.
pub(crate) const TRACED_FORMAT: vk::Format = vk::Format::R16G16_SFLOAT;

/// Format of how much of the sky a traced pixel sees once blurred across:
/// a half float.
pub(crate) const BLURRED_FORMAT: vk::Format = vk::Format::R16_SFLOAT;

/// Format of how much of the sky each pixel of the picture sees, which the
/// lighting pass reads: eight bits are more than its smooth gradients need.
pub(crate) const VISIBILITY_FORMAT: vk::Format = vk::Format::R8_UNORM;

/// Layout every image of sky occlusion stays in: its passes write it and
/// read it, and the lighting pass reads the last.
pub(crate) const SKY_OCCLUSION_LAYOUT: vk::ImageLayout = vk::ImageLayout::GENERAL;

/// How far above its surface a ray starts, in metres, for a surface at the
/// camera: clear of the surface it leaves.
pub const RAY_OFFSET: f32 = 0.01;

/// How much farther above it a ray starts per metre between the surface and
/// the camera: about what the level of detail drawn, chosen by its error on
/// screen, may stand off the full mesh the rays meet, so that a distant
/// object does not hide the sky from itself.
pub const RAY_OFFSET_PER_METRE: f32 = 0.002;

/// Shifts and multipliers of [`mixed_bits`].
const HASH_FIRST_SHIFT: u32 = 16;
const HASH_SECOND_SHIFT: u32 = 15;
const HASH_FIRST_MULTIPLIER: u32 = 0x7feb_352d;
const HASH_SECOND_MULTIPLIER: u32 = 0x846c_a68b;

/// Bits of a share of the unit square: as many as a float holds exactly.
const SHARE_BITS: u32 = 24;

/// Number of the steps of a share of [`SHARE_BITS`] bits.
#[expect(
    clippy::cast_precision_loss,
    reason = "a power of two, which a float holds exactly"
)]
const SHARE_STEPS: f32 = (1_u32 << SHARE_BITS) as f32;

/// Shortest sum of the normal and a point of the sphere taken as the
/// direction of a ray: shorter, the point is almost opposite the normal and
/// the normal itself is taken.
pub const NORMALISABLE_LENGTH: f32 = 1e-6;

/// The standard deviation of the blur, in traced pixels, per pixel of its
/// radius: the radius is two deviations, where the Gaussian has fallen to
/// about an eighth.
pub const BLUR_DEVIATION_PER_RADIUS: f32 = 0.5;

/// What the sum of the weights of the traced pixels around a pixel of the
/// picture may fall to before the one nearest in distance is taken alone:
/// none of them stands on its surface, as a pole thinner than two pixels.
pub const UPSAMPLE_MIN_WEIGHT: f32 = 1e-3;

/// Where the centre of a pixel is, from its corner, in pixels.
const PIXEL_CENTRE: f32 = 0.5;

/// Stages that read the images of sky occlusion: its own passes and the
/// lighting pass.
const READERS: vk::PipelineStageFlags = vk::PipelineStageFlags::from_raw(
    vk::PipelineStageFlags::COMPUTE_SHADER.as_raw()
        | vk::PipelineStageFlags::FRAGMENT_SHADER.as_raw(),
);

/// Images just created, about to be written by the passes.
const CREATED: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: SKY_OCCLUSION_LAYOUT,
    source_access: vk::AccessFlags::empty(),
    destination_access: vk::AccessFlags::SHADER_WRITE,
    source_stage: vk::PipelineStageFlags::TOP_OF_PIPE,
    destination_stage: vk::PipelineStageFlags::COMPUTE_SHADER,
};

/// Images of the history just created, about to be cleared.
const CREATED_FOR_CLEARING: LayoutChange = LayoutChange {
    destination_access: vk::AccessFlags::TRANSFER_WRITE,
    destination_stage: vk::PipelineStageFlags::TRANSFER,
    ..CREATED
};

/// Number of descriptor sets of the layout of the passes: the frame set,
/// the geometry set and their own.
const SET_COUNT: usize = 3;

/// How sky occlusion is traced and smoothed: the server's values, since how
/// dark an interior is matters for fairness.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyOcclusionSettings {
    /// Whether it is traced; off, every pixel sees the whole sky.
    pub enabled: bool,
    /// Rays each traced pixel casts.
    pub rays_per_pixel: u32,
    /// How far a ray looks, in metres: what it meets farther than that
    /// hides no sky.
    pub max_distance: f32,
    /// Traced pixels the blur reads on each side of each pixel; 0 leaves
    /// the rays as traced.
    pub blur_radius: u32,
    /// The farthest a pixel may stand from the plane of another for the
    /// blur to mix them, as a share of its distance from the camera.
    pub depth_threshold: f32,
    /// The widest angle between the normals of two pixels the blur mixes,
    /// in degrees.
    pub normal_threshold_degrees: f32,
    /// Most frames the history of a traced pixel gathers; 1 keeps none.
    pub history_frames: u32,
}

/// The place of a traced pixel in the square of pixels the directions of
/// the rays are shared out over.
#[must_use]
pub fn tile_place(traced_pixel: [u32; 2]) -> u32 {
    let [x, y] = traced_pixel;
    (y % SKY_RAY_TILE_SIDE) * SKY_RAY_TILE_SIDE + x % SKY_RAY_TILE_SIDE
}

/// Mixes the bits of `value` so that close values give unrelated ones
/// (Wellons's lowbias32).
#[must_use]
pub fn mixed_bits(value: u32) -> u32 {
    let mut bits = value;
    bits ^= bits >> HASH_FIRST_SHIFT;
    bits = bits.wrapping_mul(HASH_FIRST_MULTIPLIER);
    bits ^= bits >> HASH_SECOND_SHIFT;
    bits = bits.wrapping_mul(HASH_SECOND_MULTIPLIER);
    bits ^ (bits >> HASH_FIRST_SHIFT)
}

/// A share from 0 to 1 the high bits of `bits` stand for, exactly as a
/// float holds it.
pub(crate) fn unit_share(bits: u32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "24 bits, which a float holds exactly"
    )]
    let share = (bits >> (u32::BITS - SHARE_BITS)) as f32;
    share / SHARE_STEPS
}

/// How the pattern of the square of pixels `traced_pixel` is in is turned
/// around the unit square, with wrapping: unrelated from one square to the
/// next, so that their rays point other ways and the edges of what hides
/// the sky blur into a gradient instead of showing as fans of bands, one
/// per direction. The same in every frame; [`frame_shift`] moves it on.
#[must_use]
pub fn tile_rotation(traced_pixel: [u32; 2]) -> Vec2 {
    let [x, y] = traced_pixel.map(|side| side / SKY_RAY_TILE_SIDE);
    let first = mixed_bits(x.wrapping_add(mixed_bits(y)));
    Vec2::new(unit_share(first), unit_share(mixed_bits(first)))
}

/// How far the pattern of rays is moved around the unit square, with
/// wrapping, from a frame of the cycle of the temporal anti-aliasing to the
/// next, along each axis: the steps of Roberts's R2 sequence, the inverses
/// of the plastic number and of its square, whose multiples fill the square
/// evenly, any run of frames in a row as well as the whole cycle.
const FRAME_SHIFT_STEP: Vec2 = Vec2::new(0.754_877_7, 0.569_840_3);

/// How the pattern of rays of every square of pixels is moved around the
/// unit square, with wrapping, in frame `temporal_index` of the cycle of
/// the temporal anti-aliasing: nothing in the first frame, the only one
/// drawn while the anti-aliasing is off, then a point of the R2 sequence,
/// so that over the cycle each ray of a pixel takes as many distinct
/// directions as the cycle has frames, spread over its hemisphere.
#[must_use]
pub fn frame_shift(temporal_index: u32) -> Vec2 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a frame of a short cycle, which a float holds exactly"
    )]
    let frame = (temporal_index % TEMPORAL_CYCLE) as f32;
    let shift = FRAME_SHIFT_STEP * frame;
    shift - shift.floor()
}

/// The point of the unit sphere a point of the unit square stands for,
/// spread evenly over the sphere.
#[must_use]
pub fn sphere_point(square: Vec2) -> Vec3 {
    let z = 1.0 - 2.0 * square.x;
    let across = (1.0 - z * z).max(0.0).sqrt();
    let (sin_phi, cos_phi) = (TAU * square.y).sin_cos();
    Vec3::new(across * cos_phi, across * sin_phi, z)
}

/// The direction of ray `ray` of the `rays_per_pixel` a traced pixel casts
/// from a surface of unit `normal` in frame `temporal_index` of the cycle
/// of the temporal anti-aliasing: the pixel's share of a Hammersley set
/// spread over the square of pixels of [`SKY_RAY_TILE_SIDE`], turned by the
/// square's [`tile_rotation`] and moved by the frame's [`frame_shift`],
/// each point taken to the sphere and added to the normal, which spreads
/// the rays over the hemisphere of the normal as its cosine. It depends on
/// the pixel and the frame and nothing else, so two drawings of a still
/// picture with the same frames are identical; and as it needs no tangent
/// frame, a normal that wavers a little moves the rays a little, never the
/// whole pattern.
#[must_use]
pub fn ray_direction(
    normal: Vec3,
    traced_pixel: [u32; 2],
    ray: u32,
    rays_per_pixel: u32,
    temporal_index: u32,
) -> Vec3 {
    let tile = SKY_RAY_TILE_SIDE * SKY_RAY_TILE_SIDE;
    let point = hammersley(ray * tile + tile_place(traced_pixel), rays_per_pixel * tile)
        + tile_rotation(traced_pixel)
        + frame_shift(temporal_index);
    let direction = normal + sphere_point(point - point.floor());
    let length = direction.length();
    if length > NORMALISABLE_LENGTH {
        direction / length
    } else {
        normal
    }
}

/// What a traced pixel stands on, as the blur compares it with another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GuidePoint {
    /// Where it is, relative to the camera, in metres.
    pub position: Vec3,
    /// The unit normal of its surface.
    pub normal: Vec3,
}

/// How much of `other` the blur mixes into `centre`, from 0 to 1, besides
/// the Gaussian of their distance: nothing when `other` stands off the
/// plane of `centre` by more than the depth threshold, or turns away from
/// its normal by more than the normal threshold, all of it when it lies in
/// that plane facing the same way, and a share in between.
#[must_use]
pub fn edge_weight(
    centre: &GuidePoint,
    other: &GuidePoint,
    settings: &SkyOcclusionSettings,
) -> f32 {
    let distance = centre.position.length();
    let off_plane = centre.normal.dot(other.position - centre.position).abs();
    let depth = (1.0 - off_plane / (settings.depth_threshold * distance)).clamp(0.0, 1.0);
    let cos_threshold = settings.normal_threshold_degrees.to_radians().cos();
    let turn =
        ((centre.normal.dot(other.normal) - cos_threshold) / (1.0 - cos_threshold)).clamp(0.0, 1.0);
    depth * turn
}

/// Where the traced pixel at `traced_pixel` stood in the traced images of
/// the previous frame, in traced pixels, the centre of the first at 0: the
/// pixel of a picture of `extent` it stands on moved by `motion`, in
/// shares of the picture. The rule of `previous_place` in
/// `shaders/sky_occlusion.slang`.
#[must_use]
pub fn previous_place(traced_pixel: [u32; 2], motion: Vec2, extent: vk::Extent2D) -> Vec2 {
    let size = Vec2::new(pixels_as_f32(extent.width), pixels_as_f32(extent.height));
    let pixel = Vec2::new(
        pixels_as_f32((traced_pixel[0] << SKY_OCCLUSION_RESOLUTION_SHIFT).min(extent.width - 1)),
        pixels_as_f32((traced_pixel[1] << SKY_OCCLUSION_RESOLUTION_SHIFT).min(extent.height - 1)),
    );
    let previous = ((pixel + PIXEL_CENTRE) / size + motion) * size - PIXEL_CENTRE;
    previous / pixels_as_f32(1 << SKY_OCCLUSION_RESOLUTION_SHIFT)
}

/// The four traced pixels around `place`, in traced pixels, and their
/// bilinear weights, which add up to one. The rule of the loop of
/// `kept_history` in `shaders/sky_occlusion.slang`.
#[must_use]
pub fn history_corners(place: Vec2) -> [([i32; 2], f32); 4] {
    let first = place.floor();
    let share = place - first;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a place within the traced images, far inside an i32"
    )]
    let [x, y] = [first.x as i32, first.y as i32];
    [
        ([x, y], (1.0 - share.x) * (1.0 - share.y)),
        ([x + 1, y], share.x * (1.0 - share.y)),
        ([x, y + 1], (1.0 - share.x) * share.y),
        ([x + 1, y + 1], share.x * share.y),
    ]
}

/// What a traced pixel stood on in the previous frame, as the guide kept it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeptGuide {
    /// The unit normal of its surface.
    pub normal: Vec3,
    /// Its distance from the camera of that frame, in metres; 0 where the
    /// sky showed.
    pub distance: f32,
}

/// Whether a traced pixel that stands at `position` relative to the camera
/// on a surface of unit `normal`, the camera having moved `camera_motion`
/// since the previous frame, shows the surface `kept` stood on then: it
/// stands off the plane of the point, along the line of sight of that
/// frame, by no more than the depth threshold of the blur, and turns from
/// it by no more than its normal threshold. The rule of `is_same_surface`
/// in `shaders/sky_occlusion.slang`.
#[must_use]
pub fn is_same_surface(
    kept: &KeptGuide,
    (position, normal): (Vec3, Vec3),
    camera_motion: Vec3,
    settings: &SkyOcclusionSettings,
) -> bool {
    let before = position + camera_motion;
    let distance = before.length();
    let facing = normal.dot(before / distance).abs();
    let off_plane = (kept.distance - distance).abs() * facing;
    kept.distance > 0.0
        && off_plane <= settings.depth_threshold * distance
        && kept.normal.dot(normal) >= settings.normal_threshold_degrees.to_radians().cos()
}

/// How much of the sky a traced pixel sees once the share of its rays that
/// met nothing in this frame, `traced`, is gathered with what it kept,
/// `kept`, over `kept_frames` frames (none where its surface was just
/// uncovered): the rays of this frame weigh one over the frames gathered,
/// up to `history_frames`. Then the frames gathered. The rule of
/// `gathered` in `shaders/sky_occlusion.slang`.
#[must_use]
pub fn gathered(traced: f32, (kept, kept_frames): (f32, f32), history_frames: u32) -> (f32, f32) {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a few hundred frames at most, which a float holds exactly"
    )]
    let frames = (kept_frames + 1.0).min(history_frames as f32);
    (kept + (traced - kept) / frames, frames)
}

/// The standard deviation of a blur of `radius` traced pixels.
#[must_use]
pub fn blur_deviation(radius: u32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a radius of a few pixels, which a float holds exactly"
    )]
    let radius = radius as f32;
    radius * BLUR_DEVIATION_PER_RADIUS
}

/// The Gaussian weight of a traced pixel `offset` pixels from the centre of
/// a blur of standard deviation `deviation`.
#[must_use]
pub fn gaussian_weight(offset: i32, deviation: f32) -> f32 {
    if offset == 0 {
        return 1.0;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "an offset of a few pixels, which a float holds exactly"
    )]
    let offset = offset as f32;
    (-offset * offset / (2.0 * deviation * deviation)).exp()
}

/// The weights one pass of the blur gives the traced pixels of `row`, the
/// `2 r + 1` pixels from `r` before its centre to `r` after along its
/// axis, the centre in the middle: the Gaussian of their distance times
/// their edge weight, normalised so that they add up to one.
#[must_use]
pub fn blur_weights(row: &[GuidePoint], settings: &SkyOcclusionSettings) -> Vec<f32> {
    let radius = row.len() / 2;
    let Some(centre) = row.get(radius) else {
        return Vec::new();
    };
    let deviation = blur_deviation(settings.blur_radius);
    let weights: Vec<f32> = row
        .iter()
        .zip(-i32::try_from(radius).unwrap_or(0)..)
        .map(|(other, offset)| {
            gaussian_weight(offset, deviation) * edge_weight(centre, other, settings)
        })
        .collect();
    let total: f32 = weights.iter().sum();
    weights.into_iter().map(|weight| weight / total).collect()
}

/// The values the passes are given, for traced images of `traced` and
/// the pass of `flags`, the camera at `camera_offset` from the anchor of
/// the top-level structure, and `history` the motion of the camera since
/// the previous frame when the frame keeps the history it left.
pub(crate) fn constants(
    settings: &SkyOcclusionSettings,
    traced: vk::Extent2D,
    flags: u32,
    (camera_offset, history): (Vec3, Option<Vec3>),
) -> SkyOcclusionConstants {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a few hundred frames at most, which a float holds exactly"
    )]
    let history_frames = settings.history_frames as f32;
    SkyOcclusionConstants {
        tracing: [
            settings.max_distance,
            RAY_OFFSET,
            RAY_OFFSET_PER_METRE,
            settings.normal_threshold_degrees.to_radians().cos(),
        ],
        blur: [
            settings.depth_threshold,
            blur_deviation(settings.blur_radius),
            UPSAMPLE_MIN_WEIGHT,
            0.0,
        ],
        camera_offset: camera_offset.extend(0.0).to_array(),
        history: history
            .unwrap_or(Vec3::ZERO)
            .extend(history_frames)
            .to_array(),
        rays_per_pixel: settings.rays_per_pixel,
        blur_radius: settings.blur_radius,
        flags: if history.is_some() {
            flags
        } else {
            flags | SKY_HISTORY_RESTARTS
        },
        traced_width: traced.width,
        traced_height: traced.height,
        padding_0: 0,
        padding_1: 0,
        padding_2: 0,
    }
}

/// The size of the images rays are traced into, for a picture of `extent`:
/// half of it, rounded up.
pub(crate) fn traced_extent(extent: vk::Extent2D) -> vk::Extent2D {
    let halved = |side: u32| side.div_ceil(1 << SKY_OCCLUSION_RESOLUTION_SHIFT).max(1);
    vk::Extent2D {
        width: halved(extent.width),
        height: halved(extent.height),
    }
}

/// The images of sky occlusion for pictures of one size.
struct Images {
    guide: GpuImage,
    traced: GpuImage,
    blurred: GpuImage,
    visibility: GpuImage,
    /// The guide of the previous frame.
    previous_guide: GpuImage,
    /// What the traced pixels gathered in the previous frame, before the
    /// blur.
    history: GpuImage,
    /// Size of all but the visibility.
    traced_extent: vk::Extent2D,
    /// Size of the last, the picture's.
    extent: vk::Extent2D,
}

/// The pipelines of the passes.
#[derive(Default)]
struct Pipelines {
    trace: vk::Pipeline,
    blur: vk::Pipeline,
    upsample: vk::Pipeline,
}

/// The passes of sky occlusion and their images.
pub(crate) struct SkyOcclusion {
    gpu: Arc<Gpu>,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipelines: Pipelines,
    descriptor_pool: vk::DescriptorPool,
    /// One set per frame in flight.
    sets: Vec<vk::DescriptorSet>,
    /// The images, once there is a picture to draw.
    images: Option<Images>,
}

impl SkyOcclusion {
    /// Builds the passes, which read the frame set and the geometry set of
    /// `pipeline`, with a set of their own for every frame in flight that
    /// traces rays through the structures of `acceleration`.
    pub(crate) fn new(
        gpu: &Arc<Gpu>,
        pipeline: &ClusterPipeline,
        acceleration: &Acceleration,
    ) -> Result<Self, RenderError> {
        let mut passes = Self {
            gpu: Arc::clone(gpu),
            set_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            pipelines: Pipelines::default(),
            descriptor_pool: vk::DescriptorPool::null(),
            sets: Vec::new(),
            images: None,
        };
        passes.create_pipelines(pipeline.frame_set_layout(), pipeline.geometry_set_layout())?;
        passes.create_sets(FRAMES_IN_FLIGHT)?;
        passes.trace_through(acceleration);
        Ok(passes)
    }

    /// Points the set of every frame in flight to what its rays meet in the
    /// structures of `acceleration`. No frame may still be drawing.
    pub(crate) fn trace_through(&self, acceleration: &Acceleration) {
        for slot in 0..self.sets.len() {
            if let Some(traced) = acceleration.traced(slot) {
                self.write_traced(slot, traced);
            }
        }
    }

    fn create_pipelines(
        &mut self,
        frame_set_layout: vk::DescriptorSetLayout,
        geometry_set_layout: vk::DescriptorSetLayout,
    ) -> Result<(), RenderError> {
        let binding = |place: u32, descriptor_type: vk::DescriptorType| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(place)
                .descriptor_type(descriptor_type)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        };
        let storage = vk::DescriptorType::STORAGE_IMAGE;
        let bindings = [
            binding(
                SKY_OCCLUSION_SCENE_BINDING,
                vk::DescriptorType::ACCELERATION_STRUCTURE_KHR,
            ),
            binding(
                SKY_OCCLUSION_SURFACES_BINDING,
                vk::DescriptorType::STORAGE_BUFFER,
            ),
            binding(
                SKY_OCCLUSION_CORNERS_BINDING,
                vk::DescriptorType::STORAGE_BUFFER,
            ),
            binding(SKY_OCCLUSION_GUIDE_BINDING, storage),
            binding(SKY_OCCLUSION_TRACED_BINDING, storage),
            binding(SKY_OCCLUSION_BLURRED_BINDING, storage),
            binding(SKY_OCCLUSION_VISIBILITY_BINDING, storage),
            binding(SKY_OCCLUSION_PREVIOUS_GUIDE_BINDING, storage),
            binding(SKY_OCCLUSION_HISTORY_BINDING, storage),
        ];
        let set_layout_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        let push_constants = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::COMPUTE)
            .size(size_as_u32::<SkyOcclusionConstants>()?)];
        let device = &self.gpu.device;
        // SAFETY: the device is alive and every structure given to it lives
        // until the call it is given to returns. Each object is stored as
        // soon as it exists, so a later failure still destroys it on drop.
        unsafe {
            self.set_layout = device.create_descriptor_set_layout(&set_layout_info, None)?;
            let mut set_layouts = [vk::DescriptorSetLayout::null(); SET_COUNT];
            set_layouts[FRAME_SET as usize] = frame_set_layout;
            set_layouts[GEOMETRY_SET as usize] = geometry_set_layout;
            set_layouts[SKY_OCCLUSION_SET as usize] = self.set_layout;
            let layout_info = vk::PipelineLayoutCreateInfo::default()
                .set_layouts(&set_layouts)
                .push_constant_ranges(&push_constants);
            self.layout = device.create_pipeline_layout(&layout_info, None)?;
        }
        self.pipelines.trace = create_compute_pipeline(&self.gpu, self.layout, TRACE_SHADER)?;
        self.pipelines.blur = create_compute_pipeline(&self.gpu, self.layout, BLUR_SHADER)?;
        self.pipelines.upsample = create_compute_pipeline(&self.gpu, self.layout, UPSAMPLE_SHADER)?;
        Ok(())
    }

    fn create_sets(&mut self, frame_count: usize) -> Result<(), RenderError> {
        /// Storage images of a set: the guide, the traced, the blurred, the
        /// visibility, the previous guide and the history.
        const IMAGES_PER_SET: u32 = 6;
        /// Storage buffers of a set: the surfaces and the corners.
        const BUFFERS_PER_SET: u32 = 2;
        let set_count = u32::try_from(frame_count).map_err(|_| RenderError::ResourceTooLarge)?;
        let pool_sizes = [
            (vk::DescriptorType::ACCELERATION_STRUCTURE_KHR, 1),
            (vk::DescriptorType::STORAGE_BUFFER, BUFFERS_PER_SET),
            (vk::DescriptorType::STORAGE_IMAGE, IMAGES_PER_SET),
        ]
        .map(|(ty, per_set)| {
            vk::DescriptorPoolSize::default()
                .ty(ty)
                .descriptor_count(per_set * set_count)
        });
        let pool_info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(set_count)
            .pool_sizes(&pool_sizes);
        let layouts = vec![self.set_layout; frame_count];
        let device = &self.gpu.device;
        // SAFETY: the device is alive, the pool has room for one set per
        // frame in flight, and the pool is stored as soon as it exists, so
        // a later failure still destroys it on drop.
        unsafe {
            self.descriptor_pool = device.create_descriptor_pool(&pool_info, None)?;
            let allocate_info = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(self.descriptor_pool)
                .set_layouts(&layouts);
            self.sets = device.allocate_descriptor_sets(&allocate_info)?;
        }
        Ok(())
    }

    /// Points the set of the frame of `slot` to what its rays meet. No frame
    /// that uses the set may still be drawing.
    fn write_traced(&self, slot: usize, traced: TracedBindings) {
        let Some(&set) = self.sets.get(slot) else {
            return;
        };
        let structures = [traced.scene];
        let mut structure_info = vk::WriteDescriptorSetAccelerationStructureKHR::default()
            .acceleration_structures(&structures);
        let buffer = |buffer| {
            [vk::DescriptorBufferInfo::default()
                .buffer(buffer)
                .range(vk::WHOLE_SIZE)]
        };
        let (surfaces, corners) = (buffer(traced.surfaces), buffer(traced.corners));
        let mut scene_write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(SKY_OCCLUSION_SCENE_BINDING)
            .descriptor_type(vk::DescriptorType::ACCELERATION_STRUCTURE_KHR)
            .push_next(&mut structure_info);
        scene_write.descriptor_count = 1;
        let writes = [
            scene_write,
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(SKY_OCCLUSION_SURFACES_BINDING)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&surfaces),
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(SKY_OCCLUSION_CORNERS_BINDING)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&corners),
        ];
        // SAFETY: the set, the structure and the buffers belong to this
        // device, the bindings have these types in the layout of the set, and
        // no frame that uses the set is drawing.
        unsafe { self.gpu.device.update_descriptor_sets(&writes, &[]) };
    }

    /// Replaces the images with images for pictures of `extent`, ready to be
    /// written, and points every set to them; gives the view of how much of
    /// the sky each pixel sees, which the lighting pass reads. Blocks until
    /// they are ready. No frame may still be drawing.
    pub(crate) fn resize(
        &mut self,
        upload_pool: vk::CommandPool,
        extent: vk::Extent2D,
    ) -> Result<vk::ImageView, RenderError> {
        self.images = None;
        let traced_extent = traced_extent(extent);
        let image = |name, format, extent, transfers: vk::ImageUsageFlags| {
            let usage = vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED | transfers;
            GpuImage::new(
                &self.gpu,
                &ImageDescription {
                    name,
                    format,
                    extent,
                    mip_levels: 1,
                    usage,
                    aspect: vk::ImageAspectFlags::COLOR,
                    kind: ImageKind::Flat,
                },
            )
        };
        let (copied, cleared) = (
            vk::ImageUsageFlags::TRANSFER_SRC,
            vk::ImageUsageFlags::TRANSFER_DST,
        );
        let images = Images {
            guide: image("sky occlusion guide", GUIDE_FORMAT, traced_extent, copied)?,
            traced: image("sky occlusion traced", TRACED_FORMAT, traced_extent, copied)?,
            blurred: image(
                "sky occlusion blurred",
                BLURRED_FORMAT,
                traced_extent,
                vk::ImageUsageFlags::empty(),
            )?,
            visibility: image("sky visibility", VISIBILITY_FORMAT, extent, cleared)?,
            previous_guide: image(
                "sky occlusion previous guide",
                GUIDE_FORMAT,
                traced_extent,
                cleared,
            )?,
            history: image(
                "sky occlusion history",
                TRACED_FORMAT,
                traced_extent,
                cleared,
            )?,
            traced_extent,
            extent,
        };
        self.prepare(upload_pool, &images)?;
        let device = &self.gpu.device;
        let target = |view| {
            [vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(SKY_OCCLUSION_LAYOUT)]
        };
        let infos = [
            (SKY_OCCLUSION_GUIDE_BINDING, target(images.guide.view())),
            (SKY_OCCLUSION_TRACED_BINDING, target(images.traced.view())),
            (SKY_OCCLUSION_BLURRED_BINDING, target(images.blurred.view())),
            (
                SKY_OCCLUSION_VISIBILITY_BINDING,
                target(images.visibility.view()),
            ),
            (
                SKY_OCCLUSION_PREVIOUS_GUIDE_BINDING,
                target(images.previous_guide.view()),
            ),
            (SKY_OCCLUSION_HISTORY_BINDING, target(images.history.view())),
        ];
        let writes: Vec<vk::WriteDescriptorSet> = self
            .sets
            .iter()
            .flat_map(|set| {
                infos.iter().map(|(place, info)| {
                    vk::WriteDescriptorSet::default()
                        .dst_set(*set)
                        .dst_binding(*place)
                        .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                        .image_info(info)
                })
            })
            .collect();
        // SAFETY: the sets and the views belong to this device, the bindings
        // are storage images in the layout of the sets, and no frame is
        // drawing.
        unsafe { device.update_descriptor_sets(&writes, &[]) };
        let view = images.visibility.view();
        self.images = Some(images);
        Ok(view)
    }

    /// Puts `images`, just created, in the layout they stay in, the history
    /// empty: no frames gathered, and the sky everywhere in the guide of the
    /// previous frame. Blocks until they are ready.
    fn prepare(&self, upload_pool: vk::CommandPool, images: &Images) -> Result<(), RenderError> {
        let device = &self.gpu.device;
        let whole = [subresource_range(vk::ImageAspectFlags::COLOR, 0, 1)];
        self.gpu.run_commands(upload_pool, |commands| {
            for image in [
                &images.guide,
                &images.traced,
                &images.blurred,
                &images.visibility,
            ] {
                change_layout(device, commands, image.handle(), whole[0], CREATED);
            }
            let nothing = vk::ClearColorValue { float32: [0.0; 4] };
            for image in [&images.previous_guide, &images.history] {
                change_layout(
                    device,
                    commands,
                    image.handle(),
                    whole[0],
                    CREATED_FOR_CLEARING,
                );
                // SAFETY: the command buffer is being recorded outside a
                // rendering scope, and the image was created for transfers
                // and was just put in the general layout.
                unsafe {
                    device.cmd_clear_color_image(
                        commands,
                        image.handle(),
                        SKY_OCCLUSION_LAYOUT,
                        &nothing,
                        &whole,
                    );
                }
            }
            self.barrier(
                commands,
                vk::PipelineStageFlags::TRANSFER,
                vk::AccessFlags::TRANSFER_WRITE,
            );
        })
    }

    /// Records the passes for the frame of `slot`, outside a rendering
    /// scope, once the geometry passes are done and the normals and the
    /// depth buffer are readable by compute shaders, and the top-level
    /// structure of the frame is built, the camera at `camera_offset` from
    /// its anchor, and `history` the motion of the camera since the
    /// previous frame when the frame keeps what that frame gathered: they
    /// leave how much of the sky each pixel sees for the lighting pass.
    /// Without `geometry_set`, before any mesh exists, every pixel sees the
    /// whole sky, as it does while sky occlusion is off.
    pub(crate) fn record(
        &self,
        commands: vk::CommandBuffer,
        slot: usize,
        (frame_set, geometry_set): (vk::DescriptorSet, Option<vk::DescriptorSet>),
        settings: &SkyOcclusionSettings,
        (camera_offset, history): (Vec3, Option<Vec3>),
    ) -> Result<(), RenderError> {
        let Some(images) = &self.images else {
            return Ok(());
        };
        let set = *self
            .sets
            .get(slot)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        let device = &self.gpu.device;
        // What the previous frame read is written again.
        self.barrier(commands, READERS, vk::AccessFlags::SHADER_READ);
        let Some(geometry_set) = geometry_set.filter(|_| settings.enabled) else {
            let whole_sky = vk::ClearColorValue { float32: [1.0; 4] };
            // SAFETY: the command buffer is being recorded outside a
            // rendering scope, and the image was created for transfers and
            // stays in the general layout.
            unsafe {
                device.cmd_clear_color_image(
                    commands,
                    images.visibility.handle(),
                    SKY_OCCLUSION_LAYOUT,
                    &whole_sky,
                    &[subresource_range(vk::ImageAspectFlags::COLOR, 0, 1)],
                );
                device.cmd_pipeline_barrier(
                    commands,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &[vk::MemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(vk::AccessFlags::SHADER_READ)],
                    &[],
                    &[],
                );
            }
            return Ok(());
        };
        let mut sets = [vk::DescriptorSet::null(); SET_COUNT];
        sets[FRAME_SET as usize] = frame_set;
        sets[GEOMETRY_SET as usize] = geometry_set;
        sets[SKY_OCCLUSION_SET as usize] = set;
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope, and the sets follow the layout of the pipelines.
        unsafe {
            device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::COMPUTE,
                self.layout,
                0,
                &sets,
                &[],
            );
        }
        let traced_groups = groups(images.traced_extent);
        let camera = (camera_offset, history);
        self.dispatch(
            commands,
            self.pipelines.trace,
            &constants(settings, images.traced_extent, 0, camera),
            traced_groups,
        );
        // What the rays gathered becomes the history of the next frame
        // before the blur writes over it.
        self.barrier(
            commands,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::AccessFlags::SHADER_WRITE,
        );
        self.record_history_copy(commands, images);
        self.barrier(
            commands,
            vk::PipelineStageFlags::TRANSFER,
            vk::AccessFlags::TRANSFER_WRITE,
        );
        for flags in [0, SKY_BLUR_DOWN] {
            self.dispatch(
                commands,
                self.pipelines.blur,
                &constants(settings, images.traced_extent, flags, camera),
                traced_groups,
            );
            self.after_writing(commands, vk::PipelineStageFlags::COMPUTE_SHADER);
        }
        self.dispatch(
            commands,
            self.pipelines.upsample,
            &constants(settings, images.traced_extent, 0, camera),
            groups(images.extent),
        );
        self.after_writing(commands, vk::PipelineStageFlags::FRAGMENT_SHADER);
        Ok(())
    }

    /// Records the copy of the guide and of what the rays gathered into the
    /// images the next frame reads them from.
    fn record_history_copy(&self, commands: vk::CommandBuffer, images: &Images) {
        let layers = vk::ImageSubresourceLayers::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .layer_count(1);
        let regions = [vk::ImageCopy::default()
            .src_subresource(layers)
            .dst_subresource(layers)
            .extent(vk::Extent3D {
                width: images.traced_extent.width,
                height: images.traced_extent.height,
                depth: 1,
            })];
        for (source, destination) in [
            (&images.guide, &images.previous_guide),
            (&images.traced, &images.history),
        ] {
            // SAFETY: the command buffer is being recorded outside a
            // rendering scope, both images have the same format and size,
            // were created for these transfers and stay in the general
            // layout.
            unsafe {
                self.gpu.device.cmd_copy_image(
                    commands,
                    source.handle(),
                    SKY_OCCLUSION_LAYOUT,
                    destination.handle(),
                    SKY_OCCLUSION_LAYOUT,
                    &regions,
                );
            }
        }
    }

    /// Records that the passes wait for `stages` to be done with what they
    /// did, `access`, before reading or writing.
    fn barrier(
        &self,
        commands: vk::CommandBuffer,
        stages: vk::PipelineStageFlags,
        access: vk::AccessFlags,
    ) {
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope.
        unsafe {
            self.gpu.device.cmd_pipeline_barrier(
                commands,
                stages,
                vk::PipelineStageFlags::COMPUTE_SHADER | vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(access)
                    .dst_access_mask(
                        vk::AccessFlags::SHADER_READ
                            | vk::AccessFlags::SHADER_WRITE
                            | vk::AccessFlags::TRANSFER_READ
                            | vk::AccessFlags::TRANSFER_WRITE,
                    )],
                &[],
                &[],
            );
        }
    }

    /// Records that what a pass wrote is read by the shaders of `readers`.
    fn after_writing(&self, commands: vk::CommandBuffer, readers: vk::PipelineStageFlags) {
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope.
        unsafe {
            self.gpu.device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                readers,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)],
                &[],
                &[],
            );
        }
    }

    fn dispatch(
        &self,
        commands: vk::CommandBuffer,
        pipeline: vk::Pipeline,
        constants: &SkyOcclusionConstants,
        groups: [u32; 2],
    ) {
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope with the sets of the pipelines' layout bound, the pipeline
        // belongs to this device, and the values match the push constants of
        // the layout.
        unsafe {
            let device = &self.gpu.device;
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, pipeline);
            device.cmd_push_constants(
                commands,
                self.layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                bytemuck::bytes_of(constants),
            );
            device.cmd_dispatch(commands, groups[0], groups[1], 1);
        }
    }
}

/// Number of groups that cover an image of `extent`.
fn groups(extent: vk::Extent2D) -> [u32; 2] {
    [
        extent.width.div_ceil(SKY_OCCLUSION_GROUP_SIDE),
        extent.height.div_ceil(SKY_OCCLUSION_GROUP_SIDE),
    ]
}

impl Drop for SkyOcclusion {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        // SAFETY: every object belongs to this device, destroying null
        // handles is allowed, destroying the pool frees its sets, and the
        // renderer waits for the device to be idle before dropping
        // resources. The images drop themselves afterwards.
        unsafe {
            for pipeline in [
                self.pipelines.trace,
                self.pipelines.blur,
                self.pipelines.upsample,
            ] {
                device.destroy_pipeline(pipeline, None);
            }
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_descriptor_set_layout(self.set_layout, None);
            device.destroy_descriptor_pool(self.descriptor_pool, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f32 = 1e-4;

    fn settings() -> SkyOcclusionSettings {
        SkyOcclusionSettings {
            enabled: true,
            rays_per_pixel: 2,
            max_distance: 10.0,
            blur_radius: 4,
            depth_threshold: 0.03,
            normal_threshold_degrees: 30.0,
            history_frames: 16,
        }
    }

    fn normals() -> Vec<Vec3> {
        vec![
            Vec3::Z,
            -Vec3::Z,
            Vec3::X,
            Vec3::new(0.3, -0.5, 0.8).normalize(),
            Vec3::new(-0.7, 0.1, -0.2).normalize(),
            Vec3::new(0.0, 1e-7, -1.0).normalize(),
        ]
    }

    #[test]
    fn a_normal_that_wavers_a_little_moves_the_rays_a_little() {
        // Normals worked out from the depth buffer waver around the true
        // one: on a wall, around the horizontal. The rays must follow
        // smoothly, or the grain changes from one patch of the wall to the
        // next.
        let wall = Vec3::new(0.6, -0.8, 0.0);
        for wavering in [
            Vec3::new(0.0, 0.0, 1e-4),
            Vec3::new(0.0, 0.0, -1e-4),
            Vec3::new(1e-4, 0.0, 0.0),
        ] {
            let near = (wall + wavering).normalize();
            for pixel in [[0, 0], [2, 3]] {
                for ray in 0..4 {
                    let moved = ray_direction(near, pixel, ray, 4, 0)
                        - ray_direction(wall, pixel, ray, 4, 0);
                    assert!(moved.length() < 1e-2, "{wavering} {pixel:?} {ray}");
                }
            }
        }
    }

    #[test]
    fn the_points_of_the_square_spread_over_the_sphere() {
        let count = 1024;
        let mut sum = Vec3::ZERO;
        for index in 0..count {
            let point = sphere_point(hammersley(index, count));
            assert!((point.length() - 1.0).abs() < TOLERANCE);
            sum += point;
        }
        #[expect(clippy::cast_precision_loss, reason = "a small count")]
        let mean = sum / count as f32;
        assert!(mean.length() < 0.01, "{mean}");
    }

    #[test]
    fn every_ray_is_a_unit_vector_in_the_hemisphere_of_the_normal() {
        let rays_per_pixel = settings().rays_per_pixel;
        for normal in normals() {
            for pixel in [[0, 0], [1, 2], [3, 3], [17, 41]] {
                for ray in 0..rays_per_pixel {
                    for index in 0..TEMPORAL_CYCLE {
                        let direction = ray_direction(normal, pixel, ray, rays_per_pixel, index);
                        assert!((direction.length() - 1.0).abs() < TOLERANCE);
                        assert!(
                            direction.dot(normal) >= 0.0,
                            "{normal} {pixel:?} {ray} {index}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_rays_of_a_square_of_pixels_are_spread_as_the_cosine() {
        // In every frame, over a square of pixels the rays are a Hammersley
        // set taken to the hemisphere: the mean of the cosine to the normal
        // is that of the cosine law, two thirds, and the rays lean no way
        // around it.
        let rays_per_pixel = 4;
        let normal = Vec3::new(0.2, 0.4, 0.9).normalize();
        for index in 0..TEMPORAL_CYCLE {
            let mut cosines = 0.0;
            let mut sum = Vec3::ZERO;
            let mut count = 0.0;
            for y in 0..SKY_RAY_TILE_SIDE {
                for x in 0..SKY_RAY_TILE_SIDE {
                    for ray in 0..rays_per_pixel {
                        let direction = ray_direction(normal, [x, y], ray, rays_per_pixel, index);
                        cosines += direction.dot(normal);
                        sum += direction;
                        count += 1.0;
                    }
                }
            }
            let mean_cosine = cosines / count;
            assert!(
                (mean_cosine - 2.0 / 3.0).abs() < 0.01,
                "{index} {mean_cosine}"
            );
            let lean = (sum / count).reject_from(normal).length();
            assert!(lean < 0.05, "{index} {lean}");
        }
    }

    #[test]
    fn the_first_frame_casts_the_rays_of_the_pattern_of_its_square_alone() {
        let tile = SKY_RAY_TILE_SIDE * SKY_RAY_TILE_SIDE;
        assert_eq!(frame_shift(0), Vec2::ZERO);
        for normal in normals() {
            for pixel in [[0, 0], [1, 2], [17, 41]] {
                for ray in 0..2 {
                    let point =
                        hammersley(ray * tile + tile_place(pixel), 2 * tile) + tile_rotation(pixel);
                    let sum = normal + sphere_point(point - point.floor());
                    let plain = if sum.length() > NORMALISABLE_LENGTH {
                        sum / sum.length()
                    } else {
                        normal
                    };
                    let direction = ray_direction(normal, pixel, ray, 2, 0);
                    assert_eq!(
                        direction.to_array().map(f32::to_bits),
                        plain.to_array().map(f32::to_bits),
                        "{normal} {pixel:?} {ray}"
                    );
                }
            }
        }
    }

    #[test]
    fn over_the_cycle_each_ray_of_a_pixel_takes_distinct_directions_spread_over_its_hemisphere() {
        let rays_per_pixel = 2;
        for normal in normals() {
            for pixel in [[0, 0], [5, 9], [17, 41]] {
                let mut all = Vec::new();
                for ray in 0..rays_per_pixel {
                    let directions: Vec<Vec3> = (0..TEMPORAL_CYCLE)
                        .map(|index| ray_direction(normal, pixel, ray, rays_per_pixel, index))
                        .collect();
                    for (first, direction) in directions.iter().enumerate() {
                        for other in &directions[first + 1..] {
                            assert!(
                                direction.distance(*other) > 0.05,
                                "{normal} {pixel:?} {ray}"
                            );
                        }
                    }
                    all.extend(directions);
                }
                // Together they spread as the cosine: the mean of the cosine
                // to the normal is near two thirds, and they lean no way
                // much.
                #[expect(clippy::cast_precision_loss, reason = "a few rays")]
                let count = all.len() as f32;
                let mean_cosine = all.iter().map(|ray| ray.dot(normal)).sum::<f32>() / count;
                assert!(
                    (mean_cosine - 2.0 / 3.0).abs() < 0.1,
                    "{normal} {pixel:?} {mean_cosine}"
                );
                let lean = (all.iter().copied().sum::<Vec3>() / count)
                    .reject_from(normal)
                    .length();
                assert!(lean < 0.25, "{normal} {pixel:?} {lean}");
            }
        }
    }

    #[test]
    fn the_shifts_of_the_frames_fill_the_unit_square() {
        // Over the cycle, every quarter of the square along each axis holds
        // a shift, and no two shifts are close.
        let shifts: Vec<Vec2> = (0..TEMPORAL_CYCLE).map(frame_shift).collect();
        for axis in 0..2 {
            for quarter in 0..4_u8 {
                let (low, high) = (f32::from(quarter) / 4.0, f32::from(quarter + 1) / 4.0);
                assert!(
                    shifts
                        .iter()
                        .any(|shift| (low..high).contains(&shift[axis])),
                    "{axis} {quarter}"
                );
            }
        }
        for (first, shift) in shifts.iter().enumerate() {
            assert!((0.0..1.0).contains(&shift.x) && (0.0..1.0).contains(&shift.y));
            for other in &shifts[first + 1..] {
                let apart = (*shift - *other).abs();
                let around = apart.min(Vec2::ONE - apart);
                assert!(around.length() > 0.1, "{shift} {other}");
            }
        }
    }

    #[test]
    fn a_pixel_casts_the_same_rays_in_the_same_frame_and_its_neighbours_others() {
        let normal = Vec3::Z;
        let first: Vec<Vec3> = (0..2)
            .map(|ray| ray_direction(normal, [5, 9], ray, 2, 3))
            .collect();
        let again: Vec<Vec3> = (0..2)
            .map(|ray| ray_direction(normal, [5, 9], ray, 2, 3))
            .collect();
        assert_eq!(first, again);
        // The pixel at the same place of the next square turns its pattern
        // otherwise; its neighbour casts others.
        let next_square: Vec<Vec3> = (0..2)
            .map(|ray| ray_direction(normal, [5 + SKY_RAY_TILE_SIDE, 9], ray, 2, 3))
            .collect();
        assert!((next_square[0] - first[0]).length() > TOLERANCE);
        assert_eq!(tile_rotation([4, 8]), tile_rotation([7, 11]));
        assert_ne!(tile_rotation([4, 8]), tile_rotation([8, 8]));
        assert_ne!(tile_rotation([4, 8]), tile_rotation([4, 12]));
        let neighbour = ray_direction(normal, [6, 9], 0, 2, 3);
        assert!((neighbour - first[0]).length() > TOLERANCE);
        let places: Vec<u32> = (0..SKY_RAY_TILE_SIDE)
            .flat_map(|y| (0..SKY_RAY_TILE_SIDE).map(move |x| tile_place([x, y])))
            .collect();
        let mut sorted = places.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), places.len());
    }

    /// A row of pixels on the floor, at `spacing` metres from each other,
    /// three metres below the camera, then `count` more.
    fn floor_row(count: usize, spacing: f32) -> Vec<GuidePoint> {
        (0..count)
            .map(|place| {
                #[expect(clippy::cast_precision_loss, reason = "a few pixels")]
                let along = place as f32 * spacing;
                GuidePoint {
                    position: Vec3::new(along, 5.0, -3.0),
                    normal: Vec3::Z,
                }
            })
            .collect()
    }

    #[test]
    fn the_weights_of_the_blur_add_up_to_one_and_fall_with_distance() {
        let row = floor_row(9, 0.05);
        let weights = blur_weights(&row, &settings());
        assert_eq!(weights.len(), 9);
        assert!((weights.iter().sum::<f32>() - 1.0).abs() < TOLERANCE);
        for side in 0..4 {
            assert!(weights[side] < weights[side + 1]);
            assert!((weights[side] - weights[8 - side]).abs() < TOLERANCE);
        }
    }

    #[test]
    fn the_blur_stops_at_a_step_in_depth() {
        // The pixels past the centre are on a box a metre above the floor.
        let mut row = floor_row(9, 0.05);
        for point in &mut row[5..] {
            point.position.z += 1.0;
        }
        let weights = blur_weights(&row, &settings());
        assert!((weights.iter().sum::<f32>() - 1.0).abs() < TOLERANCE);
        assert!(
            weights[5..].iter().all(|weight| *weight == 0.0),
            "{weights:?}"
        );
        assert!(weights[4] > 0.0);
    }

    #[test]
    fn the_blur_stops_where_the_surface_turns() {
        // The pixels before the centre are on a wall, standing on the line
        // where it meets the floor.
        let mut row = floor_row(9, 0.05);
        for point in &mut row[..4] {
            point.normal = Vec3::X;
        }
        let weights = blur_weights(&row, &settings());
        assert!((weights.iter().sum::<f32>() - 1.0).abs() < TOLERANCE);
        assert!(
            weights[..4].iter().all(|weight| *weight == 0.0),
            "{weights:?}"
        );
        // A slight turn, within the threshold, is still mixed.
        let mut bent = floor_row(9, 0.05);
        bent[0].normal = Vec3::new(
            0.0,
            10.0_f32.to_radians().sin(),
            10.0_f32.to_radians().cos(),
        );
        assert!(blur_weights(&bent, &settings())[0] > 0.0);
    }

    #[test]
    fn the_depth_threshold_grows_with_distance() {
        let centre = GuidePoint {
            position: Vec3::new(0.0, 0.0, -1.0),
            normal: Vec3::Z,
        };
        let raised = |by: f32, at: f32| GuidePoint {
            position: Vec3::new(0.0, 0.0, -1.0) * at + Vec3::Z * by,
            normal: Vec3::Z,
        };
        let far_centre = GuidePoint {
            position: centre.position * 20.0,
            normal: Vec3::Z,
        };
        // Ten centimetres off the plane is an edge a metre away, not twenty.
        assert!(edge_weight(&centre, &raised(0.1, 1.0), &settings()) == 0.0);
        assert!(edge_weight(&far_centre, &raised(0.1, 20.0), &settings()) > 0.0);
    }

    #[test]
    fn half_the_picture_is_traced() {
        let traced = traced_extent(vk::Extent2D {
            width: 1920,
            height: 1081,
        });
        assert_eq!((traced.width, traced.height), (960, 541));
        let tiny = traced_extent(vk::Extent2D {
            width: 1,
            height: 1,
        });
        assert_eq!((tiny.width, tiny.height), (1, 1));
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the values are copied unchanged")]
    fn the_passes_are_given_the_settings() {
        let values = constants(
            &settings(),
            vk::Extent2D {
                width: 960,
                height: 540,
            },
            SKY_BLUR_DOWN,
            (Vec3::new(1.0, -2.0, 3.0), Some(Vec3::new(0.5, 0.0, -0.25))),
        );
        assert_eq!(values.tracing[0], 10.0);
        assert_eq!(values.camera_offset, [1.0, -2.0, 3.0, 0.0]);
        assert_eq!(values.history, [0.5, 0.0, -0.25, 16.0]);
        assert!((values.tracing[3] - 30.0_f32.to_radians().cos()).abs() < TOLERANCE);
        assert_eq!(values.blur[0], 0.03);
        assert_eq!(values.blur[1], 2.0);
        assert_eq!(values.rays_per_pixel, 2);
        assert_eq!(values.blur_radius, 4);
        assert_eq!(values.flags, SKY_BLUR_DOWN);
        assert_eq!((values.traced_width, values.traced_height), (960, 540));
        let restarted = constants(
            &settings(),
            vk::Extent2D {
                width: 960,
                height: 540,
            },
            0,
            (Vec3::ZERO, None),
        );
        assert_eq!(restarted.flags, SKY_HISTORY_RESTARTS);
        assert_eq!(restarted.history, [0.0, 0.0, 0.0, 16.0]);
    }

    #[test]
    fn the_history_gathers_the_rays_of_the_cycle_then_follows_them_by_a_sixteenth() {
        let settings = settings();
        // A pixel whose rays meet nothing in a share that changes from
        // frame to frame of the cycle, as the pattern turns.
        let shares: Vec<f32> = (0..TEMPORAL_CYCLE)
            .map(|index| if index % 4 == 0 { 1.0 } else { 0.25 })
            .collect();
        #[expect(
            clippy::cast_precision_loss,
            reason = "a cycle of sixteen frames, which a float holds exactly"
        )]
        let mean = shares.iter().sum::<f32>() / shares.len() as f32;
        // A surface just uncovered takes its rays alone.
        let mut kept = gathered(shares[0], (0.0, 0.0), settings.history_frames);
        assert_eq!(kept, (shares[0], 1.0));
        for share in &shares[1..] {
            kept = gathered(*share, kept, settings.history_frames);
        }
        // Over the cycle it is the mean of its frames.
        assert!((kept.0 - mean).abs() < TOLERANCE, "{kept:?} {mean}");
        assert!((kept.1 - 16.0).abs() < TOLERANCE, "{kept:?}");
        // Then each frame weighs a sixteenth: it stays near the mean,
        // moving by a sixteenth of each frame's difference from it.
        for share in shares.iter().cycle().take(4 * shares.len()) {
            let before = kept.0;
            kept = gathered(*share, kept, settings.history_frames);
            assert!(((kept.0 - before) - (share - before) / 16.0).abs() < TOLERANCE);
            assert!((kept.0 - mean).abs() < 0.1, "{kept:?} {mean}");
        }
        assert!((kept.1 - 16.0).abs() < TOLERANCE, "{kept:?}");
        // One frame of history keeps none.
        assert_eq!(gathered(0.25, (1.0, 16.0), 1), (0.25, 1.0));
    }

    #[test]
    fn a_traced_pixel_finds_where_it_was_by_the_motion_of_its_picture_pixel() {
        let extent = vk::Extent2D {
            width: 1920,
            height: 1080,
        };
        let still = previous_place([100, 50], Vec2::ZERO, extent);
        assert!(
            (still - Vec2::new(100.0, 50.0)).length() < TOLERANCE,
            "{still}"
        );
        // Two pixels of the picture to the left and one up are one traced
        // pixel and a half.
        let moved = previous_place([100, 50], Vec2::new(-2.0 / 1920.0, -1.0 / 1080.0), extent);
        assert!(
            (moved - Vec2::new(99.0, 49.5)).length() < TOLERANCE,
            "{moved}"
        );
        // Its four neighbours there weigh as much as one, the nearest most.
        let corners = history_corners(moved);
        let total: f32 = corners.iter().map(|(_, weight)| weight).sum();
        assert!((total - 1.0).abs() < TOLERANCE);
        assert_eq!(corners[0].0, [99, 49]);
        assert!((corners[0].1 - 0.5).abs() < TOLERANCE && (corners[2].1 - 0.5).abs() < TOLERANCE);
        assert!(corners[1].1.abs() < TOLERANCE && corners[3].1.abs() < TOLERANCE);
    }

    #[test]
    fn the_history_is_kept_on_the_same_surface_and_dropped_on_another() {
        let settings = settings();
        // A wall 5 m ahead, the camera stepped 10 cm towards it since the
        // previous frame: it stood 5.1 m from that camera.
        let (position, normal) = (Vec3::new(0.0, 5.0, 0.0), -Vec3::Y);
        let forward = Vec3::new(0.0, 0.1, 0.0);
        let wall = KeptGuide {
            normal,
            distance: 5.1,
        };
        assert!(is_same_surface(
            &wall,
            (position, normal),
            forward,
            &settings
        ));
        // A crate 1 m before the wall stood there, now moved away.
        let crate_face = KeptGuide {
            normal,
            distance: 4.1,
        };
        assert!(!is_same_surface(
            &crate_face,
            (position, normal),
            forward,
            &settings
        ));
        // The floor that met the wall there, turned a quarter.
        let floor = KeptGuide {
            normal: Vec3::Z,
            distance: 5.1,
        };
        assert!(!is_same_surface(
            &floor,
            (position, normal),
            forward,
            &settings
        ));
        // The sky showed there.
        let sky = KeptGuide {
            normal,
            distance: 0.0,
        };
        assert!(!is_same_surface(
            &sky,
            (position, normal),
            forward,
            &settings
        ));
        // A floor seen at a grazing angle 20 m away: a step of a traced
        // pixel along it changes the distance more than the threshold, but
        // stays in its plane.
        let grazing = Vec3::new(0.0, 20.0, -0.5);
        let ground = KeptGuide {
            normal: Vec3::Z,
            distance: grazing.length() * 1.05,
        };
        assert!(is_same_surface(
            &ground,
            (grazing, Vec3::Z),
            Vec3::ZERO,
            &settings
        ));
    }
}
