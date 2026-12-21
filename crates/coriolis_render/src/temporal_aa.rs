//! The temporal anti-aliasing, our own as Unreal's: each frame is drawn
//! with the camera shifted by a fraction of a pixel, a new shift in each
//! frame of [`TEMPORAL_CYCLE`], along the Halton sequence of bases 2 and 3,
//! and mixed with the picture of the frames before it, its history. Edges
//! and fine detail come out smooth, and what changes from frame to frame on
//! purpose (the dither of fades, the shadow filter, the rays of sky
//! occlusion) is averaged. It is sharp in motion at the price of a slight
//! shimmer, as decided with the owner.
//!
//! The geometry passes write, for each pixel, where its surface was in the
//! previous frame: the camera's motion, from the previous frame's
//! projection, and for each instance that moves its previous placement,
//! kept by the renderer from one frame to the next. The sky moves by the
//! turn of the camera alone. Two passes follow the lighting and the glass,
//! before exposure and bloom: the resolve reprojects the history through a
//! Catmull-Rom filter, brings it to the pre-exposure of the frame, clips it
//! to the colours around each pixel by their variance in `YCoCg`, and mixes
//! it with the new frame as tone mapped (Karis 2014), taking the new frame
//! alone where the reprojection leaves the screen or finds another surface;
//! the sharpening then brings the picture to the scene colour.
//!
//! The history restarts, the frame drawn as if there were none, after a
//! frame drawn without the anti-aliasing, in another view, at another size,
//! after a cut of the camera or when the program asks for it.
//!
//! The graphics card applies these rules in `shaders/temporal_aa.slang` and
//! `shaders/motion.slang`. They are written here too, in the same terms, so
//! that they are tested without a graphics card. A change to one side is a
//! change to the other.

use std::sync::Arc;

use ash::vk;
use coriolis_core::math::{Mat3, Mat4, Vec2, Vec3, Vec4};

use crate::error::RenderError;
use crate::gbuffer::SCENE_COLOUR_FORMAT;
use crate::gpu::Gpu;
use crate::interface::{
    FRAME_SET, MotionRecord, TEMPORAL_AA_GROUP_SIDE, TEMPORAL_AA_SET, TEMPORAL_HISTORY_BINDING,
    TEMPORAL_RESOLVED_BINDING, TEMPORAL_RESTARTS, TEMPORAL_SCENE_COLOUR_BINDING,
    TEMPORAL_VARIANCE_HISTORY_BINDING, TEMPORAL_VARIANCE_RESOLVED_BINDING, TemporalAaConstants,
};
use crate::pipeline::{create_compute_pipeline, size_as_u32};
use crate::projection::pixels_as_f32;
use crate::renderer::{DebugView, Frame};
use crate::scene::MeshHandle;
use crate::temporal::{STILL_RAMP_FRAMES, TEMPORAL_CYCLE, TemporalAaSettings, next_temporal_index};
use crate::texture::{
    GpuImage, ImageDescription, ImageKind, LayoutChange, change_layout, subresource_range,
};

/// Compiled stages of `shaders/temporal_aa.slang`, in the order they run.
const RESOLVE_SHADER: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/temporal_resolve.comp.spv"));
const SHARPEN_SHADER: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/temporal_sharpen.comp.spv"));

/// The base of the radical inverse that shifts the camera across the
/// screen.
const JITTER_BASE_ACROSS: u32 = 2;

/// The base of the radical inverse that shifts the camera down the screen.
const JITTER_BASE_DOWN: u32 = 3;

/// What a point of the unit square is moved by to be a shift around the
/// centre of a pixel, within half a pixel each way.
const HALF_PIXEL: f32 = 0.5;

/// What takes a share of the screen to normalised screen coordinates, from
/// -1 to 1, about its centre, and the share of that centre.
const NDC_PER_SHARE: f32 = 2.0;
const CENTRE_SHARE: f32 = 0.5;

/// How far the camera may move in one frame, in metres, before the frame is
/// taken for a cut, as when the program switches from one camera to another
/// or brings the camera back to its start: farther than anything a camera
/// follows moves in a frame. A cut restarts the history.
pub(crate) const CAMERA_CUT_DISTANCE: f32 = 2.0;

/// The share of its distance from the camera by which a surface may seem to
/// have come nearer or gone farther since the previous frame before the
/// history at its pixel is taken for that of another surface: an object
/// that moved away and uncovered it, or one that came in front. Within it,
/// the shift of the camera and what moves at the speed of a character.
pub(crate) const DISOCCLUSION_TOLERANCE: f32 = 0.25;

/// The parameter of Keys's cubic that makes it Catmull-Rom's spline, the
/// filter the history is read through.
const CATMULL_ROM: f32 = -0.5;

/// The smallest spread of the box the history is pulled into, as
/// `temporal_aa.slang` holds it.
const SMALLEST_SPREAD: f32 = 1e-6;

/// The smallest determinant of the axes of a placement that can be undone
/// to find where a point of an instance was: below it, the instance is
/// flattened and only its move is taken.
const SMALLEST_DETERMINANT: f32 = 1e-12;

/// Number of images of the history: the one the previous frame left, read,
/// and the one this frame leaves, written; they swap after each frame.
const HISTORY_COUNT: usize = 2;

/// Format of the history: the light of the scene colour, then the distance
/// from the camera of what each pixel showed.
const HISTORY_FORMAT: vk::Format = SCENE_COLOUR_FORMAT;

/// Format of how much each pixel of the history varies from frame to frame:
/// the variance of its luma, then for how many frames it has stood still,
/// half floats.
pub(crate) const VARIANCE_FORMAT: vk::Format = vk::Format::R16G16_SFLOAT;

/// Motion below which a pixel is still, in pixels: its history may then
/// stray as far as the pixel varies from frame to frame.
pub(crate) const STILL_MOTION_PIXELS: f32 = 0.1;

/// Motion from which a pixel moves fully, in pixels: its history is then
/// held to the colours around it alone, as with no variance kept. Between
/// the two, it strays less and less.
pub(crate) const MOVING_MOTION_PIXELS: f32 = 0.5;

/// Layout the history stays in: written by one frame, read by the next.
const HISTORY_LAYOUT: vk::ImageLayout = vk::ImageLayout::GENERAL;

/// Number of descriptor sets of the layout of the passes: the frame set and
/// their own.
const SET_COUNT: usize = 2;

/// Images of the history just created, about to be written.
const CREATED: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: HISTORY_LAYOUT,
    source_access: vk::AccessFlags::empty(),
    destination_access: vk::AccessFlags::SHADER_WRITE,
    source_stage: vk::PipelineStageFlags::TOP_OF_PIPE,
    destination_stage: vk::PipelineStageFlags::COMPUTE_SHADER,
};

/// Stages that read the scene colour once the passes leave it: the passes
/// after the lighting and the present pass.
const SCENE_COLOUR_READERS: vk::PipelineStageFlags = vk::PipelineStageFlags::from_raw(
    vk::PipelineStageFlags::COMPUTE_SHADER.as_raw()
        | vk::PipelineStageFlags::FRAGMENT_SHADER.as_raw(),
);

/// Scene colour read by the resolve, about to be written by the sharpening.
const SCENE_COLOUR_TO_SHARPENED: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
    new_layout: HISTORY_LAYOUT,
    source_access: vk::AccessFlags::SHADER_READ,
    destination_access: vk::AccessFlags::SHADER_WRITE,
    source_stage: vk::PipelineStageFlags::COMPUTE_SHADER,
    destination_stage: vk::PipelineStageFlags::COMPUTE_SHADER,
};

