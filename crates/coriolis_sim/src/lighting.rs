//! The values of exposure, bloom, the shadows of the sun, the moon and the
//! lights, sky occlusion, the indirect light of the probes and the temporal
//! anti-aliasing; and the switches of the lights.
//!
//! How bright the picture is made, how much the brightest light spreads, how
//! far shadows reach, how dark the sky leaves an interior and how much light
//! bounces into it decide what a player can see in the dark, through glare,
//! in the shade of a distant building and in a room, and how clearly a distant player shows when
//! moving, so these are the server's values, sent to its
//! clients as the other tuning values are: nobody sees better than the
//! others. The renderer applies them.
//!
//! Whether a light is on, and how bright, is the server's too: a light may
//! name a switch, which the server sets and tells every client.

use std::collections::BTreeMap;

use coriolis_core::content::validate_switch_name;
use coriolis_core::data::{InvalidValue, Record, require, require_not_negative, require_positive};
use serde::{Deserialize, Serialize};

/// Most blurs of different sizes bloom adds together, as Unreal's six.
pub const MAX_BLOOM_BLURS: usize = 6;

/// Darkest exposure the dusk may be set at, in EV100: a starlit night.
const MIN_DUSK_EV100: f32 = -10.0;
/// Brightest one: well past the sun on snow.
const MAX_DUSK_EV100: f32 = 20.0;
/// Farthest the eye may adapt from its base on either side, in stops: the
/// renderer measures the picture over 16 stops on each side of the base.
const MAX_ADAPTATION_STOPS: f32 = 16.0;
/// Highest ceiling of what feeds bloom, in stops above the white of the
/// exposed picture: past it the ceiling would hold nothing a picture shows.
const MAX_BLOOM_CEILING_STOPS: f32 = 20.0;
/// Whole of the histogram, in percent.
const WHOLE_PERCENT: f32 = 100.0;
/// Most rays a pixel of sky occlusion may cast: past it the cost grows and
/// the blur no longer needs them.
pub const MAX_SKY_RAYS_PER_PIXEL: u32 = 16;
/// Farthest a ray of sky occlusion may look, in metres: farther, the sky of
/// a whole street is hidden by its far end.
pub const MAX_SKY_OCCLUSION_DISTANCE: f32 = 100.0;
/// Widest radius of the blur of sky occlusion, in traced pixels.
pub const MAX_SKY_BLUR_RADIUS: u32 = 16;

/// Most frames the history of sky occlusion gathers: four seconds at 60
/// frames a second, beyond which a door opened would take too long to
/// light the room.
pub const MAX_SKY_HISTORY_FRAMES: u32 = 240;
/// Widest angle between the normals of two pixels the blur may mix, in
/// degrees: a surface and the one facing it.
const MAX_NORMAL_THRESHOLD_DEGREES: f32 = 180.0;

/// Fewest probes a grid of indirect light may hold along each axis: the
/// eight probes around a point and a cell to scroll into on either side.
pub const MIN_GRID_PROBES_PER_AXIS: u32 = 4;
/// Most probes a grid of indirect light may hold along each axis.
pub const MAX_GRID_PROBES_PER_AXIS: u32 = 64;
/// Most probes one grid of indirect light may hold in all: the product of
/// its three axes, which sets the size of its maps on the graphics card.
pub const MAX_PROBES_PER_GRID: u32 = 32_768;
/// Most nested grids of probes, as the cascades of a DDGI volume.
pub const MAX_PROBE_GRIDS: usize = 4;
/// Widest spacing between neighbouring probes, in metres: wider, a probe
/// stands for a whole block of buildings.
pub const MAX_PROBE_SPACING: f32 = 1000.0;
/// Fewest rays a probe casts each time it is updated: fewer, its light is
/// mostly grain.
pub const MIN_RAYS_PER_PROBE: u32 = 16;
/// Most rays a probe casts each time it is updated, as RTXGI's ceiling.
pub const MAX_RAYS_PER_PROBE: u32 = 256;
/// Most rays all grids of probes may cast in one frame: four times a
/// million, past which the probes alone would take a frame.
pub const MAX_PROBE_RAYS_PER_FRAME: u32 = 4_194_304;
/// Longest time the light of a probe may take to reach 90 % of a change, in
/// seconds: longer, a door opened lights the room long after.
pub const MAX_PROBE_REACTION_TIME: f32 = 10.0;
/// Farthest a probe ray may look, in metres: the far cascade of the
/// shadows reaches 1 km, and nothing beyond 10 km hides the sky.
pub const MAX_PROBE_RAY_DISTANCE: f32 = 10_000.0;

/// Number of fine cascades of the shadows of the sun and the moon, as
/// Unreal's Dynamic Shadow Cascades; the far cascade comes beyond them.
pub const FINE_SHADOW_CASCADES: usize = 4;

/// Farthest the far cascade may reach, in metres: beyond, its texels would
/// be too coarse for any shadow to mean something.
const MAX_FAR_SHADOW_DISTANCE: f32 = 10_000.0;

/// Most frames the far cascade may wait before it is drawn again: about a
/// second at sixty frames per second.
const MAX_FAR_SHADOW_INTERVAL: u32 = 60;

/// Largest bias of the shadows, in texels of a cascade.
const MAX_SHADOW_BIAS_TEXELS: f32 = 16.0;

/// Largest radius of the shadow filter, in texels of a cascade.
const MAX_SHADOW_FILTER_RADIUS: f32 = 8.0;

/// Longest contact shadow, in metres: they are for small detail.
const MAX_CONTACT_SHADOW_LENGTH: f32 = 2.0;

/// Most priority lights that may cast a shadow at once.
pub const MAX_PRIORITY_LIGHT_SHADOWS: u32 = 32;

/// Most of the other lights that may cast a shadow at once.
pub const MAX_NEAREST_LIGHT_SHADOWS: u32 = 32;

/// Widest the temporal anti-aliasing may let the history stray from the
/// colours around a pixel, in standard deviations of those colours: past
/// it, nothing is held back and what moves trails behind itself.
pub const MAX_HISTORY_SPREAD: f32 = 4.0;

/// Widest the temporal anti-aliasing may let the history of a pixel that
/// stands still stray, in standard deviations of that pixel from frame to
/// frame: past it, a light that changes on a still surface trails.
pub const MAX_STILL_HISTORY_SPREAD: f32 = 8.0;

/// Brightest a switch may make its lights, as a multiplier of the lumens
/// they are declared with.
pub const MAX_SWITCH_INTENSITY: f32 = 10.0;

/// How the exposure of the picture follows the light, as Unreal's
/// Auto Exposure Histogram in two stages: a base that follows the light of
/// the sky, and the adaptation of the eye around it.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExposureTuning {
    /// Above this exposure, in EV100, the base follows the light of the sky
    /// fully; below it night begins. 8 is about the light of dusk.
    pub dusk_ev100: f32,
    /// Below dusk, the share of the fall of light the base does not make up,
    /// from 0 to 1: 0 keeps night as bright as dusk, 1 makes up nothing.
    pub night_darkness: f32,
    /// Below this exposure, in EV100 as the light of the sky reads, the eye
    /// measures the picture as at night, with [`Self::night_low_percent`]
    /// and [`Self::night_high_percent`]; between it and
    /// [`Self::dusk_ev100`] its measure moves gradually from the day's to
    /// the night's. Below dusk.
    pub night_ev100: f32,
    /// How far the eye adapts to light above the base, in stops: the
    /// picture is darkened by up to this many stops so that a lit place
    /// reads among dark ones. As Unreal's Max EV100, set from the base.
    pub light_adaptation_stops: f32,
    /// How far the eye adapts to darkness below the base, in stops: the
    /// picture is brightened by up to this many stops, so that a place
    /// without light stays dark. As Unreal's Min EV100, set from the base.
    pub dark_adaptation_stops: f32,
    /// How fast the eye adapts towards brighter, in stops per second, as
    /// Unreal's Speed Up.
    pub speed_up: f32,
    /// How fast the eye adapts towards darker, in stops per second, as
    /// Unreal's Speed Down.
    pub speed_down: f32,
    /// The darkest pixels left out of the measure, in percent of the
    /// picture, as Unreal's Low Percent.
    pub low_percent: f32,
    /// The brightest pixels left out start at this percent of the picture,
    /// as Unreal's High Percent.
    pub high_percent: f32,
    /// The darkest pixels left out of the measure at night, in percent of
    /// the picture: higher than by day, so that the eye measures the lit
    /// part of a night street rather than its dark façades and sky.
    pub night_low_percent: f32,
    /// The brightest pixels left out at night start at this percent of the
    /// picture.
    pub night_high_percent: f32,
}

