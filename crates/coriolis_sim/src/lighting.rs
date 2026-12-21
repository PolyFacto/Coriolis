//! The values of exposure, bloom, the shadows of the sun and the moon, and
//! sky occlusion.
//!
//! How bright the picture is made, how much the brightest light spreads, how
//! far shadows reach and how dark the sky leaves an interior decide what a
//! player can see in the dark, through glare, in the shade of a distant
//! building and in a room, so these are the server's values, sent to its
//! clients as the other tuning values are: nobody sees better than the
//! others. The renderer applies them.

use coriolis_core::data::{InvalidValue, Record, require, require_not_negative, require_positive};
use serde::{Deserialize, Serialize};

/// Most blurs of different sizes bloom adds together, as Unreal's six.
pub const MAX_BLOOM_BLURS: usize = 6;

/// Darkest exposure the dusk may be set at, in EV100: a starlit night.
const MIN_DUSK_EV100: f32 = -10.0;
/// Brightest one: well past the sun on snow.
const MAX_DUSK_EV100: f32 = 20.0;
/// Widest range the eye may adapt over around its base, in stops.
const MAX_ADAPTATION_STOPS: f32 = 10.0;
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
/// Widest angle between the normals of two pixels the blur may mix, in
/// degrees: a surface and the one facing it.
const MAX_NORMAL_THRESHOLD_DEGREES: f32 = 180.0;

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
    /// How far the eye adapts around the base, in stops each way: 2 is four
    /// times brighter or darker. As Unreal's Min and Max EV100 around it.
    pub adaptation_stops: f32,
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
    /// The blurs added together, at most [`MAX_BLOOM_BLURS`].
    pub blurs: Vec<BloomBlur>,
}

/// How much of the sky each pixel sees is worked out, in the role of
/// Unreal's Distance Field Ambient Occlusion: rays traced from each pixel,
/// then a blur that depth and normals stop.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SkyOcclusionTuning {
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

/// The values of exposure, bloom, shadows and sky occlusion.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LightingTuning {
    /// How exposure follows the light.
    pub exposure: ExposureTuning,
    /// How light spreads around what is bright.
    pub bloom: BloomTuning,
    /// How far the sun and the moon cast shadows.
    pub shadows: ShadowTuning,
    /// How much of the sky each pixel sees is worked out.
    pub sky_occlusion: SkyOcclusionTuning,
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
        for (bias, field) in [
            (self.depth_bias, "shadows.depth_bias"),
            (self.normal_bias, "shadows.normal_bias"),
        ] {
            require(
                (0.0..=MAX_SHADOW_BIAS_TEXELS).contains(&bias),
                field,
                &format!("be between 0 and {MAX_SHADOW_BIAS_TEXELS} texels"),
            )?;
        }
        require(
            (0.0..=MAX_SHADOW_FILTER_RADIUS).contains(&self.filter_radius),
            "shadows.filter_radius",
            &format!("be between 0 and {MAX_SHADOW_FILTER_RADIUS} texels"),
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
            (0.0..=MAX_ADAPTATION_STOPS).contains(&exposure.adaptation_stops),
            "exposure.adaptation_stops",
            &format!("be between 0 and {MAX_ADAPTATION_STOPS} stops"),
        )?;
        require_positive(exposure.speed_up, "exposure.speed_up")?;
        require_positive(exposure.speed_down, "exposure.speed_down")?;
        require(
            (0.0..WHOLE_PERCENT).contains(&exposure.low_percent),
            "exposure.low_percent",
            "be from 0 to 100, 100 excluded",
        )?;
        require(
            exposure.high_percent > exposure.low_percent && exposure.high_percent <= WHOLE_PERCENT,
            "exposure.high_percent",
            "be more than low_percent and at most 100",
        )?;
        let bloom = &self.bloom;
        require_not_negative(bloom.intensity, "bloom.intensity")?;
        require_not_negative(bloom.size_scale, "bloom.size_scale")?;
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
        self.shadows.validate()
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::{DataError, parse_record};

    use super::*;

    const VALUES: &str = "(
        exposure: (dusk_ev100: 8.0, night_darkness: 0.7, adaptation_stops: 2.0,
            speed_up: 3.0, speed_down: 1.0, low_percent: 10.0, high_percent: 90.0),
        bloom: (intensity: 0.675, size_scale: 4.0, blurs: [
            (size: 0.3, weight: 0.3465), (size: 1.0, weight: 0.138), (size: 2.0, weight: 0.1176),
            (size: 10.0, weight: 0.066), (size: 30.0, weight: 0.066), (size: 64.0, weight: 0.061),
        ]),
        sky_occlusion: (rays_per_pixel: 2, max_distance: 10.0, blur_radius: 4,
            depth_threshold: 0.03, normal_threshold: 30.0),
        shadows: (cascade_ends: (4.0, 15.0, 50.0, 150.0), far_distance: 1000.0, far_interval: 4,
            depth_bias: 1.0, normal_bias: 1.5, filter_radius: 2.0, contact_length: 0.25),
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
                rays_per_pixel: 2,
                max_distance: 10.0,
                blur_radius: 4,
                depth_threshold: 0.03,
                normal_threshold: 30.0,
            }
        );
        assert!((values.exposure.night_darkness - 0.7).abs() < f32::EPSILON);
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
                "adaptation_stops: 2.0",
                "adaptation_stops: -1.0",
                "exposure.adaptation_stops",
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
        ]);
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
        assert!(!without.contains("shadows"));
        assert!(parse_record::<LightingTuning>(&without).is_err());
    }

    #[test]
    fn night_may_be_as_bright_as_dusk_bloom_switched_off_and_sky_occlusion_left_unblurred() {
        let text = VALUES
            .replace("night_darkness: 0.7", "night_darkness: 0.0")
            .replace("intensity: 0.675", "intensity: 0.0");
        assert!(parse_record::<LightingTuning>(&text).is_ok());
        let no_blur = "(
            exposure: (dusk_ev100: 8.0, night_darkness: 1.0, adaptation_stops: 0.0,
                speed_up: 3.0, speed_down: 1.0, low_percent: 0.0, high_percent: 100.0),
            bloom: (intensity: 1.0, size_scale: 0.0, blurs: []),
            sky_occlusion: (rays_per_pixel: 1, max_distance: 100.0, blur_radius: 0,
                depth_threshold: 1.0, normal_threshold: 180.0),
            shadows: (cascade_ends: (1.0, 2.0, 3.0, 4.0), far_distance: 5.0, far_interval: 1,
                depth_bias: 0.0, normal_bias: 0.0, filter_radius: 0.0,
                contact_length: 0.0),
        )";
        assert!(parse_record::<LightingTuning>(no_blur).is_ok());
    }
}