/// Scene colour written by the sharpening, about to be read by the passes
/// after the lighting, as the glass leaves it without the anti-aliasing.
const SHARPENED_TO_POST: LayoutChange = LayoutChange {
    old_layout: HISTORY_LAYOUT,
    new_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
    source_access: vk::AccessFlags::SHADER_WRITE,
    destination_access: vk::AccessFlags::SHADER_READ,
    source_stage: vk::PipelineStageFlags::COMPUTE_SHADER,
    destination_stage: SCENE_COLOUR_READERS,
};

/// The radical inverse of `index` in `base`: its digits mirrored about the
/// point, a share from 0 to 1.
#[must_use]
pub fn radical_inverse(index: u32, base: u32) -> f32 {
    let base = f64::from(base.max(JITTER_BASE_ACROSS));
    let mut rest = f64::from(index);
    let mut inverse = 0.0;
    let mut digit_share = 1.0 / base;
    while rest >= 1.0 {
        let digit = rest % base;
        inverse += digit * digit_share;
        rest = (rest - digit) / base;
        digit_share /= base;
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a share from 0 to 1, which a float holds to its precision"
    )]
    let inverse = inverse as f32;
    inverse
}

/// The shift of the camera in frame `temporal_index` of the cycle, in
/// pixels towards the right and the bottom, within half a pixel each way:
/// the point of the Halton sequence of bases 2 and 3 after it, the first,
/// at the corner of the pixel, skipped as Unreal does.
#[must_use]
pub fn jitter(temporal_index: u32) -> Vec2 {
    let index = temporal_index % TEMPORAL_CYCLE + 1;
    Vec2::new(
        radical_inverse(index, JITTER_BASE_ACROSS),
        radical_inverse(index, JITTER_BASE_DOWN),
    ) - HALF_PIXEL
}

/// The share of the width and the height of a picture of `extent` that
/// `pixels` make.
#[must_use]
pub fn screen_share(pixels: Vec2, extent: vk::Extent2D) -> Vec2 {
    pixels / Vec2::new(pixels_as_f32(extent.width), pixels_as_f32(extent.height))
}

/// `clip_from_camera_relative` with the picture shifted by `shift`, a share
/// of the screen towards the right and the bottom: every point lands that
/// far from where it would, whatever its distance.
#[must_use]
pub fn shifted(clip_from_camera_relative: Mat4, shift: Vec2) -> Mat4 {
    Mat4::from_translation((shift * NDC_PER_SHARE).extend(0.0)) * clip_from_camera_relative
}

/// The share of the screen of a point of clip space.
fn share_of(clip: Vec4) -> Vec2 {
    (clip.truncate().truncate() / clip.w + 1.0) * CENTRE_SHARE
}

/// Where the point seen at `share` of the screen, at `depth`, was on the
/// screen of the previous frame, as a share of it, the camera having moved
/// as `previous_clip_from_camera_relative` says and nothing else: the rule
/// of `camera_motion` in `motion.slang`. A depth of zero, the sky, moves by
/// the turn of the camera alone.
#[must_use]
pub fn previous_share(
    camera_relative_from_clip: Mat4,
    previous_clip_from_camera_relative: Mat4,
    share: Vec2,
    depth: f32,
) -> Vec2 {
    let ndc = (share - CENTRE_SHARE) * NDC_PER_SHARE;
    let point = camera_relative_from_clip * Vec4::new(ndc.x, ndc.y, depth, 1.0);
    share_of(previous_clip_from_camera_relative * point)
}

/// The motion the geometry passes write for a surface seen at `share` of a
/// frame shifted by `jitter_share`, which stood at `previous_clip` in the
/// clip space of the previous frame: from where it is, the shift left out,
/// to where it was, in shares of the screen. The rule of `screen_motion` in
/// `motion.slang`.
#[must_use]
pub fn screen_motion(share: Vec2, jitter_share: Vec2, previous_clip: Vec4) -> Vec2 {
    share_of(previous_clip) - (share - jitter_share)
}

/// Where an instance now placed by `current` was when placed by
/// `previous`, as the geometry passes read it for a camera at
/// `camera_position`: what takes a point of the instance as it is now,
/// relative to the camera, to the same point as it was, still relative to
/// the camera. An instance that did not move keeps every point where it
/// is; one flattened to nothing is only moved.
#[must_use]
pub(crate) fn motion_record(previous: Mat4, current: Mat4, camera_position: Vec3) -> MotionRecord {
    let current_axes = Mat3::from_mat4(current);
    let linear = if previous == current || current_axes.determinant().abs() <= SMALLEST_DETERMINANT
    {
        Mat3::IDENTITY
    } else {
        Mat3::from_mat4(previous) * current_axes.inverse()
    };
    let relative = |placement: Mat4| placement.w_axis.truncate() - camera_position;
    let offset = relative(previous) - linear * relative(current);
    MotionRecord {
        x_axis: linear.x_axis.extend(0.0).to_array(),
        y_axis: linear.y_axis.extend(0.0).to_array(),
        z_axis: linear.z_axis.extend(0.0).to_array(),
        offset: offset.extend(0.0).to_array(),
    }
}

/// What the renderer keeps of the latest frame it drew, for the next one
/// to find where each surface was and whether to mix in its history.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DrawnFrame {
    /// Where its camera was in the world.
    pub(crate) camera_position: Vec3,
    /// Its projection of positions relative to its camera, without the
    /// shift of its camera.
    pub(crate) clip_from_camera_relative: Mat4,
    /// What it showed.
    pub(crate) view: DebugView,
    /// Which of the renderer's outputs it was drawn to: another size is
    /// another output.
    pub(crate) output_generation: u64,
    /// What its light was multiplied by.
    pub(crate) pre_exposure: f32,
    /// Whether the temporal anti-aliasing mixed it, leaving a history.
    pub(crate) left_history: bool,
}

/// The latest frame drawn, `drawn`, when the next one, its camera at
/// `camera_position`, drawn to the output of `output_generation`, follows on
/// from it; none after a resize, or a cut of the camera, farther than
/// [`CAMERA_CUT_DISTANCE`] in one frame: the next frame then has no previous
/// frame to find its surfaces in.
#[must_use]
pub(crate) fn followed(
    drawn: Option<DrawnFrame>,
    camera_position: Vec3,
    output_generation: u64,
) -> Option<DrawnFrame> {
    drawn.filter(|drawn| {
        drawn.output_generation == output_generation
            && drawn.camera_position.distance(camera_position) <= CAMERA_CUT_DISTANCE
    })
}

/// Whether a frame that shows `view` and follows on from `followed` mixes in
/// the history that frame left: only when it left one, showing the same.
#[must_use]
pub(crate) fn keeps_history(followed: Option<&DrawnFrame>, view: DebugView) -> bool {
    followed.is_some_and(|drawn| drawn.left_history && drawn.view == view)
}

/// The image of the history written by the frame after one that wrote the
/// image of place `written`: the other.
#[must_use]
pub(crate) fn next_history(written: usize) -> usize {
    (written + 1) % HISTORY_COUNT
}

/// What the history drawn at the pre-exposure `previous` is multiplied by
/// to be at `pre_exposure`.
#[must_use]
pub fn history_scale(pre_exposure: f32, previous: f32) -> f32 {
    if previous > 0.0 {
        pre_exposure / previous
    } else {
        1.0
    }
}

/// The history pulled towards `mean` until it lies within `spread` of it
/// along each axis; a history inside stays as it is. The rule of `clipped`
/// in `temporal_aa.slang`.
#[must_use]
pub fn clipped(history: Vec3, mean: Vec3, spread: Vec3) -> Vec3 {
    let offset = history - mean;
    let farthest = (offset.abs() / spread.max(Vec3::splat(SMALLEST_SPREAD))).max_element();
    if farthest > 1.0 {
        mean + offset / farthest
    } else {
        history
    }
}