/// One blur of bloom: its size and how much of it is added.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BloomBlur {
    /// Its size, in percent of the width of the picture before
    /// [`BloomTuning::size_scale`] multiplies it, as Unreal's Bloom1 Size
    /// to Bloom6 Size.
    pub size: f32,
    /// How much of it is added, as Unreal's Bloom1 Tint to Bloom6 Tint in
    /// grey.
    pub weight: f32,
}

/// How much light spreads around what is bright, as Unreal's Standard
/// bloom without threshold: everything bright spreads a little, in
/// proportion to its brightness.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BloomTuning {
    /// How much of the blurs is added, as Unreal's Intensity; 0 switches
    /// bloom off.
    pub intensity: f32,
    /// What multiplies the size of every blur, as Unreal's Size Scale.
    pub size_scale: f32,
    /// The ceiling of what feeds the blurs, in stops above the white of the
    /// exposed picture: below it light spreads in proportion to its
    /// brightness, above it no more, so that no light veils the picture.
    /// Unreal's Standard bloom has none.
    pub ceiling_stops: f32,
    /// The blurs added together, at most [`MAX_BLOOM_BLURS`].
    pub blurs: Vec<BloomBlur>,
}

/// How much of the sky each pixel sees close around it is worked out, in
/// the role of Lumen's Short Range Ambient Occlusion (Unreal's Distance
/// Field Ambient Occlusion with a short Occlusion Max Distance): rays traced
/// from each pixel, then a blur that depth and normals stop. Since the
/// probes of indirect light carry the sky's light and its occlusion by
/// walls at large, it gives only the detail of contact: a corner, under a
/// table, behind a crate.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SkyOcclusionTuning {
    /// Whether sky occlusion is worked out at all: false, every pixel sees
    /// the whole sky. Kept to compare the picture with and without it.
    pub enabled: bool,
    /// Rays each traced pixel casts, from 1 to [`MAX_SKY_RAYS_PER_PIXEL`].
    pub rays_per_pixel: u32,
    /// How far a ray looks, in metres, as Unreal's Occlusion Max Distance:
    /// what is farther hides no sky.
    pub max_distance: f32,
    /// Traced pixels the blur reads on each side of each pixel, at most
    /// [`MAX_SKY_BLUR_RADIUS`]; 0 leaves the rays as traced.
    pub blur_radius: u32,
    /// The farthest a pixel may stand from the plane of another for the
    /// blur to mix them, as a share of its distance from the camera, above
    /// 0 and at most 1.
    pub depth_threshold: f32,
    /// The widest angle between the normals of two pixels the blur mixes,
    /// in degrees, above 0 and at most 180.
    pub normal_threshold: f32,
    /// Frames the history of each traced pixel gathers, as Unreal's
    /// Distance Field Ambient Occlusion keeps its own history: each new
    /// frame of rays weighs one over the frames gathered, up to this, the
    /// history kept where the surface is the same as in the frame before
    /// (by the thresholds of the blur) and started afresh where it was
    /// uncovered. From 1, no history, to [`MAX_SKY_HISTORY_FRAMES`]. More
    /// is smoother on still and moving surfaces alike, but the sky a
    /// surface sees takes longer to follow a change (a door opened).
    pub history_frames: u32,
}

/// How the light of the sun, the moon and the sky bounces, gathered by
/// probes, as NVIDIA RTXGI's Dynamic Diffuse Global Illumination (DDGI) or
/// Unreal's Lumen without its screen traces: nested grids of probes around
/// the camera, the finest first, each probe casting rays by hardware ray
/// tracing and keeping the light it gathers on its maps; each pixel reads
/// the eight probes around it, each weighed by whether it sees the pixel,
/// so that light does not leak through a wall.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IndirectLightTuning {
    /// Whether the probes light the scene: false gives the sky's light as
    /// in step 9 instead (its harmonics times sky occlusion), to compare
    /// and to measure what the probes cost.
    pub enabled: bool,
    /// Probes of each grid across X, across Y and high (Z is up), as the
    /// Probe Counts of a DDGI volume: each from
    /// [`MIN_GRID_PROBES_PER_AXIS`] to [`MAX_GRID_PROBES_PER_AXIS`], their
    /// product at most [`MAX_PROBES_PER_GRID`].
    pub grid_probes: [u32; 3],
    /// Metres between neighbouring probes of each grid, the finest grid
    /// first, as the Probe Spacing of each volume of a DDGI cascade: from 1
    /// to [`MAX_PROBE_GRIDS`] grids, each spacing above 0, at most
    /// [`MAX_PROBE_SPACING`] and strictly larger than the one before.
    pub spacings: Vec<f32>,
    /// Rays a probe casts each time it is updated, as DDGI's Probe Num
    /// Rays, from [`MIN_RAYS_PER_PROBE`] to [`MAX_RAYS_PER_PROBE`]: more,
    /// less grain at a cost.
    pub rays_per_probe: u32,
    /// Ceiling of the rays all grids cast in one frame, the nearest grid
    /// updated most often, from [`Self::rays_per_probe`] to
    /// [`MAX_PROBE_RAYS_PER_FRAME`]: what bounds the cost of the probes.
    pub rays_per_frame: u32,
    /// Seconds the light of a probe takes to reach 90 % of a change, as
    /// DDGI's Probe Hysteresis expressed as a time: above 0 and at most
    /// [`MAX_PROBE_REACTION_TIME`]. Shorter follows a door opened sooner
    /// but shows more grain.
    pub reaction_time: f32,
    /// How far a probe ray looks, in metres, as DDGI's Probe Max Ray
    /// Distance: what it meets nothing within takes the sky's light. Above
    /// 0 and at most [`MAX_PROBE_RAY_DISTANCE`].
    pub ray_distance: f32,
    /// How far the point that reads the probes is pushed along its normal,
    /// as a share of the spacing of the grid it reads, as DDGI's Probe
    /// Normal Bias: from 0 to 1. More keeps light from leaking under a wall,
    /// too much lets a thin wall be crossed.
    pub normal_bias: f32,
    /// How far the point that reads the probes is pushed towards the
    /// camera, as a share of the spacing of the grid it reads, as DDGI's
    /// Probe View Bias: from 0 to 1, against leaks as the normal bias.
    pub view_bias: f32,
    /// What bounces besides the sun, the moon and the sky.
    pub bounces: ProbeBounces,
    /// Whether shiny surfaces reflect what the probes see around them, as
    /// Unreal's Reflection Captures that would update by themselves: false
    /// reflects the sky alone, darkened by how little of it the probes find
    /// at the surface, to compare.
    pub reflections: bool,
}

/// What lights a scene through the probes besides the sun, the moon and the
/// sky: each switched off to compare the picture and measure its cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeBounces {
    /// Whether the light of point and spot lights bounces.
    pub lamps: bool,
    /// Whether surfaces that glow light what is around them, as emissive
    /// materials with Lumen.
    pub emissive: bool,
}