/// How still a pixel that moved `motion_pixels` is: 1 below
/// [`STILL_MOTION_PIXELS`], 0 from [`MOVING_MOTION_PIXELS`], in a straight
/// line between. The rule of `stillness` in `temporal_aa.slang`.
#[must_use]
pub fn stillness(motion_pixels: f32) -> f32 {
    1.0 - ((motion_pixels - STILL_MOTION_PIXELS) / (MOVING_MOTION_PIXELS - STILL_MOTION_PIXELS))
        .clamp(0.0, 1.0)
}

/// How far the history may stray from the mean of the colours around a
/// pixel along each axis of `YCoCg`: `history_spread` of their
/// `spatial_deviation`, or for a pixel of `stillness` above 0, as far as
/// `still_history_spread` of how it varies from frame to frame,
/// `temporal_deviation`, when that is wider.
#[must_use]
pub fn widened_spread(
    (spatial_deviation, history_spread): (Vec3, f32),
    (temporal_deviation, still_history_spread): (f32, f32),
    stillness: f32,
) -> Vec3 {
    (spatial_deviation * history_spread).max(Vec3::splat(
        temporal_deviation * still_history_spread * stillness,
    ))
}

/// The variance of the luma of a pixel once a new frame is mixed in with
/// `current_frame_weight`: that of the history, `variance`, and the square
/// of how far the new luma, `current`, lies from the history's, `kept`,
/// mixed as the colours are; all of it for a pixel of `stillness` 1, less
/// as it moves, none once it moves fully. What passes over a pixel, or the
/// pixel over it, changes it at once, which is no flicker: kept, it would
/// widen the history of the pixel once still and leave a trail of what
/// passed. The rule of `next_variance` in `temporal_aa.slang`.
#[must_use]
pub fn next_variance(
    variance: f32,
    (kept, current): (f32, f32),
    current_frame_weight: f32,
    stillness: f32,
) -> f32 {
    let offset = current - kept;
    (1.0 - current_frame_weight) * (variance + current_frame_weight * offset * offset) * stillness
}

/// For how many frames a pixel has stood still once this frame is mixed
/// in, up to [`STILL_RAMP_FRAMES`]: one more than `previous` for a pixel of
/// `stillness` 1, less as it moves, none once it moves fully or when its
/// history is thrown out or held to the colours around it (`kept` false).
/// The rule of `next_still_frames` in `temporal_aa.slang`.
#[must_use]
pub fn next_still_frames(previous: f32, stillness: f32, kept: bool) -> f32 {
    if kept {
        ((previous + 1.0) * stillness).min(STILL_RAMP_FRAMES)
    } else {
        0.0
    }
}

/// The share of the new frame in a pixel that has stood still for
/// `still_frames`: from `current_frame_weight` when it starts to stand
/// still down to `still_frame_weight` after [`STILL_RAMP_FRAMES`], in a
/// straight line. The rule of `frame_weight` in `temporal_aa.slang`.
#[must_use]
pub fn frame_weight(settings: &TemporalAaSettings, still_frames: f32) -> f32 {
    let share = (still_frames / STILL_RAMP_FRAMES).clamp(0.0, 1.0);
    share.mul_add(
        settings.still_frame_weight - settings.current_frame_weight,
        settings.current_frame_weight,
    )
}

/// What the variance of the tone-mapped luma of the history is multiplied
/// by once its light is multiplied by `scale`, the luminance of that light
/// now being `luminance`: the square of the slope of the tone mapping
/// between the two. The rule of `variance_scale` in `temporal_aa.slang`.
#[must_use]
pub fn variance_scale(scale: f32, luminance: f32) -> f32 {
    let before = 1.0 + luminance / scale;
    let slope = scale * before * before / ((1.0 + luminance) * (1.0 + luminance));
    slope * slope
}

/// The weight Keys's cubic gives a texel at `distance` texels from the
/// point sampled: the rule of `keys_weight` in `temporal_aa.slang`.
#[must_use]
pub fn keys_weight(distance: f32) -> f32 {
    let x = distance.abs();
    let a = CATMULL_ROM;
    if x <= 1.0 {
        ((a + 2.0) * x - (a + 3.0)) * x * x + 1.0
    } else {
        ((a * x - 5.0 * a) * x + 8.0 * a) * x - 4.0 * a
    }
}

/// The weights Catmull-Rom's filter gives the four texels in a row around
/// a point `offset` texels, from 0 to 1, past the centre of the second.
#[must_use]
pub fn catmull_rom_weights(offset: f32) -> [f32; 4] {
    [
        keys_weight(1.0 + offset),
        keys_weight(offset),
        keys_weight(1.0 - offset),
        keys_weight(2.0 - offset),
    ]
}

/// The values the passes are given: the server's `settings`, what the
/// history is multiplied by, how far the camera moved since the previous
/// frame, and whether the frame keeps nothing of the history.
pub(crate) fn constants(
    settings: &TemporalAaSettings,
    history_scale: f32,
    camera_motion: Vec3,
    keeps_history: bool,
) -> TemporalAaConstants {
    TemporalAaConstants {
        mixing: [
            settings.current_frame_weight,
            settings.sharpening,
            settings.history_spread,
            history_scale,
        ],
        camera_motion: camera_motion.extend(DISOCCLUSION_TOLERANCE).to_array(),
        flags: if keeps_history { 0 } else { TEMPORAL_RESTARTS },
        still_history_spread: settings.still_history_spread,
        still_motion_pixels: STILL_MOTION_PIXELS,
        moving_motion_pixels: MOVING_MOTION_PIXELS,
        still_mixing: [settings.still_frame_weight, STILL_RAMP_FRAMES, 0.0, 0.0],
    }
}

/// How the temporal anti-aliasing mixes one frame with its history.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Mixing {
    /// The server's values.
    pub(crate) settings: TemporalAaSettings,
    /// Whether it mixes in the history the previous frame left; otherwise
    /// it is drawn as if there were none.
    pub(crate) keeps_history: bool,
    /// How far the camera moved since the previous frame, in metres.
    pub(crate) camera_motion: Vec3,
    /// What the light of the previous frame was multiplied by.
    pub(crate) previous_pre_exposure: f32,
}

/// Where a frame is drawn from, and where its surfaces were in the frame
/// before it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FrameMotion {
    /// Which frame of the temporal cycle it is; 0 without the temporal
    /// anti-aliasing.
    pub(crate) temporal_index: u32,
    /// The shift of the camera, in shares of the width and the height of
    /// the picture.
    pub(crate) jitter_share: Vec2,
    /// The projection of positions relative to the camera, without the
    /// shift.
    pub(crate) unshifted_clip_from_camera_relative: Mat4,
    /// Takes a position relative to the camera to the clip space of the
    /// previous frame, without its shift.
    pub(crate) previous_clip_from_camera_relative: Mat4,
    /// Where each instance that moves was in the previous frame, in the
    /// order of the frame's.
    pub(crate) moving: Vec<MotionRecord>,
    /// How the temporal anti-aliasing mixes the frame, when it is on.
    pub(crate) mixing: Option<Mixing>,
}

impl FrameMotion {
    /// The projection the scene is drawn through: the camera shifted.
    #[must_use]
    pub(crate) fn clip_from_camera_relative(&self) -> Mat4 {
        shifted(self.unshifted_clip_from_camera_relative, self.jitter_share)
    }

    /// How far the camera moved since the previous frame, when the frame
    /// follows on from it with the temporal anti-aliasing on: what the
    /// other histories, kept only then, reproject theirs by.
    #[must_use]
    pub(crate) fn kept_camera_motion(&self) -> Option<Vec3> {
        self.mixing
            .filter(|mixing| mixing.keeps_history)
            .map(|mixing| mixing.camera_motion)
    }
}

/// The images of the history for pictures of one size.
struct History {
    /// The light of each pixel and its distance.
    colours: [GpuImage; HISTORY_COUNT],
    /// How much each pixel varies from frame to frame.
    variances: [GpuImage; HISTORY_COUNT],
    extent: vk::Extent2D,
}

/// The passes of the temporal anti-aliasing and their history.
pub(crate) struct TemporalAa {
    gpu: Arc<Gpu>,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    resolve: vk::Pipeline,
    sharpen: vk::Pipeline,
    /// Reads the history: filtered, clamped to its edges.
    sampler: vk::Sampler,
    descriptor_pool: vk::DescriptorPool,
    /// One set per image of the history, the one it writes: it reads the
    /// other.
    sets: Vec<vk::DescriptorSet>,
    /// The history, once there is a picture to draw.
    history: Option<History>,
    /// The latest frame drawn, for the next to find where its surfaces
    /// were; none before the first and after a restart.
    drawn: Option<DrawnFrame>,
    /// The instances that moved in that frame, by mesh and placement, in
    /// their order.
    drawn_moving: Vec<(MeshHandle, Mat4)>,
    /// The image of the history the latest frame mixed wrote.
    written: usize,
    /// Which frame of the temporal cycle the next frame drawn with the
    /// temporal anti-aliasing is.
    temporal_index: u32,
    /// The values of the frame being recorded and the image of the history
    /// it writes, when it mixes.
    recording: Option<(TemporalAaConstants, usize)>,
    /// What the light of the frame being recorded is multiplied by.
    pre_exposure: f32,
}

impl TemporalAa {
    /// Builds the passes, which read the frame set of `frame_set_layout`.
    pub(crate) fn new(
        gpu: &Arc<Gpu>,
        frame_set_layout: vk::DescriptorSetLayout,
    ) -> Result<Self, RenderError> {
        let mut passes = Self {
            gpu: Arc::clone(gpu),
            set_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            resolve: vk::Pipeline::null(),
            sharpen: vk::Pipeline::null(),
            sampler: vk::Sampler::null(),
            descriptor_pool: vk::DescriptorPool::null(),
            sets: Vec::new(),
            history: None,
            drawn: None,
            drawn_moving: Vec::new(),
            written: 0,
            temporal_index: 0,
            recording: None,
            pre_exposure: 0.0,
        };
        passes.create_pipelines(frame_set_layout)?;
        passes.create_sets()?;
        Ok(passes)
    }

    /// Starts afresh: the next frame keeps nothing of those before it and
    /// is the first of the cycle.
    pub(crate) fn restart(&mut self) {
        self.drawn = None;
        self.drawn_moving.clear();
        self.temporal_index = 0;
    }

    /// Where `frame` is drawn from, through `unshifted_clip_from_camera_relative`
    /// to a picture of `extent` of the output of `output_generation`, and
    /// where its surfaces were in the frame before. The view of motion is
    /// drawn without the temporal anti-aliasing, to show the motion of each
    /// frame as it is.
    pub(crate) fn prepare(
        &self,
        frame: &Frame<'_>,
        unshifted_clip_from_camera_relative: Mat4,
        (extent, output_generation): (vk::Extent2D, u64),
    ) -> FrameMotion {
        let settings = frame
            .temporal_aa
            .filter(|_| frame.view != DebugView::MotionVectors);
        let temporal_index = if settings.is_some() {
            self.temporal_index
        } else {
            0
        };
        let jitter_share = if settings.is_some() {
            screen_share(jitter(temporal_index), extent)
        } else {
            Vec2::ZERO
        };
        let camera = frame.camera.position;
        let previous = followed(self.drawn, camera, output_generation);
        let camera_motion = previous.map_or(Vec3::ZERO, |drawn| camera - drawn.camera_position);
        let previous_moving: &[(MeshHandle, Mat4)] = if previous.is_some() {
            &self.drawn_moving
        } else {
            &[]
        };
        let moving = frame
            .moving
            .iter()
            .enumerate()
            .map(|(place, instance)| {
                let was = previous_moving
                    .get(place)
                    .filter(|(mesh, _)| *mesh == instance.mesh)
                    .map_or(instance.world_from_local, |(_, placement)| *placement);
                motion_record(was, instance.world_from_local, camera)
            })
            .collect();
        FrameMotion {
            temporal_index,
            jitter_share,
            unshifted_clip_from_camera_relative,
            previous_clip_from_camera_relative: previous
                .map_or(unshifted_clip_from_camera_relative, |drawn| {
                    drawn.clip_from_camera_relative * Mat4::from_translation(camera_motion)
                }),
            moving,
            mixing: settings.map(|settings| Mixing {
                settings,
                keeps_history: keeps_history(previous.as_ref(), frame.view),
                camera_motion,
                previous_pre_exposure: previous.map_or(0.0, |drawn| drawn.pre_exposure),
            }),
        }
    }

    /// Begins the frame being recorded, mixed as `mixing` says, its light
    /// multiplied by `pre_exposure`.
    pub(crate) fn begin(&mut self, mixing: Option<&Mixing>, pre_exposure: f32) {
        self.pre_exposure = pre_exposure;
        self.recording = mixing.map(|mixing| {
            (
                constants(
                    &mixing.settings,
                    history_scale(pre_exposure, mixing.previous_pre_exposure),
                    mixing.camera_motion,
                    mixing.keeps_history,
                ),
                next_history(self.written),
            )
        });
    }

    /// Keeps what the next frame needs of `frame`, drawn as `motion` says to
    /// the output of `output_generation`, once it is submitted.
    pub(crate) fn finish(
        &mut self,
        frame: &Frame<'_>,
        motion: &FrameMotion,
        output_generation: u64,
    ) {
        let recording = self.recording.take();
        if let Some((_, written)) = recording {
            self.temporal_index = next_temporal_index(self.temporal_index);
            self.written = written;
        }
        self.drawn = Some(DrawnFrame {
            camera_position: frame.camera.position,
            clip_from_camera_relative: motion.unshifted_clip_from_camera_relative,
            view: frame.view,
            output_generation,
            pre_exposure: self.pre_exposure,
            left_history: recording.is_some(),
        });
        self.drawn_moving.clear();
        self.drawn_moving.extend(
            frame
                .moving
                .iter()
                .map(|instance| (instance.mesh, instance.world_from_local)),
        );
    }