impl IndirectLightTuning {
    /// Checks the values, each refused with its name under `indirect_light`.
    fn validate(&self) -> Result<(), InvalidValue> {
        for probes in self.grid_probes {
            require(
                (MIN_GRID_PROBES_PER_AXIS..=MAX_GRID_PROBES_PER_AXIS).contains(&probes),
                "indirect_light.grid_probes",
                &format!(
                    "be from {MIN_GRID_PROBES_PER_AXIS} to {MAX_GRID_PROBES_PER_AXIS} along each axis"
                ),
            )?;
        }
        let total: u64 = self.grid_probes.iter().copied().map(u64::from).product();
        require(
            total <= u64::from(MAX_PROBES_PER_GRID),
            "indirect_light.grid_probes",
            &format!("hold at most {MAX_PROBES_PER_GRID} probes in all"),
        )?;
        require(
            (1..=MAX_PROBE_GRIDS).contains(&self.spacings.len()),
            "indirect_light.spacings",
            &format!("hold from 1 to {MAX_PROBE_GRIDS} grids"),
        )?;
        let mut previous = 0.0;
        for &spacing in &self.spacings {
            require(
                spacing > previous && spacing <= MAX_PROBE_SPACING,
                "indirect_light.spacings",
                &format!(
                    "be above 0, each larger than the one before and at most {MAX_PROBE_SPACING} metres"
                ),
            )?;
            previous = spacing;
        }
        require(
            (MIN_RAYS_PER_PROBE..=MAX_RAYS_PER_PROBE).contains(&self.rays_per_probe),
            "indirect_light.rays_per_probe",
            &format!("be from {MIN_RAYS_PER_PROBE} to {MAX_RAYS_PER_PROBE}"),
        )?;
        require(
            (self.rays_per_probe..=MAX_PROBE_RAYS_PER_FRAME).contains(&self.rays_per_frame),
            "indirect_light.rays_per_frame",
            &format!("be from rays_per_probe to {MAX_PROBE_RAYS_PER_FRAME}"),
        )?;
        require(
            self.reaction_time > 0.0 && self.reaction_time <= MAX_PROBE_REACTION_TIME,
            "indirect_light.reaction_time",
            &format!("be above 0 and at most {MAX_PROBE_REACTION_TIME} seconds"),
        )?;
        require(
            self.ray_distance > 0.0 && self.ray_distance <= MAX_PROBE_RAY_DISTANCE,
            "indirect_light.ray_distance",
            &format!("be above 0 and at most {MAX_PROBE_RAY_DISTANCE} metres"),
        )?;
        for (bias, field) in [
            (self.normal_bias, "indirect_light.normal_bias"),
            (self.view_bias, "indirect_light.view_bias"),
        ] {
            require(
                (0.0..=1.0).contains(&bias),
                field,
                "be between 0 and 1, a share of the spacing of the grid",
            )?;
        }
        Ok(())
    }
}

/// How the temporal anti-aliasing mixes each frame with the ones before
/// it, as Unreal's Temporal AA: each frame is drawn from a point shifted by
/// less than a pixel, and the picture keeps part of the frames before it,
/// held to the colours around each pixel so that what moves does not trail.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TemporalAaTuning {
    /// Share of each new frame in the picture, the rest being the frames
    /// before it, as Unreal's `r.TemporalAACurrentFrameWeight`: above 0
    /// and at most 1, which keeps no history.
    pub current_frame_weight: f32,
    /// How much the picture is sharpened after it is mixed, from 0, not at
    /// all, to 1.
    pub sharpening: f32,
    /// How far the history may stray from the colours around a pixel in
    /// the new frame, in standard deviations of those colours, above 0 and
    /// at most [`MAX_HISTORY_SPREAD`]: less trails less behind what moves,
    /// more shimmers less.
    pub history_spread: f32,
    /// How far the history of a pixel that stands still, camera and
    /// surface, may stray from the colours around it, in standard
    /// deviations of that pixel from frame to frame, when that is wider
    /// than [`Self::history_spread`] allows: from 0, never, to
    /// [`MAX_STILL_HISTORY_SPREAD`]. More lets what flickers by nature, a
    /// wire thinner than a pixel or the grain of sky occlusion, settle;
    /// less holds a light that changes on a still surface closer.
    pub still_history_spread: f32,
    /// Share of each new frame in the picture where a pixel has stood
    /// still, camera and surface, for a cycle of frames: from
    /// [`Self::current_frame_weight`] when it starts to stand still down to
    /// this, as Unreal's lower weight of a pixel whose history has gathered
    /// many frames. Above 0 and at most `current_frame_weight`. Less
    /// smooths what still flickers on a still picture further; the share
    /// goes back up at once when the pixel moves or its history is thrown
    /// out, so that nothing trails.
    pub still_frame_weight: f32,
}

impl TemporalAaTuning {
    /// Checks the values, each refused with its name under `temporal_aa`.
    fn validate(&self) -> Result<(), InvalidValue> {
        require(
            self.current_frame_weight > 0.0 && self.current_frame_weight <= 1.0,
            "temporal_aa.current_frame_weight",
            "be above 0 and at most 1, no history",
        )?;
        require(
            (0.0..=1.0).contains(&self.sharpening),
            "temporal_aa.sharpening",
            "be between 0, no sharpening, and 1",
        )?;
        require(
            self.history_spread > 0.0 && self.history_spread <= MAX_HISTORY_SPREAD,
            "temporal_aa.history_spread",
            &format!("be above 0 and at most {MAX_HISTORY_SPREAD}"),
        )?;
        require(
            (0.0..=MAX_STILL_HISTORY_SPREAD).contains(&self.still_history_spread),
            "temporal_aa.still_history_spread",
            &format!("be between 0, never wider, and {MAX_STILL_HISTORY_SPREAD}"),
        )?;
        require(
            self.still_frame_weight > 0.0 && self.still_frame_weight <= self.current_frame_weight,
            "temporal_aa.still_frame_weight",
            "be above 0 and at most current_frame_weight",
        )
    }
}

/// How far the sun and the moon cast shadows and how those shadows are kept
/// clean, as Unreal's Cascaded Shadow Maps of a Directional Light, with its
/// Far Shadow Cascades and its Contact Shadow Length.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShadowTuning {
    /// Where each fine cascade ends, in metres ahead of the camera, the
    /// nearest first: the splits Unreal works out from its Dynamic Shadow
    /// Distance and Cascade Distribution Exponent. The last is how far the
    /// sharp shadows reach.
    pub cascade_ends: [f32; FINE_SHADOW_CASCADES],
    /// How far from the camera the coarse far cascade keeps everything in
    /// shadow, in metres, as Unreal's Far Shadow Distance. Casters are
    /// taken as far towards the light.
    pub far_distance: f32,
    /// The far cascade is drawn again every this many frames: 1 draws it
    /// every frame.
    pub far_interval: u32,
    /// How far the shadow test is pushed towards the light, in texels of
    /// each cascade, as Unreal's Shadow Bias: more removes shadow acne, too
    /// much detaches shadows from what casts them.
    pub depth_bias: f32,
    /// How far the point tested is pushed out of its surface, along its
    /// normal, in texels of each cascade, as Unreal's Shadow Slope Bias:
    /// what keeps surfaces lit at a grazing angle from shadowing
    /// themselves.
    pub normal_bias: f32,
    /// Radius of the disc of comparisons that softens the edge of a shadow,
    /// in texels of each cascade, the disc turned at each pixel, as the
    /// filtering of Unreal's shadow maps: larger turns the steps of the
    /// shadow maps into a fine grain and softens the edge; 0 reads one
    /// texel.
    pub filter_radius: f32,
    /// Length of the contact shadows, in metres, as Unreal's Contact Shadow
    /// Length in world space units: a short march towards the light in the
    /// depth of the picture, which gives small detail the shadow the
    /// cascades are too coarse for. 0 switches them off.
    pub contact_length: f32,
}