    fn create_pipelines(
        &mut self,
        frame_set_layout: vk::DescriptorSetLayout,
    ) -> Result<(), RenderError> {
        let binding = |place: u32, descriptor_type: vk::DescriptorType| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(place)
                .descriptor_type(descriptor_type)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        };
        let storage = vk::DescriptorType::STORAGE_IMAGE;
        let sampled = vk::DescriptorType::COMBINED_IMAGE_SAMPLER;
        let bindings = [
            binding(TEMPORAL_HISTORY_BINDING, sampled),
            binding(TEMPORAL_RESOLVED_BINDING, storage),
            binding(TEMPORAL_SCENE_COLOUR_BINDING, storage),
            binding(TEMPORAL_VARIANCE_HISTORY_BINDING, sampled),
            binding(TEMPORAL_VARIANCE_RESOLVED_BINDING, storage),
        ];
        let set_layout_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        let push_constants = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::COMPUTE)
            .size(size_as_u32::<TemporalAaConstants>()?)];
        let sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE);
        let device = &self.gpu.device;
        // SAFETY: the device is alive and every structure given to it lives
        // until the call it is given to returns. Each object is stored as
        // soon as it exists, so a later failure still destroys it on drop.
        unsafe {
            self.set_layout = device.create_descriptor_set_layout(&set_layout_info, None)?;
            let mut set_layouts = [vk::DescriptorSetLayout::null(); SET_COUNT];
            set_layouts[FRAME_SET as usize] = frame_set_layout;
            set_layouts[TEMPORAL_AA_SET as usize] = self.set_layout;
            let layout_info = vk::PipelineLayoutCreateInfo::default()
                .set_layouts(&set_layouts)
                .push_constant_ranges(&push_constants);
            self.layout = device.create_pipeline_layout(&layout_info, None)?;
            self.sampler = device.create_sampler(&sampler_info, None)?;
        }
        self.resolve = create_compute_pipeline(&self.gpu, self.layout, RESOLVE_SHADER)?;
        self.sharpen = create_compute_pipeline(&self.gpu, self.layout, SHARPEN_SHADER)?;
        Ok(())
    }

    fn create_sets(&mut self) -> Result<(), RenderError> {
        /// Sampled images of a set: the history read and its variance.
        const SAMPLED_PER_SET: u32 = 2;
        /// Storage images of a set: the history written, its variance and
        /// the scene colour.
        const IMAGES_PER_SET: u32 = 3;
        let set_count = u32::try_from(HISTORY_COUNT).map_err(|_| RenderError::ResourceTooLarge)?;
        let pool_sizes = [
            (vk::DescriptorType::COMBINED_IMAGE_SAMPLER, SAMPLED_PER_SET),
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
        let layouts = [self.set_layout; HISTORY_COUNT];
        let device = &self.gpu.device;
        // SAFETY: the device is alive, the pool has room for one set per
        // image of the history, and the pool is stored as soon as it
        // exists, so a later failure still destroys it on drop.
        unsafe {
            self.descriptor_pool = device.create_descriptor_pool(&pool_info, None)?;
            let allocate_info = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(self.descriptor_pool)
                .set_layouts(&layouts);
            self.sets = device.allocate_descriptor_sets(&allocate_info)?;
        }
        Ok(())
    }

    /// Replaces the history with images for pictures of `extent`, ready to
    /// be written, and points every set to them and to the scene colour of
    /// that size, `scene_colour`. Blocks until they are ready. No frame may
    /// still be drawing; the next frame restarts the history.
    pub(crate) fn resize(
        &mut self,
        upload_pool: vk::CommandPool,
        extent: vk::Extent2D,
        scene_colour: vk::ImageView,
    ) -> Result<(), RenderError> {
        self.history = None;
        self.drawn = None;
        let pair = |format, names: [&str; HISTORY_COUNT]| -> Result<_, RenderError> {
            let [first, second] = names.map(|name| {
                GpuImage::new(
                    &self.gpu,
                    &ImageDescription {
                        name,
                        format,
                        extent,
                        mip_levels: 1,
                        usage: vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED,
                        aspect: vk::ImageAspectFlags::COLOR,
                        kind: ImageKind::Flat,
                    },
                )
            });
            Ok([first?, second?])
        };
        let history = History {
            colours: pair(
                HISTORY_FORMAT,
                [
                    "temporal anti-aliasing history",
                    "temporal anti-aliasing other history",
                ],
            )?,
            variances: pair(
                VARIANCE_FORMAT,
                [
                    "temporal anti-aliasing variance",
                    "temporal anti-aliasing other variance",
                ],
            )?,
            extent,
        };
        let device = &self.gpu.device;
        self.gpu.run_commands(upload_pool, |commands| {
            for image in history.colours.iter().chain(&history.variances) {
                change_layout(
                    device,
                    commands,
                    image.handle(),
                    subresource_range(vk::ImageAspectFlags::COLOR, 0, 1),
                    CREATED,
                );
            }
        })?;
        self.point_sets(&history, scene_colour);
        self.history = Some(history);
        Ok(())
    }

    /// Points the set of each image of `history` written to it, the other
    /// read, and to the scene colour, `scene_colour`. No frame may still
    /// be drawing.
    fn point_sets(&self, history: &History, scene_colour: vk::ImageView) {
        let device = &self.gpu.device;
        let colours = history.colours.each_ref().map(GpuImage::view);
        let variances = history.variances.each_ref().map(GpuImage::view);
        for (written, set) in self.sets.iter().enumerate() {
            let read = next_history(written);
            let image = |view, sampler| {
                [vk::DescriptorImageInfo::default()
                    .sampler(sampler)
                    .image_view(view)
                    .image_layout(HISTORY_LAYOUT)]
            };
            let (sampled, storage, none) = (
                vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                vk::DescriptorType::STORAGE_IMAGE,
                vk::Sampler::null(),
            );
            let images = [
                (
                    TEMPORAL_HISTORY_BINDING,
                    sampled,
                    image(colours[read], self.sampler),
                ),
                (
                    TEMPORAL_VARIANCE_HISTORY_BINDING,
                    sampled,
                    image(variances[read], self.sampler),
                ),
                (
                    TEMPORAL_RESOLVED_BINDING,
                    storage,
                    image(colours[written], none),
                ),
                (
                    TEMPORAL_VARIANCE_RESOLVED_BINDING,
                    storage,
                    image(variances[written], none),
                ),
                (
                    TEMPORAL_SCENE_COLOUR_BINDING,
                    storage,
                    image(scene_colour, none),
                ),
            ];
            let writes = images.each_ref().map(|(binding, descriptor_type, info)| {
                vk::WriteDescriptorSet::default()
                    .dst_set(*set)
                    .dst_binding(*binding)
                    .descriptor_type(*descriptor_type)
                    .image_info(info)
            });
            // SAFETY: the set, the views and the sampler belong to this
            // device, the bindings have these types in the layout of the
            // set, and no frame is drawing.
            unsafe { device.update_descriptor_sets(&writes, &[]) };
        }
    }

    /// Records the passes of the frame begun, when it mixes, outside a
    /// rendering scope, once the glass is drawn and the scene colour, the
    /// motion and the depth buffer are readable by compute shaders, the
    /// scene colour, `scene_colour`, in the layout the passes after the
    /// lighting read it in, where they leave it.
    pub(crate) fn record(
        &self,
        commands: vk::CommandBuffer,
        frame_set: vk::DescriptorSet,
        scene_colour: vk::Image,
    ) -> Result<(), RenderError> {
        let (Some(history), Some((constants, written))) = (&self.history, &self.recording) else {
            return Ok(());
        };
        let set = *self
            .sets
            .get(*written)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        let device = &self.gpu.device;
        let groups = [
            history.extent.width.div_ceil(TEMPORAL_AA_GROUP_SIDE),
            history.extent.height.div_ceil(TEMPORAL_AA_GROUP_SIDE),
        ];
        let mut sets = [vk::DescriptorSet::null(); SET_COUNT];
        sets[FRAME_SET as usize] = frame_set;
        sets[TEMPORAL_AA_SET as usize] = set;
        // What the previous frame read and wrote of the history is written
        // and read again.
        self.history_barrier(commands);
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope, the sets follow the layout of the pipelines, which belong
        // to this device, and the values match their push constants.
        unsafe {
            device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::COMPUTE,
                self.layout,
                0,
                &sets,
                &[],
            );
            device.cmd_push_constants(
                commands,
                self.layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                bytemuck::bytes_of(constants),
            );
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, self.resolve);
            device.cmd_dispatch(commands, groups[0], groups[1], 1);
        }
        let colour_range = subresource_range(vk::ImageAspectFlags::COLOR, 0, 1);
        self.history_barrier(commands);
        change_layout(
            device,
            commands,
            scene_colour,
            colour_range,
            SCENE_COLOUR_TO_SHARPENED,
        );
        // SAFETY: as above; the scene colour is now in the layout its
        // binding names.
        unsafe {
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, self.sharpen);
            device.cmd_dispatch(commands, groups[0], groups[1], 1);
        }
        change_layout(
            device,
            commands,
            scene_colour,
            colour_range,
            SHARPENED_TO_POST,
        );
        Ok(())
    }

    /// Records that the passes wait for those before them to be done with
    /// the history.
    fn history_barrier(&self, commands: vk::CommandBuffer) {
        let access = vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE;
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope.
        unsafe {
            self.gpu.device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(access)
                    .dst_access_mask(access)],
                &[],
                &[],
            );
        }
    }
}