/// How many point and spot lights cast a shadow, and how their shadows are
/// kept clean. The same for every player: quality settings change only the
/// resolution of these shadows, never how many there are.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LocalLightTuning {
    /// The priority lights that cast a shadow, at most this many seen at
    /// once, from 0 to [`MAX_PRIORITY_LIGHT_SHADOWS`]: the first reserve.
    pub priority_shadows: u32,
    /// Of the other lights, how many of the nearest cast a shadow, from 0
    /// to [`MAX_NEAREST_LIGHT_SHADOWS`]: the second reserve. The next ones
    /// light without a shadow.
    pub nearest_shadows: u32,
    /// How far the shadow test is pushed towards the light, in texels of
    /// each light's shadow map, as Unreal's Shadow Bias.
    pub depth_bias: f32,
    /// How far the point tested is pushed out of its surface, along its
    /// normal, in texels of each light's shadow map, as Unreal's Shadow
    /// Slope Bias.
    pub normal_bias: f32,
    /// Radius of the disc of comparisons that softens the edge of a shadow,
    /// in texels of each light's shadow map; 0 reads one texel.
    pub filter_radius: f32,
}

/// The values of exposure, bloom, shadows, sky occlusion, indirect light
/// and the temporal anti-aliasing.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LightingTuning {
    /// How exposure follows the light.
    pub exposure: ExposureTuning,
    /// How light spreads around what is bright.
    pub bloom: BloomTuning,
    /// How far the sun and the moon cast shadows.
    pub shadows: ShadowTuning,
    /// How many point and spot lights cast a shadow.
    pub lights: LocalLightTuning,
    /// How much of the sky each pixel sees is worked out.
    pub sky_occlusion: SkyOcclusionTuning,
    /// How the light of the sun, the moon and the sky bounces, through
    /// probes.
    pub indirect_light: IndirectLightTuning,
    /// How each frame is mixed with the ones before it.
    pub temporal_aa: TemporalAaTuning,
}

/// Checks the shares of the picture the eye leaves out of its measure, in
/// percent, each refused with its name in `fields`: the darkest up to
/// `low`, the brightest from `high`.
fn validate_measure(
    (low, high): (f32, f32),
    (low_field, high_field): (&'static str, &'static str),
) -> Result<(), InvalidValue> {
    require(
        (0.0..WHOLE_PERCENT).contains(&low),
        low_field,
        "be from 0 to 100, 100 excluded",
    )?;
    require(
        high > low && high <= WHOLE_PERCENT,
        high_field,
        "be more than the low percent and at most 100",
    )
}

/// Checks the biases and the filter radius of shadow maps, in texels, each
/// refused with its name in `fields`: depth bias, normal bias, filter.
fn validate_shadow_filtering(
    (depth_bias, normal_bias, filter_radius): (f32, f32, f32),
    (depth_field, normal_field, filter_field): (&'static str, &'static str, &'static str),
) -> Result<(), InvalidValue> {
    for (bias, field) in [(depth_bias, depth_field), (normal_bias, normal_field)] {
        require(
            (0.0..=MAX_SHADOW_BIAS_TEXELS).contains(&bias),
            field,
            &format!("be between 0 and {MAX_SHADOW_BIAS_TEXELS} texels"),
        )?;
    }
    require(
        (0.0..=MAX_SHADOW_FILTER_RADIUS).contains(&filter_radius),
        filter_field,
        &format!("be between 0 and {MAX_SHADOW_FILTER_RADIUS} texels"),
    )
}

impl LocalLightTuning {
    /// Checks the values, each refused with its name under `lights`.
    fn validate(&self) -> Result<(), InvalidValue> {
        require(
            self.priority_shadows <= MAX_PRIORITY_LIGHT_SHADOWS,
            "lights.priority_shadows",
            &format!("be from 0 to {MAX_PRIORITY_LIGHT_SHADOWS}"),
        )?;
        require(
            self.nearest_shadows <= MAX_NEAREST_LIGHT_SHADOWS,
            "lights.nearest_shadows",
            &format!("be from 0 to {MAX_NEAREST_LIGHT_SHADOWS}"),
        )?;
        validate_shadow_filtering(
            (self.depth_bias, self.normal_bias, self.filter_radius),
            (
                "lights.depth_bias",
                "lights.normal_bias",
                "lights.filter_radius",
            ),
        )
    }
}

impl ShadowTuning {
    /// Checks the values, each refused with its name under `shadows`.
    fn validate(&self) -> Result<(), InvalidValue> {
        let mut previous_end = 0.0;
        for end in self.cascade_ends {
            require(
                end > previous_end,
                "shadows.cascade_ends",
                "be positive and each farther than the one before",
            )?;
            previous_end = end;
        }
        require(
            self.far_distance > previous_end && self.far_distance <= MAX_FAR_SHADOW_DISTANCE,
            "shadows.far_distance",
            &format!(
                "be farther than the last of cascade_ends and at most {MAX_FAR_SHADOW_DISTANCE} metres"
            ),
        )?;
        require(
            (1..=MAX_FAR_SHADOW_INTERVAL).contains(&self.far_interval),
            "shadows.far_interval",
            &format!("be from 1, every frame, to {MAX_FAR_SHADOW_INTERVAL} frames"),
        )?;
        validate_shadow_filtering(
            (self.depth_bias, self.normal_bias, self.filter_radius),
            (
                "shadows.depth_bias",
                "shadows.normal_bias",
                "shadows.filter_radius",
            ),
        )?;
        require(
            (0.0..=MAX_CONTACT_SHADOW_LENGTH).contains(&self.contact_length),
            "shadows.contact_length",
            &format!("be between 0, no contact shadow, and {MAX_CONTACT_SHADOW_LENGTH} metres"),
        )
    }
}

impl Record for LightingTuning {
    fn validate(&self) -> Result<(), InvalidValue> {
        let exposure = &self.exposure;
        require(
            (MIN_DUSK_EV100..=MAX_DUSK_EV100).contains(&exposure.dusk_ev100),
            "exposure.dusk_ev100",
            &format!("be between {MIN_DUSK_EV100} and {MAX_DUSK_EV100}"),
        )?;
        require(
            (0.0..=1.0).contains(&exposure.night_darkness),
            "exposure.night_darkness",
            "be between 0, night as bright as dusk, and 1, nothing made up",
        )?;
        require(
            (MIN_DUSK_EV100..exposure.dusk_ev100).contains(&exposure.night_ev100),
            "exposure.night_ev100",
            &format!("be from {MIN_DUSK_EV100} to dusk_ev100, dusk excluded"),
        )?;
        for (stops, field) in [
            (
                exposure.light_adaptation_stops,
                "exposure.light_adaptation_stops",
            ),
            (
                exposure.dark_adaptation_stops,
                "exposure.dark_adaptation_stops",
            ),
        ] {
            require(
                (0.0..=MAX_ADAPTATION_STOPS).contains(&stops),
                field,
                &format!("be between 0 and {MAX_ADAPTATION_STOPS} stops"),
            )?;
        }
        require_positive(exposure.speed_up, "exposure.speed_up")?;
        require_positive(exposure.speed_down, "exposure.speed_down")?;
        validate_measure(
            (exposure.low_percent, exposure.high_percent),
            ("exposure.low_percent", "exposure.high_percent"),
        )?;
        validate_measure(
            (exposure.night_low_percent, exposure.night_high_percent),
            ("exposure.night_low_percent", "exposure.night_high_percent"),
        )?;
        let bloom = &self.bloom;
        require_not_negative(bloom.intensity, "bloom.intensity")?;
        require_not_negative(bloom.size_scale, "bloom.size_scale")?;
        require(
            (0.0..=MAX_BLOOM_CEILING_STOPS).contains(&bloom.ceiling_stops),
            "bloom.ceiling_stops",
            &format!("be between 0 and {MAX_BLOOM_CEILING_STOPS} stops"),
        )?;
        require(
            bloom.blurs.len() <= MAX_BLOOM_BLURS,
            "bloom.blurs",
            &format!("hold at most {MAX_BLOOM_BLURS} blurs"),
        )?;
        for blur in &bloom.blurs {
            require_not_negative(blur.size, "bloom.blurs.size")?;
            require_not_negative(blur.weight, "bloom.blurs.weight")?;
        }
        let sky = &self.sky_occlusion;
        require(
            (1..=MAX_SKY_RAYS_PER_PIXEL).contains(&sky.rays_per_pixel),
            "sky_occlusion.rays_per_pixel",
            &format!("be from 1 to {MAX_SKY_RAYS_PER_PIXEL}"),
        )?;
        require(
            sky.max_distance > 0.0 && sky.max_distance <= MAX_SKY_OCCLUSION_DISTANCE,
            "sky_occlusion.max_distance",
            &format!("be above 0 and at most {MAX_SKY_OCCLUSION_DISTANCE} metres"),
        )?;
        require(
            sky.blur_radius <= MAX_SKY_BLUR_RADIUS,
            "sky_occlusion.blur_radius",
            &format!("be at most {MAX_SKY_BLUR_RADIUS} pixels"),
        )?;
        require(
            sky.depth_threshold > 0.0 && sky.depth_threshold <= 1.0,
            "sky_occlusion.depth_threshold",
            "be above 0 and at most 1",
        )?;
        require(
            sky.normal_threshold > 0.0 && sky.normal_threshold <= MAX_NORMAL_THRESHOLD_DEGREES,
            "sky_occlusion.normal_threshold",
            &format!("be above 0 and at most {MAX_NORMAL_THRESHOLD_DEGREES} degrees"),
        )?;
        require(
            (1..=MAX_SKY_HISTORY_FRAMES).contains(&sky.history_frames),
            "sky_occlusion.history_frames",
            &format!("be from 1, no history, to {MAX_SKY_HISTORY_FRAMES}"),
        )?;
        self.indirect_light.validate()?;
        self.shadows.validate()?;
        self.lights.validate()?;
        self.temporal_aa.validate()
    }
}

/// What a switch says to the lights that name it: whether they are on,
/// and how bright.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LightSwitch {
    /// Whether its lights are on.
    pub on: bool,
    /// How bright they are when on, as a multiplier of the lumens they are
    /// declared with, from 0 to [`MAX_SWITCH_INTENSITY`]: 1 as declared.
    pub intensity: f32,
}