impl Drop for TemporalAa {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        // SAFETY: every object belongs to this device, destroying null
        // handles is allowed, destroying the pool frees its sets, and the
        // renderer waits for the device to be idle before dropping
        // resources. The images drop themselves afterwards.
        unsafe {
            device.destroy_pipeline(self.resolve, None);
            device.destroy_pipeline(self.sharpen, None);
            device.destroy_sampler(self.sampler, None);
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_descriptor_set_layout(self.set_layout, None);
            device.destroy_descriptor_pool(self.descriptor_pool, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::{Quat, ViewAngles};

    use super::*;
    use crate::projection::{clip_from_view, view_from_camera_relative_world};

    const TOLERANCE: f32 = 1e-4;
    const NEAR: f32 = 0.1;
    const EXTENT: vk::Extent2D = vk::Extent2D {
        width: 1920,
        height: 1080,
    };

    /// Where a point relative to the camera goes through `record`, as the
    /// geometry passes take it.
    fn moved_back(record: &MotionRecord, point: Vec3) -> Vec3 {
        let column = |values: [f32; 4]| Vec4::from_array(values).truncate();
        column(record.x_axis) * point.x
            + column(record.y_axis) * point.y
            + column(record.z_axis) * point.z
            + column(record.offset)
    }

    /// A camera at the origin looking along `angles`, through a vertical
    /// field of view of a quarter turn.
    fn projection(angles: ViewAngles) -> Mat4 {
        let aspect = pixels_as_f32(EXTENT.width) / pixels_as_f32(EXTENT.height);
        clip_from_view(std::f32::consts::FRAC_PI_2, aspect, NEAR)
            * view_from_camera_relative_world(angles.forward())
    }

    fn drawn(position: Vec3) -> DrawnFrame {
        DrawnFrame {
            camera_position: position,
            clip_from_camera_relative: Mat4::IDENTITY,
            view: DebugView::Lit,
            output_generation: 3,
            pre_exposure: 1.0,
            left_history: true,
        }
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "halves and quarters are exact in binary")]
    fn the_shifts_of_the_cycle_are_the_halton_points_after_the_first() {
        assert_eq!(radical_inverse(1, 2), 0.5);
        assert_eq!(radical_inverse(2, 2), 0.25);
        assert_eq!(radical_inverse(3, 2), 0.75);
        assert!((radical_inverse(1, 3) - 1.0 / 3.0).abs() < TOLERANCE);
        assert!((radical_inverse(5, 3) - 7.0 / 9.0).abs() < TOLERANCE);
        assert_eq!(jitter(0), Vec2::new(0.0, 1.0 / 3.0 - 0.5));
        assert_eq!(jitter(TEMPORAL_CYCLE), jitter(0));
    }

    #[test]
    fn the_shifts_stay_within_half_a_pixel_and_are_centred_over_the_cycle() {
        let shifts: Vec<Vec2> = (0..TEMPORAL_CYCLE).map(jitter).collect();
        for shift in &shifts {
            assert!(shift.abs().max_element() < HALF_PIXEL, "{shift}");
        }
        let distinct: std::collections::HashSet<[u32; 2]> = shifts
            .iter()
            .map(|shift| shift.to_array().map(f32::to_bits))
            .collect();
        assert_eq!(distinct.len(), shifts.len());
        let mean = shifts.iter().sum::<Vec2>() / pixels_as_f32(TEMPORAL_CYCLE);
        // A sixteenth of a pixel at most, as a cycle of 16 leaves it.
        assert!(mean.abs().max_element() < 1.0 / 16.0, "{mean}");
    }

    #[test]
    fn the_shifted_projection_moves_every_point_by_the_shift() {
        let clip = projection(ViewAngles::new(0.3, -0.1));
        let shift = screen_share(Vec2::new(0.25, -0.375), EXTENT);
        let moved = shifted(clip, shift);
        for point in [
            Vec3::new(1.0, 2.0, 5.0),
            Vec3::new(-30.0, 4.0, 300.0),
            Vec3::new(0.2, -0.1, 0.5),
        ] {
            let at = share_of(clip * point.extend(1.0));
            let now = share_of(moved * point.extend(1.0));
            let pixels = (now - at) * Vec2::new(1920.0, 1080.0);
            assert!((pixels - Vec2::new(0.25, -0.375)).length() < 1e-2);
        }
    }

    #[test]
    fn a_still_picture_reprojects_to_itself() {
        let clip = projection(ViewAngles::new(1.0, 0.2));
        let shift = screen_share(jitter(5), EXTENT);
        let drawn = shifted(clip, shift);
        let inverse = drawn.inverse();
        for (share, depth) in [
            (Vec2::new(0.5, 0.5), 0.01),
            (Vec2::new(0.1, 0.9), 0.3),
            (Vec2::new(0.8, 0.2), 0.0),
        ] {
            let previous = previous_share(inverse, clip, share, depth);
            let ndc = (share - CENTRE_SHARE) * NDC_PER_SHARE;
            let point = inverse * Vec4::new(ndc.x, ndc.y, depth, 1.0);
            let motion = screen_motion(share, shift, clip * point);
            // Drawn with the shift, the surface stood where the shift left
            // out puts it: no motion at all.
            assert!((previous - (share - shift)).abs().max_element() < TOLERANCE);
            assert!(motion.abs().max_element() < TOLERANCE, "{motion}");
        }
    }

    #[test]
    fn the_sky_moves_by_the_turn_of_the_camera_alone() {
        let before = projection(ViewAngles::new(0.0, 0.0));
        let after = projection(ViewAngles::new(0.1, 0.0));
        let centre = Vec2::splat(CENTRE_SHARE);
        // Seen from far away, a camera that moved without turning leaves
        // the sky where it was.
        let moved = before * Mat4::from_translation(Vec3::new(50.0, 3.0, -20.0));
        let still = previous_share(before.inverse(), moved, centre, 0.0);
        assert!((still - centre).abs().max_element() < TOLERANCE);
        // Turned, it does not.
        let turned = previous_share(after.inverse(), before, centre, 0.0);
        assert!((turned - centre).abs().x > 0.01);
    }

    #[test]
    fn an_instance_that_moved_is_found_where_it_was() {
        let camera = Vec3::new(100.0, -40.0, 2.0);
        let previous = Mat4::from_scale_rotation_translation(
            Vec3::splat(1.5),
            Quat::from_rotation_z(0.2),
            Vec3::new(110.0, -38.0, 1.0),
        );
        let current = Mat4::from_scale_rotation_translation(
            Vec3::splat(1.5),
            Quat::from_rotation_z(0.5),
            Vec3::new(111.0, -37.5, 1.2),
        );
        let record = motion_record(previous, current, camera);
        for local in [
            Vec3::ZERO,
            Vec3::new(1.0, 2.0, 0.5),
            Vec3::new(-0.3, 0.0, 2.0),
        ] {
            let now = current.transform_point3(local) - camera;
            let was = previous.transform_point3(local) - camera;
            assert!((moved_back(&record, now) - was).length() < TOLERANCE);
        }
    }

    #[test]
    fn an_instance_that_did_not_move_stays_where_it_is() {
        let placement =
            Mat4::from_rotation_translation(Quat::from_rotation_y(0.7), Vec3::new(3.0, 4.0, 5.0));
        let record = motion_record(placement, placement, Vec3::new(1.0, 1.0, 1.0));
        let point = Vec3::new(-2.0, 0.5, 9.0);
        assert_eq!(moved_back(&record, point), point);
        // One flattened to nothing is only moved.
        let flat = Mat4::from_scale(Vec3::new(1.0, 0.0, 1.0));
        let record = motion_record(Mat4::from_translation(Vec3::X), flat, Vec3::ZERO);
        assert_eq!(moved_back(&record, point), point + Vec3::X);
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "powers of two divide exactly")]
    fn the_history_is_brought_to_the_pre_exposure_of_the_frame() {
        assert_eq!(history_scale(2.0, 0.5), 4.0);
        assert_eq!(history_scale(0.25, 1.0), 0.25);
        // Light of 3 at a pre-exposure of 0.5 was written 1.5; at 2.0 it is
        // 6.
        assert_eq!(1.5 * history_scale(2.0, 0.5), 3.0 * 2.0);
        // Without a previous frame there is nothing to scale.
        assert_eq!(history_scale(2.0, 0.0), 1.0);
    }