impl LightSwitch {
    /// On, as bright as declared.
    pub const ON: Self = Self {
        on: true,
        intensity: 1.0,
    };

    /// Off.
    pub const OFF: Self = Self {
        on: false,
        intensity: 1.0,
    };

    /// The share of their declared lumens its lights give: nothing when
    /// off, its intensity when on.
    #[must_use]
    pub fn brightness(self) -> f32 {
        if self.on { self.intensity } else { 0.0 }
    }

    /// Checks the intensity.
    ///
    /// # Errors
    ///
    /// Fails when it is not from 0 to [`MAX_SWITCH_INTENSITY`].
    pub fn validate(self) -> Result<(), InvalidValue> {
        require(
            (0.0..=MAX_SWITCH_INTENSITY).contains(&self.intensity),
            "intensity",
            &format!("be from 0 to {MAX_SWITCH_INTENSITY} times the declared lumens"),
        )
    }
}

/// The switches of a raid, by name, as the server sets them and its clients
/// are told. A light whose switch was never set stays as it is declared.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LightSwitches {
    states: BTreeMap<String, LightSwitch>,
}

impl LightSwitches {
    /// No switch set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// What the switch named `name` says, once set.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<LightSwitch> {
        self.states.get(name).copied()
    }

    /// Sets the switch named `name`. Returns whether that changed what it
    /// says.
    ///
    /// # Errors
    ///
    /// Fails when the name is empty or longer than
    /// [`coriolis_core::content::MAX_SWITCH_NAME_LENGTH`] bytes, or the
    /// intensity is out of range; nothing is set then.
    pub fn set(&mut self, name: &str, switch: LightSwitch) -> Result<bool, InvalidValue> {
        validate_switch_name(name, "switch")?;
        switch.validate()?;
        Ok(self.states.insert(name.to_owned(), switch) != Some(switch))
    }

    /// Every switch set, in the order of their names.
    pub fn iter(&self) -> impl Iterator<Item = (&str, LightSwitch)> {
        self.states
            .iter()
            .map(|(name, switch)| (name.as_str(), *switch))
    }

    /// Number of switches set.
    #[must_use]
    pub fn len(&self) -> usize {
        self.states.len()
    }

    /// Whether no switch is set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }

    /// The share of its declared lumens a light gives: what its `switch`
    /// says once set, else all of them when it is declared `on` and none
    /// when not. The glow of its material follows the same share.
    #[must_use]
    pub fn brightness(&self, switch: Option<&str>, on: bool) -> f32 {
        switch
            .and_then(|name| self.get(name))
            .map_or(f32::from(u8::from(on)), LightSwitch::brightness)
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::{DataError, parse_record};

    use super::*;

    const VALUES: &str = "(
        exposure: (dusk_ev100: 8.0, night_darkness: 0.7, night_ev100: 0.0,
            light_adaptation_stops: 12.0, dark_adaptation_stops: 2.0,
            speed_up: 3.0, speed_down: 1.0, low_percent: 10.0, high_percent: 90.0,
            night_low_percent: 70.0, night_high_percent: 98.0),
        bloom: (intensity: 0.675, size_scale: 4.0, ceiling_stops: 4.0, blurs: [
            (size: 0.3, weight: 0.3465), (size: 1.0, weight: 0.138), (size: 2.0, weight: 0.1176),
            (size: 10.0, weight: 0.066), (size: 30.0, weight: 0.066), (size: 64.0, weight: 0.061),
        ]),
        sky_occlusion: (enabled: true, rays_per_pixel: 2, max_distance: 10.0, blur_radius: 4,
            depth_threshold: 0.03, normal_threshold: 30.0, history_frames: 16),
        indirect_light: (enabled: true, grid_probes: (24, 24, 12),
            spacings: [1.0, 3.0, 9.0, 27.0], rays_per_probe: 128, rays_per_frame: 500000,
            reaction_time: 1.0, ray_distance: 1000.0, normal_bias: 0.2, view_bias: 0.3,
            bounces: (lamps: true, emissive: false), reflections: true),
        shadows: (cascade_ends: (4.0, 15.0, 50.0, 150.0), far_distance: 1000.0, far_interval: 4,
            depth_bias: 1.0, normal_bias: 1.5, filter_radius: 2.0, contact_length: 0.25),
        lights: (priority_shadows: 16, nearest_shadows: 8, depth_bias: 0.5, normal_bias: 1.25,
            filter_radius: 1.5),
        temporal_aa: (current_frame_weight: 0.1, sharpening: 0.25, history_spread: 1.0,
            still_history_spread: 3.0, still_frame_weight: 0.04),
    )";

    fn refused_field(text: &str) -> Option<&'static str> {
        match parse_record::<LightingTuning>(text) {
            Err(DataError::OutOfRange { field, .. }) => Some(field),
            _ => None,
        }
    }

    #[test]
    fn values_are_read() {
        let values: LightingTuning = parse_record(VALUES).unwrap();
        assert_eq!(
            values.sky_occlusion,
            SkyOcclusionTuning {
                enabled: true,
                rays_per_pixel: 2,
                max_distance: 10.0,
                blur_radius: 4,
                depth_threshold: 0.03,
                normal_threshold: 30.0,
                history_frames: 16,
            }
        );
        assert_eq!(
            values.indirect_light,
            IndirectLightTuning {
                enabled: true,
                grid_probes: [24, 24, 12],
                spacings: vec![1.0, 3.0, 9.0, 27.0],
                rays_per_probe: 128,
                rays_per_frame: 500_000,
                reaction_time: 1.0,
                ray_distance: 1000.0,
                normal_bias: 0.2,
                view_bias: 0.3,
                bounces: ProbeBounces {
                    lamps: true,
                    emissive: false,
                },
                reflections: true,
            }
        );
        let exposure = values.exposure;
        assert!((exposure.night_darkness - 0.7).abs() < f32::EPSILON);
        assert!(exposure.night_ev100.abs() < f32::EPSILON);
        assert!((exposure.light_adaptation_stops - 12.0).abs() < f32::EPSILON);
        assert!((exposure.dark_adaptation_stops - 2.0).abs() < f32::EPSILON);
        assert!((exposure.night_low_percent - 70.0).abs() < f32::EPSILON);
        assert!((exposure.night_high_percent - 98.0).abs() < f32::EPSILON);
        assert!((values.bloom.ceiling_stops - 4.0).abs() < f32::EPSILON);
        assert_eq!(values.bloom.blurs.len(), MAX_BLOOM_BLURS);
        assert_eq!(
            values.bloom.blurs[3],
            BloomBlur {
                size: 10.0,
                weight: 0.066
            }
        );
        let shadows = values.shadows;
        assert_eq!(shadows.cascade_ends.len(), FINE_SHADOW_CASCADES);
        assert!((shadows.cascade_ends[3] - 150.0).abs() < f32::EPSILON);
        assert!((shadows.far_distance - 1000.0).abs() < f32::EPSILON);
        assert_eq!(shadows.far_interval, 4);
        assert!((shadows.contact_length - 0.25).abs() < f32::EPSILON);
        assert!((shadows.filter_radius - 2.0).abs() < f32::EPSILON);
        assert_eq!(
            values.temporal_aa,
            TemporalAaTuning {
                current_frame_weight: 0.1,
                sharpening: 0.25,
                history_spread: 1.0,
                still_history_spread: 3.0,
                still_frame_weight: 0.04,
            }
        );
    }

    #[test]
    fn the_temporal_anti_aliasing_out_of_range_is_refused_with_the_name_of_the_field() {
        assert_refused(&[
            (
                "current_frame_weight: 0.1",
                "current_frame_weight: 0.0",
                "temporal_aa.current_frame_weight",
            ),
            (
                "current_frame_weight: 0.1",
                "current_frame_weight: 1.5",
                "temporal_aa.current_frame_weight",
            ),
            (
                "current_frame_weight: 0.1",
                "current_frame_weight: NaN",
                "temporal_aa.current_frame_weight",
            ),
            (
                "sharpening: 0.25",
                "sharpening: -0.1",
                "temporal_aa.sharpening",
            ),
            (
                "sharpening: 0.25",
                "sharpening: 1.5",
                "temporal_aa.sharpening",
            ),
            (
                "history_spread: 1.0",
                "history_spread: 0.0",
                "temporal_aa.history_spread",
            ),
            (
                "history_spread: 1.0",
                "history_spread: 4.5",
                "temporal_aa.history_spread",
            ),
            (
                "still_history_spread: 3.0",
                "still_history_spread: -0.5",
                "temporal_aa.still_history_spread",
            ),
            (
                "still_history_spread: 3.0",
                "still_history_spread: 8.5",
                "temporal_aa.still_history_spread",
            ),
            (
                "still_history_spread: 3.0",
                "still_history_spread: NaN",
                "temporal_aa.still_history_spread",
            ),
            (
                "still_frame_weight: 0.04",
                "still_frame_weight: 0.0",
                "temporal_aa.still_frame_weight",
            ),
            (
                "still_frame_weight: 0.04",
                "still_frame_weight: 0.2",
                "temporal_aa.still_frame_weight",
            ),
            (
                "still_frame_weight: 0.04",
                "still_frame_weight: NaN",
                "temporal_aa.still_frame_weight",
            ),
        ]);
    }

    /// Checks that each change of the built-in values, from one text to
    /// another, is refused with the name of the field.
    fn assert_refused(cases: &[(&str, &str, &str)]) {
        for &(from, to, field) in cases {
            let text = VALUES.replace(from, to);
            assert_ne!(text, VALUES, "{from}");
            assert_eq!(refused_field(&text), Some(field), "{to}");
        }
    }

    #[test]
    fn values_out_of_range_are_refused_with_the_name_of_the_field() {
        assert_refused(&[
            ("dusk_ev100: 8.0", "dusk_ev100: 30.0", "exposure.dusk_ev100"),
            ("dusk_ev100: 8.0", "dusk_ev100: NaN", "exposure.dusk_ev100"),
            (
                "night_darkness: 0.7",
                "night_darkness: 1.5",
                "exposure.night_darkness",
            ),
            (
                "night_darkness: 0.7",
                "night_darkness: -0.1",
                "exposure.night_darkness",
            ),
            (
                "night_ev100: 0.0",
                "night_ev100: 8.0",
                "exposure.night_ev100",
            ),
            (
                "night_ev100: 0.0",
                "night_ev100: -11.0",
                "exposure.night_ev100",
            ),
            (
                "light_adaptation_stops: 12.0",
                "light_adaptation_stops: 17.0",
                "exposure.light_adaptation_stops",
            ),
            (
                "light_adaptation_stops: 12.0",
                "light_adaptation_stops: -1.0",
                "exposure.light_adaptation_stops",
            ),
            (
                "dark_adaptation_stops: 2.0",
                "dark_adaptation_stops: -1.0",
                "exposure.dark_adaptation_stops",
            ),
            (
                "dark_adaptation_stops: 2.0",
                "dark_adaptation_stops: NaN",
                "exposure.dark_adaptation_stops",
            ),
            ("speed_up: 3.0", "speed_up: 0.0", "exposure.speed_up"),
            ("speed_down: 1.0", "speed_down: -1.0", "exposure.speed_down"),
            (
                "low_percent: 10.0",
                "low_percent: 100.0",
                "exposure.low_percent",
            ),
            (
                "high_percent: 90.0",
                "high_percent: 5.0",
                "exposure.high_percent",
            ),
            (
                "high_percent: 90.0",
                "high_percent: 101.0",
                "exposure.high_percent",
            ),
            (
                "night_low_percent: 70.0",
                "night_low_percent: 100.0",
                "exposure.night_low_percent",
            ),
            (
                "night_high_percent: 98.0",
                "night_high_percent: 60.0",
                "exposure.night_high_percent",
            ),
            (
                "ceiling_stops: 4.0",
                "ceiling_stops: -1.0",
                "bloom.ceiling_stops",
            ),
            (
                "ceiling_stops: 4.0",
                "ceiling_stops: 21.0",
                "bloom.ceiling_stops",
            ),
            ("intensity: 0.675", "intensity: -1.0", "bloom.intensity"),
            ("size_scale: 4.0", "size_scale: -4.0", "bloom.size_scale"),
            ("(size: 0.3,", "(size: -0.3,", "bloom.blurs.size"),
            ("weight: 0.3465", "weight: -0.3", "bloom.blurs.weight"),
            (
                "blurs: [",
                "blurs: [(size: 1.0, weight: 1.0),",
                "bloom.blurs",
            ),
        ]);
    }

    #[test]
    fn sky_occlusion_out_of_range_is_refused_with_the_name_of_the_field() {
        assert_refused(&[
            (
                "rays_per_pixel: 2",
                "rays_per_pixel: 0",
                "sky_occlusion.rays_per_pixel",
            ),
            (
                "rays_per_pixel: 2",
                "rays_per_pixel: 17",
                "sky_occlusion.rays_per_pixel",
            ),
            (
                "max_distance: 10.0",
                "max_distance: 0.0",
                "sky_occlusion.max_distance",
            ),
            (
                "max_distance: 10.0",
                "max_distance: 101.0",
                "sky_occlusion.max_distance",
            ),
            (
                "max_distance: 10.0",
                "max_distance: NaN",
                "sky_occlusion.max_distance",
            ),
            (
                "blur_radius: 4",
                "blur_radius: 17",
                "sky_occlusion.blur_radius",
            ),
            (
                "depth_threshold: 0.03",
                "depth_threshold: 0.0",
                "sky_occlusion.depth_threshold",
            ),
            (
                "depth_threshold: 0.03",
                "depth_threshold: 1.5",
                "sky_occlusion.depth_threshold",
            ),
            (
                "normal_threshold: 30.0",
                "normal_threshold: 0.0",
                "sky_occlusion.normal_threshold",
            ),
            (
                "normal_threshold: 30.0",
                "normal_threshold: 181.0",
                "sky_occlusion.normal_threshold",
            ),
            (
                "history_frames: 16",
                "history_frames: 0",
                "sky_occlusion.history_frames",
            ),
            (
                "history_frames: 16",
                "history_frames: 241",
                "sky_occlusion.history_frames",
            ),
        ]);
    }

    #[test]
    fn indirect_light_grids_out_of_range_are_refused_with_the_name_of_the_field() {
        assert_refused(&[
            (
                "grid_probes: (24, 24, 12)",
                "grid_probes: (3, 24, 12)",
                "indirect_light.grid_probes",
            ),
            (
                "grid_probes: (24, 24, 12)",
                "grid_probes: (24, 65, 12)",
                "indirect_light.grid_probes",
            ),
            (
                "grid_probes: (24, 24, 12)",
                "grid_probes: (64, 64, 9)",
                "indirect_light.grid_probes",
            ),
            (
                "spacings: [1.0, 3.0, 9.0, 27.0]",
                "spacings: []",
                "indirect_light.spacings",
            ),
            (
                "spacings: [1.0, 3.0, 9.0, 27.0]",
                "spacings: [1.0, 3.0, 9.0, 27.0, 81.0]",
                "indirect_light.spacings",
            ),
            (
                "spacings: [1.0, 3.0, 9.0, 27.0]",
                "spacings: [1.0, 3.0, 3.0, 27.0]",
                "indirect_light.spacings",
            ),
            (
                "spacings: [1.0, 3.0, 9.0, 27.0]",
                "spacings: [1.0, 9.0, 3.0, 27.0]",
                "indirect_light.spacings",
            ),
            (
                "spacings: [1.0, 3.0, 9.0, 27.0]",
                "spacings: [0.0, 3.0, 9.0, 27.0]",
                "indirect_light.spacings",
            ),
            (
                "spacings: [1.0, 3.0, 9.0, 27.0]",
                "spacings: [1.0, 3.0, 9.0, 1001.0]",
                "indirect_light.spacings",
            ),
            (
                "spacings: [1.0, 3.0, 9.0, 27.0]",
                "spacings: [1.0, NaN, 9.0, 27.0]",
                "indirect_light.spacings",
            ),
        ]);
    }

    #[test]
    fn indirect_light_rays_time_and_biases_out_of_range_are_refused_with_their_names() {
        assert_refused(&[
            (
                "rays_per_probe: 128",
                "rays_per_probe: 15",
                "indirect_light.rays_per_probe",
            ),
            (
                "rays_per_probe: 128",
                "rays_per_probe: 257",
                "indirect_light.rays_per_probe",
            ),
            (
                "rays_per_frame: 500000",
                "rays_per_frame: 127",
                "indirect_light.rays_per_frame",
            ),
            (
                "rays_per_frame: 500000",
                "rays_per_frame: 4194305",
                "indirect_light.rays_per_frame",
            ),
            (
                "reaction_time: 1.0",
                "reaction_time: 0.0",
                "indirect_light.reaction_time",
            ),
            (
                "reaction_time: 1.0",
                "reaction_time: 10.5",
                "indirect_light.reaction_time",
            ),
            (
                "reaction_time: 1.0",
                "reaction_time: NaN",
                "indirect_light.reaction_time",
            ),
            (
                "ray_distance: 1000.0",
                "ray_distance: 0.0",
                "indirect_light.ray_distance",
            ),
            (
                "ray_distance: 1000.0",
                "ray_distance: 10001.0",
                "indirect_light.ray_distance",
            ),
            (
                "normal_bias: 0.2",
                "normal_bias: -0.1",
                "indirect_light.normal_bias",
            ),
            (
                "normal_bias: 0.2",
                "normal_bias: 1.5",
                "indirect_light.normal_bias",
            ),
            (
                "view_bias: 0.3",
                "view_bias: -0.1",
                "indirect_light.view_bias",
            ),
            (
                "view_bias: 0.3",
                "view_bias: NaN",
                "indirect_light.view_bias",
            ),
        ]);
    }

    #[test]
    fn indirect_light_at_its_largest_limits_is_accepted() {
        let largest = VALUES
            .replace("grid_probes: (24, 24, 12)", "grid_probes: (64, 32, 16)")
            .replace(
                "spacings: [1.0, 3.0, 9.0, 27.0]",
                "spacings: [10.0, 100.0, 500.0, 1000.0]",
            )
            .replace("rays_per_probe: 128", "rays_per_probe: 256")
            .replace("rays_per_frame: 500000", "rays_per_frame: 4194304")
            .replace("normal_bias: 0.2", "normal_bias: 1.0")
            .replace("view_bias: 0.3", "view_bias: 0.0");
        let values: LightingTuning = parse_record(&largest).unwrap();
        let light = values.indirect_light;
        assert_eq!(
            light.grid_probes.iter().product::<u32>(),
            MAX_PROBES_PER_GRID
        );
        assert_eq!(light.spacings.len(), MAX_PROBE_GRIDS);
        assert_eq!(light.rays_per_probe, MAX_RAYS_PER_PROBE);
        assert_eq!(light.rays_per_frame, MAX_PROBE_RAYS_PER_FRAME);
        // Every probe along the longest axis, the others shorter.
        let longest = VALUES.replace("grid_probes: (24, 24, 12)", "grid_probes: (64, 8, 64)");
        assert!(parse_record::<LightingTuning>(&longest).is_ok());
        // A frame may update a single probe.
        let fewest = VALUES
            .replace("rays_per_probe: 128", "rays_per_probe: 16")
            .replace("rays_per_frame: 500000", "rays_per_frame: 16");
        assert!(parse_record::<LightingTuning>(&fewest).is_ok());
    }

    #[test]
    fn values_without_indirect_light_are_refused() {
        let start = VALUES.find("indirect_light:").unwrap();
        let end = VALUES[start..].find("shadows:").unwrap() + start;
        let without = format!("{}{}", &VALUES[..start], &VALUES[end..]);
        assert!(!without.contains("grid_probes"));
        assert!(parse_record::<LightingTuning>(&without).is_err());
    }

    #[test]
    fn shadows_out_of_range_are_refused_with_the_name_of_the_field() {
        assert_refused(&[
            ("(4.0, 15.0,", "(0.0, 15.0,", "shadows.cascade_ends"),
            ("15.0, 50.0,", "15.0, 12.0,", "shadows.cascade_ends"),
            ("50.0, 150.0)", "50.0, NaN)", "shadows.cascade_ends"),
            (
                "far_distance: 1000.0",
                "far_distance: 100.0",
                "shadows.far_distance",
            ),
            (
                "far_distance: 1000.0",
                "far_distance: 20000.0",
                "shadows.far_distance",
            ),
            ("far_interval: 4", "far_interval: 0", "shadows.far_interval"),
            (
                "far_interval: 4",
                "far_interval: 61",
                "shadows.far_interval",
            ),
            ("depth_bias: 1.0", "depth_bias: -1.0", "shadows.depth_bias"),
            (
                "normal_bias: 1.5",
                "normal_bias: 17.0",
                "shadows.normal_bias",
            ),
            (
                "filter_radius: 2.0",
                "filter_radius: -0.5",
                "shadows.filter_radius",
            ),
            (
                "filter_radius: 2.0",
                "filter_radius: 9.0",
                "shadows.filter_radius",
            ),
            (
                "contact_length: 0.25",
                "contact_length: -0.1",
                "shadows.contact_length",
            ),
            (
                "contact_length: 0.25",
                "contact_length: 3.0",
                "shadows.contact_length",
            ),
        ]);
    }

    #[test]
    fn values_without_the_shadows_are_refused() {
        let start = VALUES.find("shadows:").unwrap();
        let end = VALUES[start..].find("),").unwrap() + start + 2;
        let without = format!("{}{}", &VALUES[..start], &VALUES[end..]);
        assert!(!without.contains("cascade_ends"));
        assert!(parse_record::<LightingTuning>(&without).is_err());
    }

    #[test]
    fn values_without_the_lights_are_refused() {
        let start = VALUES.find("lights:").unwrap();
        let end = VALUES[start..].find("),").unwrap() + start + 2;
        let without = format!("{}{}", &VALUES[..start], &VALUES[end..]);
        assert!(!without.contains("priority_shadows"));
        assert!(parse_record::<LightingTuning>(&without).is_err());
    }

    #[test]
    fn the_lights_are_read_and_refused_out_of_range_with_the_name_of_the_field() {
        let values: LightingTuning = parse_record(VALUES).unwrap();
        assert_eq!(
            values.lights,
            LocalLightTuning {
                priority_shadows: 16,
                nearest_shadows: 8,
                depth_bias: 0.5,
                normal_bias: 1.25,
                filter_radius: 1.5,
            }
        );
        assert_refused(&[
            (
                "priority_shadows: 16",
                "priority_shadows: 33",
                "lights.priority_shadows",
            ),
            (
                "nearest_shadows: 8",
                "nearest_shadows: 33",
                "lights.nearest_shadows",
            ),
            ("depth_bias: 0.5", "depth_bias: -0.5", "lights.depth_bias"),
            (
                "normal_bias: 1.25",
                "normal_bias: 16.5",
                "lights.normal_bias",
            ),
            (
                "filter_radius: 1.5",
                "filter_radius: 8.5",
                "lights.filter_radius",
            ),
            (
                "filter_radius: 1.5",
                "filter_radius: NaN",
                "lights.filter_radius",
            ),
        ]);
        let most = VALUES
            .replace("priority_shadows: 16", "priority_shadows: 32")
            .replace("nearest_shadows: 8", "nearest_shadows: 32");
        assert!(parse_record::<LightingTuning>(&most).is_ok());
    }

    #[test]
    fn a_switch_is_set_by_its_name_and_says_how_bright_its_lights_are() {
        let mut switches = LightSwitches::new();
        assert!(switches.is_empty());
        // A light whose switch was never set stays as declared.
        assert!((switches.brightness(Some("street_lamps"), true) - 1.0).abs() < f32::EPSILON);
        assert!(switches.brightness(Some("street_lamps"), false).abs() < f32::EPSILON);
        assert!((switches.brightness(None, true) - 1.0).abs() < f32::EPSILON);
        assert_eq!(switches.set("street_lamps", LightSwitch::ON), Ok(true));
        assert_eq!(switches.set("street_lamps", LightSwitch::ON), Ok(false));
        let dimmed = LightSwitch {
            on: true,
            intensity: 0.25,
        };
        assert_eq!(switches.set("porch", dimmed), Ok(true));
        // A switch decides over how the light was declared.
        assert!((switches.brightness(Some("street_lamps"), false) - 1.0).abs() < f32::EPSILON);
        assert!((switches.brightness(Some("porch"), true) - 0.25).abs() < f32::EPSILON);
        assert_eq!(switches.set("porch", LightSwitch::OFF), Ok(true));
        assert!(switches.brightness(Some("porch"), true).abs() < f32::EPSILON);
        let names: Vec<&str> = switches.iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["porch", "street_lamps"]);
        assert_eq!(switches.len(), 2);
    }

    #[test]
    fn a_switch_without_a_usable_name_or_intensity_is_refused() {
        let mut switches = LightSwitches::new();
        let field = |outcome: Result<bool, InvalidValue>| outcome.map_err(|error| error.field);
        assert_eq!(field(switches.set("", LightSwitch::ON)), Err("switch"));
        assert_eq!(
            field(switches.set(&"s".repeat(33), LightSwitch::ON)),
            Err("switch")
        );
        assert_eq!(
            field(switches.set(&"s".repeat(32), LightSwitch::ON)),
            Ok(true)
        );
        for intensity in [-0.1, MAX_SWITCH_INTENSITY + 0.1, f32::NAN] {
            let switch = LightSwitch {
                on: true,
                intensity,
            };
            assert_eq!(field(switches.set("porch", switch)), Err("intensity"));
        }
        assert_eq!(switches.get("porch"), None);
    }

    #[test]
    fn night_may_be_as_bright_as_dusk_bloom_switched_off_sky_occlusion_unblurred_and_no_history_kept()
     {
        let text = VALUES
            .replace("night_darkness: 0.7", "night_darkness: 0.0")
            .replace("intensity: 0.675", "intensity: 0.0");
        assert!(parse_record::<LightingTuning>(&text).is_ok());
        let no_blur = "(
            exposure: (dusk_ev100: 8.0, night_darkness: 1.0, night_ev100: -10.0,
                light_adaptation_stops: 0.0, dark_adaptation_stops: 0.0,
                speed_up: 3.0, speed_down: 1.0, low_percent: 0.0, high_percent: 100.0,
                night_low_percent: 0.0, night_high_percent: 100.0),
            bloom: (intensity: 1.0, size_scale: 0.0, ceiling_stops: 0.0, blurs: []),
            sky_occlusion: (enabled: false, rays_per_pixel: 1, max_distance: 100.0,
                blur_radius: 0, depth_threshold: 1.0, normal_threshold: 180.0,
                history_frames: 1),
            indirect_light: (enabled: false, grid_probes: (4, 4, 4), spacings: [1000.0],
                rays_per_probe: 16, rays_per_frame: 16, reaction_time: 10.0,
                ray_distance: 10000.0, normal_bias: 0.0, view_bias: 1.0,
                bounces: (lamps: false, emissive: false), reflections: false),
            shadows: (cascade_ends: (1.0, 2.0, 3.0, 4.0), far_distance: 5.0, far_interval: 1,
                depth_bias: 0.0, normal_bias: 0.0, filter_radius: 0.0,
                contact_length: 0.0),
            lights: (priority_shadows: 0, nearest_shadows: 0, depth_bias: 0.0, normal_bias: 0.0,
                filter_radius: 0.0),
            temporal_aa: (current_frame_weight: 1.0, sharpening: 1.0, history_spread: 4.0,
                still_history_spread: 8.0, still_frame_weight: 1.0),
        )";
        assert!(parse_record::<LightingTuning>(no_blur).is_ok());
        let unsharpened = VALUES.replace("sharpening: 0.25", "sharpening: 0.0");
        assert!(parse_record::<LightingTuning>(&unsharpened).is_ok());
        let never_wider = VALUES.replace("still_history_spread: 3.0", "still_history_spread: 0.0");
        assert!(parse_record::<LightingTuning>(&never_wider).is_ok());
        // A still pixel may mix its new frames as a moving one does.
        let never_lower = VALUES.replace("still_frame_weight: 0.04", "still_frame_weight: 0.1");
        assert!(parse_record::<LightingTuning>(&never_lower).is_ok());
    }
}