    #[test]
    fn the_history_is_kept_inside_the_box_and_pulled_into_it_outside() {
        let mean = Vec3::new(0.5, 0.0, 0.1);
        let spread = Vec3::new(0.2, 0.05, 0.05);
        let inside = Vec3::new(0.6, 0.02, 0.12);
        assert_eq!(clipped(inside, mean, spread), inside);
        let outside = Vec3::new(1.3, 0.0, 0.1);
        let pulled = clipped(outside, mean, spread);
        assert!((pulled - Vec3::new(0.7, 0.0, 0.1)).length() < TOLERANCE);
        // Pulled straight towards the mean, its direction kept.
        let far = Vec3::new(0.9, 0.1, 0.1);
        let pulled = clipped(far, mean, spread);
        let direction = (far - mean).normalize();
        assert!(((pulled - mean).normalize() - direction).length() < TOLERANCE);
        assert!(((pulled - mean).abs() / spread).max_element() <= 1.0 + TOLERANCE);
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the ends of the ramp are exact")]
    fn a_pixel_is_still_below_a_tenth_of_a_pixel_and_moving_from_half_a_pixel() {
        assert_eq!(stillness(0.0), 1.0);
        assert_eq!(stillness(STILL_MOTION_PIXELS), 1.0);
        assert_eq!(stillness(MOVING_MOTION_PIXELS), 0.0);
        assert_eq!(stillness(10.0), 0.0);
        let halfway = f32::midpoint(STILL_MOTION_PIXELS, MOVING_MOTION_PIXELS);
        assert!((stillness(halfway) - 0.5).abs() < TOLERANCE);
    }

    /// The mean and deviation of the luma of a pixel that shows `centre`
    /// and of the eight around it, which show `around`.
    fn neighbourhood(centre: f32, around: f32) -> (Vec3, Vec3) {
        const PIXELS: f32 = 9.0;
        let mean = (centre + (PIXELS - 1.0) * around) / PIXELS;
        let square = (centre * centre + (PIXELS - 1.0) * around * around) / PIXELS;
        (
            Vec3::new(mean, 0.0, 0.0),
            Vec3::new((square - mean * mean).max(0.0).sqrt(), 0.0, 0.0),
        )
    }

    /// The values of `data/lighting.ron`, the history of still pixels
    /// `still_history_spread` wide.
    fn settings(still_history_spread: f32) -> TemporalAaSettings {
        TemporalAaSettings {
            current_frame_weight: 0.1,
            sharpening: 0.25,
            history_spread: 1.0,
            still_history_spread,
            still_frame_weight: 0.04,
        }
    }

    /// The luma of the history of a still pixel after each of `frames`,
    /// each the luma of the pixel and of the eight around it, mixed and
    /// clipped as the resolve does with `settings`.
    fn resolved(frames: &[(f32, f32)], settings: &TemporalAaSettings) -> Vec<f32> {
        let still: Vec<(f32, f32, f32)> = frames
            .iter()
            .map(|(luma, around)| (*luma, *around, 0.0))
            .collect();
        resolved_moving(&still, settings)
    }

    /// The luma of the history of a pixel after each of `frames`, each the
    /// luma of the pixel, of the eight around it and the motion in pixels
    /// of the nearest of them, mixed and clipped as the resolve does with
    /// `settings`, the history always kept.
    fn resolved_moving(frames: &[(f32, f32, f32)], settings: &TemporalAaSettings) -> Vec<f32> {
        let mut history = Vec3::new(frames[0].0, 0.0, 0.0);
        let mut variance = 0.0;
        let mut still_frames = 0.0;
        frames
            .iter()
            .map(|(luma, around, motion)| {
                let still = stillness(*motion);
                let current = Vec3::new(*luma, 0.0, 0.0);
                let (mean, deviation) = neighbourhood(*luma, *around);
                let spread = widened_spread(
                    (deviation, settings.history_spread),
                    (f32::sqrt(variance), settings.still_history_spread),
                    still,
                );
                let inside = clipped(history, mean, spread);
                still_frames = next_still_frames(still_frames, still, inside == history);
                let weight = frame_weight(settings, still_frames);
                variance = next_variance(variance, (history.x, *luma), weight, still);
                history = inside.lerp(current, weight);
                history.x
            })
            .collect()
    }

    /// Frames drawn before a history is taken as settled in the tests of
    /// the resolve.
    const SETTLING: usize = 60;

    /// How far the history of still pixels strays in the tests of the
    /// resolve, as in `data/lighting.ron`.
    const STILL_HISTORY_SPREAD: f32 = 3.0;

    #[test]
    fn a_still_pixel_that_flickers_keeps_its_history() {
        const SKY: f32 = 0.8;
        const WIRE: f32 = 0.1;
        // A wire a third of a pixel wide against the sky covers the centre
        // of the pixel in a third of the shifts of the camera.
        let turn = [(WIRE, SKY), (SKY, SKY), (SKY, SKY)];
        let frames: Vec<(f32, f32)> = turn
            .iter()
            .copied()
            .cycle()
            .take(SETTLING * turn.len())
            .collect();
        let average = (WIRE + 2.0 * SKY) / 3.0;
        let kept = resolved(&frames, &settings(STILL_HISTORY_SPREAD));
        // The wire shows in every frame of the last turn, near its share.
        let last = &kept[kept.len() - turn.len()..];
        assert!(
            last.iter()
                .all(|luma| (luma - average).abs() < (SKY - average) * 0.5),
            "{last:?}"
        );
        // Held to its neighbourhood, the history forgets it between hits.
        let held = resolved(&frames, &settings(0.0));
        let last = &held[held.len() - turn.len()..];
        assert!(
            last.iter().any(|luma| (luma - SKY).abs() < TOLERANCE),
            "{last:?}"
        );
    }

    #[test]
    fn a_still_pixel_that_changes_at_once_lets_its_history_go() {
        const BEFORE: f32 = 0.2;
        const NOISE: f32 = 0.01;
        const AFTER: f32 = 0.7;
        // A surface that shimmers a little, then a light switched on over
        // the whole neighbourhood.
        let mut frames: Vec<(f32, f32)> = [BEFORE - NOISE, BEFORE + NOISE]
            .iter()
            .cycle()
            .take(SETTLING)
            .map(|luma| (*luma, *luma))
            .collect();
        frames.push((AFTER, AFTER));
        let kept = resolved(&frames, &settings(STILL_HISTORY_SPREAD));
        // Mixed into the first frame of the new light, the history kept no
        // more of the change than as many times the shimmer as it may
        // stray.
        let changed = kept[kept.len() - 1];
        assert!(
            (changed - AFTER).abs() < STILL_HISTORY_SPREAD * NOISE,
            "{changed}"
        );
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the ends of the ramp are exact")]
    fn the_share_of_the_new_frame_comes_down_as_a_pixel_stands_still_and_back_at_once() {
        let settings = settings(STILL_HISTORY_SPREAD);
        // A pixel that starts to stand still mixes its frames as a moving
        // one, then less and less over the ramp, and no less after it.
        let mut still_frames = 0.0;
        let mut weights = vec![frame_weight(&settings, still_frames)];
        for _ in 0..2 * TEMPORAL_CYCLE {
            still_frames = next_still_frames(still_frames, stillness(0.0), true);
            weights.push(frame_weight(&settings, still_frames));
        }
        assert_eq!(weights[0], settings.current_frame_weight);
        assert!(
            weights.windows(2).all(|pair| pair[1] <= pair[0]),
            "{weights:?}"
        );
        let ramp = TEMPORAL_CYCLE as usize;
        assert!(
            weights[ramp - 1] > settings.still_frame_weight,
            "{weights:?}"
        );
        assert!(
            weights[ramp..]
                .iter()
                .all(|weight| (weight - settings.still_frame_weight).abs() < TOLERANCE),
            "{weights:?}"
        );
        assert_eq!(still_frames, STILL_RAMP_FRAMES);
        // It goes back at once when the pixel moves, or when its history is
        // thrown out or pulled into the box.
        let moving = next_still_frames(still_frames, stillness(MOVING_MOTION_PIXELS), true);
        let rejected = next_still_frames(still_frames, stillness(0.0), false);
        for frames in [moving, rejected] {
            assert_eq!(
                frame_weight(&settings, frames),
                settings.current_frame_weight
            );
        }
        // Halfway between still and moving, it starts again from less.
        let halfway = f32::midpoint(STILL_MOTION_PIXELS, MOVING_MOTION_PIXELS);
        let slowed = next_still_frames(still_frames, stillness(halfway), true);
        assert!(slowed < still_frames, "{slowed}");
    }

    #[test]
    fn a_still_pixel_that_flickers_settles_closer_to_its_share_with_the_lower_weight() {
        const LIT: f32 = 0.6;
        const SHADOWED: f32 = 0.2;
        // A pixel the edge of a shadow crosses in half the turns of the
        // filter, its neighbours alike.
        let frames: Vec<(f32, f32)> = [LIT, SHADOWED]
            .iter()
            .cycle()
            .take(SETTLING * 2)
            .map(|luma| (*luma, *luma))
            .collect();
        let swing = |kept: &[f32]| {
            let last = &kept[kept.len() - 2..];
            (last[0] - last[1]).abs()
        };
        let lowered = settings(STILL_HISTORY_SPREAD);
        let mut unchanged = lowered;
        unchanged.still_frame_weight = unchanged.current_frame_weight;
        let (lower, same) = (
            swing(&resolved(&frames, &lowered)),
            swing(&resolved(&frames, &unchanged)),
        );
        // The swing left is about half the share of the new frame times the
        // full swing: with 4 % instead of 10 %, well under half as much.
        assert!(
            lower < (LIT - SHADOWED) * lowered.still_frame_weight,
            "{lower}"
        );
        assert!(lower < same * 0.5, "{lower} against {same}");
    }

    #[test]
    fn what_passes_over_a_still_pixel_leaves_no_trail() {
        const SKY: f32 = 0.6;
        const PASSING: f32 = 0.9;
        const PASSING_FRAMES: usize = 4;
        // The sky behind something near the camera that passes across it as
        // the camera steps aside: the sky stands still, what passes moves.
        let mut frames: Vec<(f32, f32, f32)> = vec![(SKY, SKY, 0.0); SETTLING];
        frames
            .extend([(PASSING, f32::midpoint(SKY, PASSING), MOVING_MOTION_PIXELS); PASSING_FRAMES]);
        frames.extend([(SKY, SKY, 0.0); PASSING_FRAMES]);
        let kept = resolved_moving(&frames, &settings(STILL_HISTORY_SPREAD));
        // Once it has gone, the sky shows again from the first frame.
        let after = &kept[kept.len() - PASSING_FRAMES..];
        assert!(
            after.iter().all(|luma| (luma - SKY).abs() < TOLERANCE),
            "{after:?}"
        );
    }

    #[test]
    fn the_variance_follows_the_history_to_the_pre_exposure_of_the_frame() {
        const STEP: f32 = 1e-3;
        const RELATIVE: f32 = 1e-2;
        let tone_mapped = |luminance: f32| luminance / (1.0 + luminance);
        for (scale, luminance) in [(2.5, 0.7), (0.3, 4.0), (1.0, 2.0)] {
            // Two lights of the history a step apart, before and after the
            // scale: the square of their difference is how they vary.
            let before = tone_mapped(luminance + STEP) - tone_mapped(luminance);
            let after = tone_mapped(scale * (luminance + STEP)) - tone_mapped(scale * luminance);
            let expected = after * after / (before * before);
            let found = variance_scale(scale, scale * luminance);
            assert!(
                (found / expected - 1.0).abs() < RELATIVE,
                "{scale}: {found}, {expected}"
            );
        }
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the weights on a texel are exact")]
    fn catmull_rom_keeps_the_texels_it_falls_on_and_sums_to_one() {
        assert_eq!(catmull_rom_weights(0.0), [0.0, 1.0, 0.0, 0.0]);
        for offset in [0.1, 0.25, 0.5, 0.9] {
            let weights = catmull_rom_weights(offset);
            assert!((weights.iter().sum::<f32>() - 1.0).abs() < TOLERANCE);
            // Its outer lobes are negative: it sharpens.
            assert!(weights[0] <= 0.0 && weights[3] <= 0.0);
        }
        let half = catmull_rom_weights(0.5);
        assert!((half[0] - half[3]).abs() < TOLERANCE);
        assert!((half[1] - 0.5625).abs() < TOLERANCE);
    }

    #[test]
    fn the_history_restarts_after_a_cut_a_resize_or_a_change_of_view() {
        let at = Vec3::new(10.0, 0.0, 2.0);
        let frame = drawn(at);
        // The next frame follows on from it, close by, at the same size.
        let close = at + Vec3::new(CAMERA_CUT_DISTANCE * 0.5, 0.0, 0.0);
        let next = followed(Some(frame), close, 3);
        assert_eq!(next, Some(frame));
        assert!(keeps_history(next.as_ref(), DebugView::Lit));
        // A cut, farther than the distance a camera follows in a frame.
        let far = at + Vec3::new(0.0, CAMERA_CUT_DISTANCE * 1.5, 0.0);
        assert_eq!(followed(Some(frame), far, 3), None);
        // A resize.
        assert_eq!(followed(Some(frame), at, 4), None);
        // The first frame.
        assert_eq!(followed(None, at, 3), None);
        assert!(!keeps_history(None, DebugView::Lit));
        // Another view.
        assert!(!keeps_history(Some(&frame), DebugView::BaseColour));
        // After a frame drawn without the anti-aliasing.
        let without = DrawnFrame {
            left_history: false,
            ..frame
        };
        assert!(!keeps_history(Some(&without), DebugView::Lit));
    }

    #[test]
    fn the_frames_write_the_two_images_of_the_history_in_turn() {
        assert_eq!(next_history(0), 1);
        assert_eq!(next_history(1), 0);
        assert_eq!(next_history(next_history(0)), 0);
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the values are copied unchanged")]
    fn a_frame_that_restarts_says_so_to_the_passes() {
        let settings = settings(STILL_HISTORY_SPREAD);
        let kept = constants(&settings, 2.0, Vec3::X, true);
        assert_eq!(kept.flags, 0);
        assert_eq!(kept.mixing, [0.1, 0.25, 1.0, 2.0]);
        assert_eq!(kept.still_mixing, [0.04, STILL_RAMP_FRAMES, 0.0, 0.0]);
        assert_eq!(kept.camera_motion, [1.0, 0.0, 0.0, DISOCCLUSION_TOLERANCE]);
        let restarted = constants(&settings, 1.0, Vec3::ZERO, false);
        assert_eq!(restarted.flags, TEMPORAL_RESTARTS);
    }
}
