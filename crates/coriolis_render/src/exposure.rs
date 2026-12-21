//! How the light of the scene becomes the picture on the screen: exposure,
//! bloom and tone mapping, as Unreal's. These are the rules the shaders of
//! `post.slang` follow; they are written here once, where they are tested,
//! and the values the shaders need are worked out here.
//!
//! Exposure has two stages. A base follows the light of the day as an
//! incident-light meter measures it, but makes up only part of the fall of
//! light below dusk, so that night stays night. Around that base, the eye
//! adapts to what the picture shows, as Unreal's Auto Exposure Histogram,
//! within a limited range and at limited speeds.
//!
//! Every light the passes write into the scene colour is multiplied first by
//! a pre-exposure, the exposure of a recent frame, so that the brightest
//! values stay within what half floats hold; the passes that read the scene
//! colour divide it out.

use coriolis_core::math::{Mat3, Mat4, Vec3};

use crate::interface::{HISTOGRAM_BINS, HISTOGRAM_STOPS, SETTLED_STEPS_PER_STOP};

/// ISO sensitivity of the exposure value: EV100 is the exposure value of a
/// camera at ISO 100.
const ISO: f32 = 100.0;

/// Calibration constant of an incident-light meter, which measures the
/// illuminance reaching the scene.
const INCIDENT_METER_CALIBRATION: f32 = 250.0;

/// Calibration constant of a reflected-light meter, which measures the
/// luminance the picture shows.
const REFLECTED_METER_CALIBRATION: f32 = 12.5;

/// What the luminance of a pixel is multiplied by before its base-2
/// logarithm gives the EV100 a reflected-light meter reads for it.
pub(crate) const REFLECTED_METER_SCALE: f32 = ISO / REFLECTED_METER_CALIBRATION;

/// Ratio between the largest luminance a camera at an exposure value
/// records without clipping and the one the value names: Lagarde and de
/// Rousiers' 78 / (100 x 0.65), for a lens that lets through 65 % of the
/// light.
pub(crate) const SATURATION_RATIO: f32 = 1.2;

/// Number of percents in a whole.
const PERCENT: f32 = 100.0;

/// Most blurs a bloom adds together, as Unreal's six.
pub const MAX_BLOOM_BLURS: usize = 6;

/// Number of blurs of Unreal's Standard bloom, which divides the tint of
/// each by their number.
const UNREAL_BLOOM_BLURS: f32 = 6.0;

/// What each weight of Unreal's Standard bloom is multiplied by.
const BLOOM_WEIGHT_SCALE: f32 = 1.0 / UNREAL_BLOOM_BLURS;

/// Number of halvings between the picture and the first of the images the
/// bloom blurs: that image is half the size of the picture.
const BLOOM_FIRST_HALVING: u32 = 1;

/// Largest standard deviation, in texels of the image it blurs, the bloom
/// gives a blur before blurring a smaller image instead.
const MAX_BLUR_SIGMA_TEXELS: f32 = 4.0;

/// Number of standard deviations a blur reaches on each side.
const BLUR_REACH_SIGMAS: f32 = 3.0;

/// Most texels a blur reads on each side of the texel it writes.
pub(crate) const MAX_BLUR_TAPS: u32 = 16;

/// Ratio of the radius of a bloom blur to its standard deviation: the
/// kernel Unreal sizes in percents of the picture reaches three standard
/// deviations.
const RADIUS_SIGMAS: f32 = 3.0;

/// Ratio of a diameter to its radius.
const DIAMETER_TO_RADIUS: f32 = 0.5;

/// How exposure follows the light, as the server sets it for every player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExposureSettings {
    /// The EV100 an incident-light meter reads at dusk: above it, the base
    /// follows the light fully.
    pub dusk_ev100: f32,
    /// Below dusk, the share of the fall of light the base does not make
    /// up: 0 keeps night as bright as dusk, 1 makes up none of it.
    pub night_darkness: f32,
    /// The EV100 an incident-light meter reads when night has fallen:
    /// below it the eye measures as at night, and between it and dusk its
    /// measure moves gradually from the day's to the night's.
    pub night_ev100: f32,
    /// How many stops the eye adapts to light above the base, which darkens
    /// the picture: Unreal's Max EV100, set from the base.
    pub light_adaptation_stops: f32,
    /// How many stops it adapts to darkness below the base, which brightens
    /// the picture: Unreal's Min EV100, set from the base.
    pub dark_adaptation_stops: f32,
    /// How fast the eye follows a picture that gets brighter, in stops per
    /// second, as Unreal's Speed Up.
    pub speed_up: f32,
    /// How fast it follows a picture that gets darker, as Unreal's Speed
    /// Down.
    pub speed_down: f32,
    /// The share of the darkest pixels the eye ignores, in percent, as
    /// Unreal's Low Percent.
    pub low_percent: f32,
    /// The share of the pixels below which the eye measures, in percent:
    /// the brightest beyond it are ignored, as Unreal's High Percent.
    pub high_percent: f32,
    /// The share of the darkest pixels the eye ignores at night, in
    /// percent.
    pub night_low_percent: f32,
    /// The share of the pixels below which it measures at night, in
    /// percent.
    pub night_high_percent: f32,
}

/// One of the blurs a bloom adds together.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BloomBlur {
    /// Its diameter, in percent of the width of the picture, before the
    /// scale of every size: Unreal's size of one of its blurs.
    pub size: f32,
    /// How much of it is added, before the intensity of the bloom: Unreal's
    /// tint of that blur, grey. A blur of weight 0 is not drawn.
    pub weight: f32,
}

/// Unreal's Standard bloom without threshold: blurs of different sizes of
/// the whole picture, added around everything bright in proportion to its
/// brightness.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BloomSettings {
    /// What every blur is multiplied by; 0 leaves the bloom out.
    pub intensity: f32,
    /// What multiplies the size of every blur.
    pub size_scale: f32,
    /// The ceiling of what feeds the blurs, in stops above the white of the
    /// exposed picture: brighter light feeds them as much as the ceiling.
    pub ceiling_stops: f32,
    /// The blurs, at most six; those of weight 0 are not drawn.
    pub blurs: [BloomBlur; MAX_BLOOM_BLURS],
}

/// How the light of a frame becomes its picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picture {
    /// The illuminance a horizontal surface open to the sky receives, in
    /// lux: what the base of the exposure follows.
    pub illuminance_lux: f32,
    /// How exposure follows the light.
    pub exposure: ExposureSettings,
    /// The bloom.
    pub bloom: BloomSettings,
    /// How the eye follows the picture.
    pub eye: Eye,
}

/// How the eye follows the picture from one frame to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eye {
    /// It adapts at its speeds, as a player's: what a game draws.
    Adapts,
    /// It settles at once where it would come to rest on this picture, so
    /// that a single frame is drawn the same way every time and shows what
    /// a player sees once used to it: what reference images need.
    Settles,
}

/// What the exposure of a recent frame was, read back from the graphics
/// card a couple of frames late.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExposureFigures {
    /// The exposure value the picture was exposed at, in EV100.
    pub ev100: f32,
    /// The base it adapted around, in EV100.
    pub base_ev100: f32,
    /// The EV100 the eye measured on the picture, before it was held within
    /// its range around the base.
    pub measured_ev100: f32,
}

impl ExposureFigures {
    /// How many stops the eye adapted away from the base: positive when the
    /// picture is darkened because it is bright.
    #[must_use]
    pub fn adaptation_stops(&self) -> f32 {
        self.ev100 - self.base_ev100
    }
}

/// The EV100 an incident-light meter reads for an illuminance in lux. Very
/// small or no light reads as the smallest positive illuminance.
#[must_use]
pub fn incident_ev100(illuminance_lux: f32) -> f32 {
    (illuminance_lux.max(f32::MIN_POSITIVE) * ISO / INCIDENT_METER_CALIBRATION).log2()
}

/// The base of the exposure for the illuminance of the scene, in lux: what
/// an incident-light meter reads above dusk, and below it only the share
/// `1 - night_darkness` of the fall of light below dusk.
#[must_use]
pub fn base_ev100(illuminance_lux: f32, settings: &ExposureSettings) -> f32 {
    let metered = incident_ev100(illuminance_lux);
    if metered >= settings.dusk_ev100 {
        metered
    } else {
        let kept = 1.0 - settings.night_darkness.clamp(0.0, 1.0);
        settings.dusk_ev100 - (settings.dusk_ev100 - metered) * kept
    }
}

/// What the light of the scene is multiplied by to be shown at an exposure
/// value: 1 / (1.2 x 2^EV100).
#[must_use]
pub fn exposure_of(ev100: f32) -> f32 {
    1.0 / (SATURATION_RATIO * ev100.exp2())
}

/// The EV100 of the lowest end of the histogram around a base: the
/// histogram spans `HISTOGRAM_STOPS` stops centred on the base.
#[must_use]
pub(crate) fn histogram_start(base_ev100: f32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a small count of stops, which a float holds exactly"
    )]
    let span = HISTOGRAM_STOPS as f32;
    base_ev100 - span / 2.0
}

/// Number of stops one bin of the histogram spans.
#[must_use]
pub(crate) fn stops_per_bin() -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "small counts, which a float holds exactly"
    )]
    let (span, bins) = (HISTOGRAM_STOPS as f32, HISTOGRAM_BINS as f32);
    span / bins
}

/// The bin of the histogram around `base_ev100` a pixel of `luminance`
/// falls into; the darkest and brightest fall into the first and last.
#[must_use]
pub fn histogram_bin(luminance: f32, base_ev100: f32) -> usize {
    let ev100 = (luminance.max(f32::MIN_POSITIVE) * REFLECTED_METER_SCALE).log2();
    let place = ((ev100 - histogram_start(base_ev100)) / stops_per_bin()).floor();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "clamped to the bins of the histogram first, which a float \
                  counts exactly"
    )]
    let bin = place.clamp(0.0, (HISTOGRAM_BINS - 1) as f32) as usize;
    bin
}

/// The EV100 the eye measures on a histogram of the picture around
/// `base_ev100`: the mean of the pixels between the shares `low_share` and
/// `high_share` (0 to 1) of them, the darkest first, as Unreal's. The base
/// when the histogram is empty.
#[must_use]
pub fn measured_ev100(counts: &[u32], base_ev100: f32, low_share: f32, high_share: f32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "pixel counts; a mean does not need them exact"
    )]
    let total = counts.iter().map(|count| *count as f32).sum::<f32>();
    let (low, high) = (total * low_share, total * high_share.max(low_share));
    let (mut below, mut weighted, mut kept) = (0.0_f32, 0.0_f32, 0.0_f32);
    let start = histogram_start(base_ev100);
    for (bin, count) in counts.iter().enumerate() {
        #[expect(
            clippy::cast_precision_loss,
            reason = "small bin numbers and pixel counts"
        )]
        let (centre, count) = (start + (bin as f32 + 0.5) * stops_per_bin(), *count as f32);
        let share = (below + count).min(high) - below.max(low);
        if share > 0.0 {
            weighted += centre * share;
            kept += share;
        }
        below += count;
    }
    if kept > 0.0 {
        weighted / kept
    } else {
        base_ev100
    }
}

/// The lowest and the highest EV100 the eye may reach around `base`: it
/// adapts to darkness down to the first, which brightens the picture, and
/// to light up to the second, which darkens it.
#[must_use]
pub fn adaptation_range(base: f32, settings: &ExposureSettings) -> (f32, f32) {
    (
        base - settings.dark_adaptation_stops.max(0.0),
        base + settings.light_adaptation_stops.max(0.0),
    )
}

/// The EV100 the eye comes to rest at when it measures `measured` around
/// `base`: the nearest of its steps to what it measures, held within its
/// range. Its steps, far finer than the eye can tell, keep a picture that
/// differs by a few pixels from one drawing to the next, which moves the
/// measure by far less than a step, from moving the whole picture.
#[must_use]
pub fn settled_ev100(measured: f32, base: f32, settings: &ExposureSettings) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a small power of two, exact as a float"
    )]
    let steps = SETTLED_STEPS_PER_STOP as f32;
    let (lowest, highest) = adaptation_range(base, settings);
    ((measured * steps).round() / steps).clamp(lowest, highest)
}

/// The EV100 the eye is adapted to after `seconds`, from `previous`, when
/// it measures `measured` around `base`: it moves towards where it would
/// settle, at `speed_up` when the picture got brighter and `speed_down`
/// when it got darker, and never leaves its range.
#[must_use]
pub fn adapted_ev100(
    previous: f32,
    measured: f32,
    base: f32,
    settings: &ExposureSettings,
    seconds: f32,
) -> f32 {
    let (lowest, highest) = adaptation_range(base, settings);
    let difference = settled_ev100(measured, base, settings) - previous;
    let speed = if difference > 0.0 {
        settings.speed_up
    } else {
        settings.speed_down
    };
    let step = (speed * seconds).max(0.0);
    (previous + difference.clamp(-step, step)).clamp(lowest, highest)
}

/// How far night has fallen for the measure of the eye, from 0 at dusk and
/// above to 1 at `night_ev100` and below, for the illuminance of the scene
/// in lux: in between it follows the EV100 an incident-light meter reads.
#[must_use]
pub fn nightfall(illuminance_lux: f32, settings: &ExposureSettings) -> f32 {
    let span = settings.dusk_ev100 - settings.night_ev100;
    if span <= 0.0 {
        return if incident_ev100(illuminance_lux) < settings.dusk_ev100 {
            1.0
        } else {
            0.0
        };
    }
    ((settings.dusk_ev100 - incident_ev100(illuminance_lux)) / span).clamp(0.0, 1.0)
}

/// The shares of the histogram, 0 to 1, the eye measures between, for the
/// illuminance of the scene in lux: the day's above dusk, the night's once
/// night has fallen, and gradually from one to the other in between.
#[must_use]
pub fn measured_shares(illuminance_lux: f32, settings: &ExposureSettings) -> (f32, f32) {
    let night = nightfall(illuminance_lux, settings);
    let share = |day: f32, night_percent: f32| {
        ((day + (night_percent - day) * night) / PERCENT).clamp(0.0, 1.0)
    };
    (
        share(settings.low_percent, settings.night_low_percent),
        share(settings.high_percent, settings.night_high_percent),
    )
}

/// What the exposed luminance of light feeding the bloom is held to: the
/// white of the exposed picture, 1, raised by the ceiling's stops.
#[must_use]
pub(crate) fn bloom_ceiling(settings: &BloomSettings) -> f32 {
    settings.ceiling_stops.max(0.0).exp2()
}

/// The luminance of a linear sRGB colour (Rec. 709), as `LUMINANCE` in
/// `shaders/post.slang`.
#[cfg(test)]
const SRGB_LUMINANCE: Vec3 = Vec3::new(0.2126, 0.7152, 0.0722);

/// The light an exposed colour feeds the bloom with under `ceiling`, as
/// the first halving of `shaders/post.slang` takes it: all of it up to the
/// ceiling, then as much as the ceiling, its colour kept.
#[cfg(test)]
fn fed_to_bloom(exposed: Vec3, ceiling: f32) -> Vec3 {
    let luminance = exposed.dot(SRGB_LUMINANCE);
    if luminance > ceiling {
        exposed * (ceiling / luminance)
    } else {
        exposed
    }
}

/// One blur of the bloom as the graphics card draws it: on which of the
/// halved images, how wide in texels of that image, and how much is added.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BlurPass {
    /// Which of the halved images it blurs, 0 for half the picture.
    pub(crate) level: u32,
    /// Its standard deviation, in texels of that image.
    pub(crate) sigma: f32,
    /// How many texels it reads on each side of each texel.
    pub(crate) taps: u32,
    /// What it is multiplied by when added to the bloom.
    pub(crate) weight: f32,
}

/// The blurs of a bloom for a picture `width` pixels wide, with `levels`
/// halved images to blur, the first half the picture: each on the largest
/// image on which it stays within `MAX_BLUR_SIGMA_TEXELS`, or the last.
/// Blurs of weight 0, or all of them when the intensity is 0, are left out.
#[must_use]
pub(crate) fn blur_passes(settings: &BloomSettings, width: u32, levels: u32) -> Vec<BlurPass> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a picture's width, which a float holds exactly"
    )]
    let width = width as f32;
    settings
        .blurs
        .iter()
        .filter(|blur| blur.weight > 0.0 && settings.intensity > 0.0)
        .map(|blur| {
            let radius =
                (settings.size_scale * blur.size / PERCENT).max(0.0) * width * DIAMETER_TO_RADIUS;
            let sigma_pixels = radius / RADIUS_SIGMAS;
            let mut level = 0;
            let mut sigma = sigma_pixels / f32::from(1_u16 << BLOOM_FIRST_HALVING);
            while sigma > MAX_BLUR_SIGMA_TEXELS && level + 1 < levels {
                level += 1;
                sigma /= 2.0;
            }
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a small positive count of texels, clamped"
            )]
            let taps = ((sigma * BLUR_REACH_SIGMAS).ceil().max(1.0) as u32).min(MAX_BLUR_TAPS);
            BlurPass {
                level,
                sigma,
                taps,
                weight: blur.weight * BLOOM_WEIGHT_SCALE * settings.intensity,
            }
        })
        .collect()
}

/// Weight of the pre-desaturation of Unreal's filmic tone mapping: how much
/// of the colour is kept before the curve.
const PRE_DESATURATION: f32 = 0.96;

/// Weight of its post-desaturation, after the curve.
const POST_DESATURATION: f32 = 0.93;

/// The luminance of a colour in the primaries of `ACEScg` (AP1).
const AP1_LUMINANCE: Vec3 = Vec3::new(0.272_228_7, 0.674_081_8, 0.053_689_52);

/// Takes linear sRGB (Rec. 709 primaries, D65) to `ACEScg` (AP1 primaries,
/// D60, through a Bradford adaptation), rows first.
const AP1_FROM_SRGB_ROWS: [[f32; 3]; 3] = [
    [0.613_097, 0.339_523, 0.047_379],
    [0.070_194, 0.916_354, 0.013_452],
    [0.020_616, 0.109_570, 0.869_815],
];

/// The parameters of Unreal's filmic tone mapping, its ACES approximation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FilmSettings {
    /// Steepness of the straight part of the curve.
    pub(crate) slope: f32,
    /// How far the toe of the curve reaches.
    pub(crate) toe: f32,
    /// How far its shoulder reaches.
    pub(crate) shoulder: f32,
    /// How much the darkest values are clipped.
    pub(crate) black_clip: f32,
    /// How much the brightest are clipped.
    pub(crate) white_clip: f32,
}

/// Unreal's default filmic tone mapping.
pub(crate) const UNREAL_FILM: FilmSettings = FilmSettings {
    slope: 0.88,
    toe: 0.55,
    shoulder: 0.26,
    black_clip: 0.0,
    white_clip: 0.04,
};

/// The input that keeps its value through the curve, middle grey.
const MATCHED_GREY: f32 = 0.18;

/// Toe beyond which middle grey lies on the straight part of the curve.
const STRAIGHT_GREY_TOE: f32 = 0.8;

/// Smallest value the curve takes the logarithm of: black maps to black.
/// The same as in `shaders/post.slang`.
#[cfg(test)]
const FILM_SMALLEST: f32 = 1e-10;

/// The curve of Unreal's filmic tone mapping, worked out once from its
/// parameters, and the colour spaces it works in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FilmCurve {
    /// Slope, then where the toe ends, where the straight part is matched,
    /// and where the shoulder starts, in base-10 logarithms.
    pub(crate) curve: [f32; 4],
    /// Black clip, white clip, the scale of the toe and of the shoulder.
    pub(crate) clips: [f32; 4],
    /// Takes linear sRGB to the working colours of the curve: `ACEScg`,
    /// pre-desaturated.
    pub(crate) working_from_srgb: Mat3,
    /// Takes the colours the curve gives back to linear sRGB, after
    /// post-desaturating them.
    pub(crate) srgb_from_working: Mat3,
}

/// The matrix that desaturates a colour of AP1 by keeping `kept` of it and
/// replacing the rest by its luminance.
fn desaturation(kept: f32) -> Mat3 {
    // Each row of this matrix gives the luminance of the colour.
    let luminance = Mat3::from_cols(
        Vec3::splat(AP1_LUMINANCE.x),
        Vec3::splat(AP1_LUMINANCE.y),
        Vec3::splat(AP1_LUMINANCE.z),
    );
    luminance * (1.0 - kept) + Mat3::IDENTITY * kept
}

impl FilmCurve {
    /// The curve of `settings`.
    #[must_use]
    pub(crate) fn new(settings: &FilmSettings) -> Self {
        let FilmSettings {
            slope,
            toe,
            shoulder,
            black_clip,
            white_clip,
        } = *settings;
        let toe_scale = 1.0 + black_clip - toe;
        let shoulder_scale = 1.0 + white_clip - shoulder;
        let toe_match = if toe > STRAIGHT_GREY_TOE {
            (1.0 - toe - MATCHED_GREY) / slope + MATCHED_GREY.log10()
        } else {
            let bt = (MATCHED_GREY + black_clip) / toe_scale - 1.0;
            MATCHED_GREY.log10() - bt.atanh() * (toe_scale / slope)
        };
        let straight_match = (1.0 - toe) / slope - toe_match;
        let shoulder_match = shoulder / slope - straight_match;
        let [r0, r1, r2] = AP1_FROM_SRGB_ROWS;
        let ap1_from_srgb = Mat3::from_cols(
            Vec3::new(r0[0], r1[0], r2[0]),
            Vec3::new(r0[1], r1[1], r2[1]),
            Vec3::new(r0[2], r1[2], r2[2]),
        );
        Self {
            curve: [slope, toe_match, straight_match, shoulder_match],
            clips: [black_clip, white_clip, toe_scale, shoulder_scale],
            working_from_srgb: desaturation(PRE_DESATURATION) * ap1_from_srgb,
            srgb_from_working: ap1_from_srgb.inverse() * desaturation(POST_DESATURATION),
        }
    }

    /// The curve applied to one channel of a working colour, as
    /// `shaders/post.slang` applies it; the tests check its shape.
    #[cfg(test)]
    #[must_use]
    fn channel(&self, value: f32) -> f32 {
        let [slope, toe_match, straight_match, shoulder_match] = self.curve;
        let [black_clip, white_clip, toe_scale, shoulder_scale] = self.clips;
        let log = value.max(FILM_SMALLEST).log10();
        let straight = slope * (log + straight_match);
        let toe = if log < toe_match {
            -black_clip
                + (2.0 * toe_scale) / (1.0 + ((-2.0 * slope / toe_scale) * (log - toe_match)).exp())
        } else {
            straight
        };
        let shoulder = if log > shoulder_match {
            (1.0 + white_clip)
                - (2.0 * shoulder_scale)
                    / (1.0 + ((2.0 * slope / shoulder_scale) * (log - shoulder_match)).exp())
        } else {
            straight
        };
        let mut t = ((log - toe_match) / (shoulder_match - toe_match)).clamp(0.0, 1.0);
        if shoulder_match < toe_match {
            t = 1.0 - t;
        }
        let t = (3.0 - 2.0 * t) * t * t;
        toe + (shoulder - toe) * t
    }

    /// The colour shown on the screen, linear and from 0 to 1, for an
    /// exposed linear sRGB colour, as `shaders/post.slang` gives it.
    #[cfg(test)]
    #[must_use]
    fn tone_map(&self, colour: Vec3) -> Vec3 {
        let working = (self.working_from_srgb * colour).max(Vec3::ZERO);
        let toned = Vec3::new(
            self.channel(working.x),
            self.channel(working.y),
            self.channel(working.z),
        );
        (self.srgb_from_working * toned.max(Vec3::ZERO)).clamp(Vec3::ZERO, Vec3::ONE)
    }
}

/// A matrix of three dimensions as the shaders take it: four columns of
/// four, the last ones unused.
#[must_use]
pub(crate) fn shader_matrix(matrix: Mat3) -> [f32; 16] {
    Mat4::from_mat3(matrix).to_cols_array()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unreal's default auto exposure, with a darkness of night, a range of
    /// the eye and a measure at night chosen for the tests.
    const SETTINGS: ExposureSettings = ExposureSettings {
        dusk_ev100: 8.0,
        night_darkness: 0.7,
        night_ev100: 0.0,
        light_adaptation_stops: 12.0,
        dark_adaptation_stops: 2.0,
        speed_up: 3.0,
        speed_down: 1.0,
        low_percent: 10.0,
        high_percent: 90.0,
        night_low_percent: 70.0,
        night_high_percent: 98.0,
    };

    const TOLERANCE: f32 = 1e-4;

    #[test]
    fn the_base_follows_daylight_and_keeps_night_darker() {
        // A sunny noon, about 100,000 lux, reads EV100 15.3.
        let noon = base_ev100(100_000.0, &SETTINGS);
        assert!((noon - 15.29).abs() < 0.01);
        // Above dusk the base follows the light stop for stop.
        let overcast = base_ev100(50_000.0, &SETTINGS);
        assert!((noon - overcast - 1.0).abs() < TOLERANCE);
        // Below dusk it makes up only 30 % of the fall: a full moon, 0.2
        // lux, reads EV100 -3.6, which is 11.6 stops below dusk.
        let moon = base_ev100(0.2, &SETTINGS);
        let metered = incident_ev100(0.2);
        assert!((metered + 3.64).abs() < 0.01);
        assert!((moon - (8.0 - (8.0 - metered) * 0.3)).abs() < TOLERANCE);
        assert!(
            moon > metered,
            "night is exposed for less light than it has"
        );
        // No darkness makes up the whole fall: night is shown as bright as
        // dusk. Full darkness makes up none of it: the base stays at dusk.
        let none = ExposureSettings {
            night_darkness: 0.0,
            ..SETTINGS
        };
        let full = ExposureSettings {
            night_darkness: 1.0,
            ..SETTINGS
        };
        assert!((base_ev100(0.2, &none) - metered).abs() < TOLERANCE);
        assert!((base_ev100(0.2, &full) - 8.0).abs() < TOLERANCE);
        // More darkness, a higher EV100: a darker picture.
        assert!(base_ev100(0.2, &none) < moon && moon < base_ev100(0.2, &full));
        // The base never jumps as the light falls through dusk.
        let at_dusk = 2.0_f32.powf(8.0) * INCIDENT_METER_CALIBRATION / ISO;
        assert!(
            (base_ev100(at_dusk * 1.001, &SETTINGS) - base_ev100(at_dusk * 0.999, &SETTINGS)).abs()
                < 0.01
        );
        // No light at all still gives a finite base.
        assert!(base_ev100(0.0, &SETTINGS).is_finite());
    }

    #[test]
    fn exposure_halves_with_each_stop() {
        assert!((exposure_of(0.0) - 1.0 / 1.2).abs() < TOLERANCE);
        assert!((exposure_of(1.0) * 2.0 - exposure_of(0.0)).abs() < TOLERANCE);
        // A white surface of albedo 0.8 under a sunny noon is shown about
        // half bright before tone mapping.
        let luminance = 0.8 * 100_000.0 / std::f32::consts::PI;
        let shown = luminance * exposure_of(base_ev100(100_000.0, &SETTINGS));
        assert!((0.4..0.7).contains(&shown), "{shown}");
    }

    #[test]
    fn the_eye_adapts_within_its_range_and_at_its_speeds() {
        let base = 10.0;
        // Far brighter than its range: it goes up at 3 stops a second and
        // stops at 12 stops above the base, far towards the light.
        let mut eye = base;
        eye = adapted_ev100(eye, 30.0, base, &SETTINGS, 0.5);
        assert!((eye - 11.5).abs() < TOLERANCE);
        for _ in 0..10 {
            eye = adapted_ev100(eye, 30.0, base, &SETTINGS, 0.5);
        }
        assert!((eye - 22.0).abs() < TOLERANCE);
        // Far darker: it comes down at 1 stop a second, to only 2 below.
        eye = adapted_ev100(eye, 0.0, base, &SETTINGS, 1.0);
        assert!((eye - 21.0).abs() < TOLERANCE);
        for _ in 0..20 {
            eye = adapted_ev100(eye, 0.0, base, &SETTINGS, 1.0);
        }
        assert!((eye - 8.0).abs() < TOLERANCE);
        // Within the range it settles on what it measures, without going
        // past it.
        eye = adapted_ev100(eye, 8.5, base, &SETTINGS, 10.0);
        assert!((eye - 8.5).abs() < TOLERANCE);
        // When the base moves away, the eye is held within its new range.
        eye = adapted_ev100(eye, 8.5, 15.0, &SETTINGS, 0.0);
        assert!((eye - 13.0).abs() < TOLERANCE);
        // No time, no movement within the range.
        assert!((adapted_ev100(9.0, 11.0, base, &SETTINGS, 0.0) - 9.0).abs() < TOLERANCE);
    }

    #[test]
    fn the_eye_adapts_far_to_light_and_little_to_darkness() {
        let base = -6.0;
        let (lowest, highest) = adaptation_range(base, &SETTINGS);
        assert!((lowest + 8.0).abs() < TOLERANCE && (highest - 6.0).abs() < TOLERANCE);
        // A street lit by its lamps under a moonless night, measured 12
        // stops above the base: the eye settles there and the lit ground
        // reads.
        assert!((settled_ev100(6.0, base, &SETTINGS) - 6.0).abs() < TOLERANCE);
        // Brighter still: held 12 stops above.
        assert!((settled_ev100(9.0, base, &SETTINGS) - 6.0).abs() < TOLERANCE);
        // A field without light, measured 6 stops below: the eye goes only
        // 2 stops down, and the field stays dark.
        assert!((settled_ev100(-12.0, base, &SETTINGS) + 8.0).abs() < TOLERANCE);
        // Settling is where adapting long enough leads.
        let mut eye = base;
        for _ in 0..100 {
            eye = adapted_ev100(eye, 3.3, base, &SETTINGS, 1.0);
        }
        assert!((eye - settled_ev100(3.3, base, &SETTINGS)).abs() < TOLERANCE);
        // No range either way: the eye stays at the base.
        let fixed = ExposureSettings {
            light_adaptation_stops: 0.0,
            dark_adaptation_stops: 0.0,
            ..SETTINGS
        };
        assert!((settled_ev100(6.0, base, &fixed) - base).abs() < TOLERANCE);
        assert!((settled_ev100(-12.0, base, &fixed) - base).abs() < TOLERANCE);
    }

    #[test]
    fn the_eye_rests_on_steps_that_a_few_pixels_do_not_move() {
        let base = -5.8;
        #[expect(
            clippy::cast_precision_loss,
            reason = "a small power of two, exact as a float"
        )]
        let steps = SETTLED_STEPS_PER_STOP as f32;
        let measured = -0.715_1;
        let settled = settled_ev100(measured, base, &SETTINGS);
        // On a step, within half a step of what it measures.
        assert!(((settled * steps).round() - settled * steps).abs() < TOLERANCE);
        assert!((settled - measured).abs() <= 0.5 / steps);
        // A measure moved by a hundred-thousandth of a stop, as a few
        // pixels drawn otherwise move it, rests at the same place.
        assert!(settled.to_bits() == settled_ev100(measured + 1e-5, base, &SETTINGS).to_bits());
    }

    #[test]
    fn the_eye_measures_the_lit_part_of_the_picture_as_night_falls() {
        let lux_at = |ev100: f32| ev100.exp2() * INCIDENT_METER_CALIBRATION / ISO;
        // By day and at dusk: the day's measure.
        for lux in [100_000.0, lux_at(8.0)] {
            let (low, high) = measured_shares(lux, &SETTINGS);
            assert!((low - 0.1).abs() < TOLERANCE && (high - 0.9).abs() < TOLERANCE);
            assert!(nightfall(lux, &SETTINGS).abs() < TOLERANCE);
        }
        // Halfway between dusk and night: halfway between the measures.
        let (low, high) = measured_shares(lux_at(4.0), &SETTINGS);
        assert!((low - 0.4).abs() < TOLERANCE && (high - 0.94).abs() < TOLERANCE);
        // Night fallen, and a moonless night far below it: the night's.
        for lux in [lux_at(0.0), 0.0007, 0.0] {
            let (low, high) = measured_shares(lux, &SETTINGS);
            assert!((low - 0.7).abs() < TOLERANCE && (high - 0.98).abs() < TOLERANCE);
        }
        // The measure moves the more as night falls, never back.
        let mut previous = 0.0;
        for step in 0..=100_u8 {
            let fallen = nightfall(lux_at(10.0 - f32::from(step) * 0.15), &SETTINGS);
            assert!(fallen >= previous);
            previous = fallen;
        }
        // On a dark street lit in places, the night's measure follows the
        // lit part: 60 % of the picture is dark façades and sky 8 stops
        // below the lit ground.
        let base = -6.0;
        let mut counts = [0_u32; HISTOGRAM_BINS as usize];
        let bin_at = |ev100: f32| histogram_bin(ev100.exp2() / REFLECTED_METER_SCALE, base);
        counts[bin_at(-2.0)] = 600;
        counts[bin_at(6.0)] = 400;
        let (day_low, day_high) = measured_shares(100_000.0, &SETTINGS);
        let (night_low, night_high) = measured_shares(0.0007, &SETTINGS);
        let by_day = measured_ev100(&counts, base, day_low, day_high);
        let by_night = measured_ev100(&counts, base, night_low, night_high);
        assert!(by_day < 2.0, "{by_day}");
        assert!((by_night - 6.0).abs() <= stops_per_bin(), "{by_night}");
    }

    #[test]
    fn the_bloom_is_fed_in_proportion_up_to_its_ceiling() {
        let bloom = BloomSettings {
            intensity: 0.675,
            size_scale: 4.0,
            ceiling_stops: 4.0,
            blurs: [BloomBlur::default(); MAX_BLOOM_BLURS],
        };
        let ceiling = bloom_ceiling(&bloom);
        assert!((ceiling - 16.0).abs() < TOLERANCE);
        // Below the ceiling, everything bright feeds the bloom as it is.
        let lamp = Vec3::new(8.0, 6.0, 4.0);
        assert_eq!(fed_to_bloom(lamp, ceiling), lamp);
        // Far above, as much as the ceiling, the colour kept.
        let glare = Vec3::new(4000.0, 2000.0, 1000.0);
        let fed = fed_to_bloom(glare, ceiling);
        assert!((fed.dot(SRGB_LUMINANCE) - ceiling).abs() < TOLERANCE);
        assert!((fed.x / fed.y - 2.0).abs() < TOLERANCE && (fed.y / fed.z - 2.0).abs() < TOLERANCE);
        // Brighter never feeds less.
        let mut previous = 0.0;
        for step in 0..=60_u8 {
            let fed = fed_to_bloom(Vec3::splat(0.01 * 1.25_f32.powi(i32::from(step))), ceiling);
            let luminance = fed.dot(SRGB_LUMINANCE);
            assert!(luminance >= previous - TOLERANCE && luminance <= ceiling + TOLERANCE);
            previous = luminance;
        }
        // A ceiling of 0 stops holds the bloom to the white of the picture.
        let low = BloomSettings {
            ceiling_stops: 0.0,
            ..bloom
        };
        assert!((bloom_ceiling(&low) - 1.0).abs() < TOLERANCE);
    }

    #[test]
    fn the_eye_measures_the_mean_between_its_shares() {
        let base = 10.0;
        let mut counts = [0_u32; HISTOGRAM_BINS as usize];
        // Everything in one bin: the eye measures its centre.
        let bin = histogram_bin(2.0_f32.powf(12.0) / REFLECTED_METER_SCALE, base);
        counts[bin] = 1000;
        let measured = measured_ev100(&counts, base, 0.1, 0.9);
        assert!((measured - 12.0).abs() <= stops_per_bin());
        // A few very bright pixels beyond the high share change nothing.
        counts[HISTOGRAM_BINS as usize - 1] = 50;
        assert!((measured_ev100(&counts, base, 0.1, 0.9) - measured).abs() < TOLERANCE);
        // Half dark and half bright: the mean of the two.
        let mut halves = [0_u32; HISTOGRAM_BINS as usize];
        halves[10] = 500;
        halves[50] = 500;
        let start = histogram_start(base);
        let centre = |bin: f32| start + (bin + 0.5) * stops_per_bin();
        let mean = measured_ev100(&halves, base, 0.0, 1.0);
        assert!((mean - f32::midpoint(centre(10.0), centre(50.0))).abs() < TOLERANCE);
        // An empty picture measures the base.
        assert!((measured_ev100(&[0; 64], base, 0.1, 0.9) - base).abs() < TOLERANCE);
        // Pixels far outside fall into the first and last bins.
        assert_eq!(histogram_bin(0.0, base), 0);
        assert_eq!(histogram_bin(1e30, base), HISTOGRAM_BINS as usize - 1);
    }

    #[test]
    fn the_filmic_curve_keeps_black_and_grey_and_never_goes_back() {
        let film = FilmCurve::new(&UNREAL_FILM);
        assert!(film.tone_map(Vec3::ZERO).max_element() < 1e-6);
        // Middle grey stays close to middle grey: the curve is matched
        // there, and only the desaturations move it.
        let grey = film.tone_map(Vec3::splat(MATCHED_GREY));
        assert!(
            (grey - Vec3::splat(MATCHED_GREY)).abs().max_element() < 0.01,
            "{grey}"
        );
        // Grey stays grey all along, and brighter is never darker.
        let mut previous = 0.0;
        for step in 0..=400_u16 {
            let value = 1e-4 * 10.0_f32.powf(f32::from(step) / 50.0);
            let shown = film.tone_map(Vec3::splat(value));
            assert!((shown.x - shown.y).abs() < 1e-3 && (shown.y - shown.z).abs() < 1e-3);
            assert!(
                shown.x >= previous - 1e-6,
                "{value}: {} after {previous}",
                shown.x
            );
            previous = shown.x;
        }
        // Very bright light reaches white.
        assert!(previous > 0.99);
        // Every channel is monotonic too.
        let mut previous = Vec3::ZERO;
        for step in 0..=200_u16 {
            let value = 1e-3 * 10.0_f32.powf(f32::from(step) / 40.0);
            let shown = film.tone_map(Vec3::new(value, 0.5 * value, 0.1 * value));
            assert!(shown.cmpge(previous - Vec3::splat(1e-6)).all(), "{value}");
            previous = shown;
        }
    }

    #[test]
    fn the_colour_spaces_of_the_curve_keep_white() {
        let film = FilmCurve::new(&UNREAL_FILM);
        let white = film.working_from_srgb * Vec3::ONE;
        assert!((white - Vec3::ONE).abs().max_element() < 1e-3, "{white}");
        let back = film.srgb_from_working * Vec3::ONE;
        assert!((back - Vec3::ONE).abs().max_element() < 1e-3, "{back}");
        // The luminance of AP1 adds up to one.
        assert!((AP1_LUMINANCE.element_sum() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn bloom_blurs_go_to_smaller_images_as_they_widen() {
        let bloom = BloomSettings {
            intensity: 0.675,
            size_scale: 4.0,
            ceiling_stops: 4.0,
            blurs: [
                BloomBlur {
                    size: 0.3,
                    weight: 0.3465,
                },
                BloomBlur {
                    size: 1.0,
                    weight: 0.138,
                },
                BloomBlur {
                    size: 2.0,
                    weight: 0.1176,
                },
                BloomBlur {
                    size: 10.0,
                    weight: 0.066,
                },
                BloomBlur {
                    size: 30.0,
                    weight: 0.066,
                },
                BloomBlur {
                    size: 64.0,
                    weight: 0.061,
                },
            ],
        };
        let passes = blur_passes(&bloom, 1920, 8);
        assert_eq!(passes.len(), 6);
        // Each weight is Unreal's tint, divided by six, times the intensity.
        assert!((passes[0].weight - 0.3465 / 6.0 * 0.675).abs() < TOLERANCE);
        let total: f32 = passes.iter().map(|pass| pass.weight).sum();
        assert!((total - 0.7951 / 6.0 * 0.675).abs() < TOLERANCE);
        // Wider blurs go to smaller images, and stay narrow there.
        for pair in passes.windows(2) {
            assert!(pair[0].level <= pair[1].level);
        }
        for pass in &passes {
            assert!(pass.sigma <= MAX_BLUR_SIGMA_TEXELS + TOLERANCE);
            assert!(pass.taps >= 1 && pass.taps <= MAX_BLUR_TAPS);
            // The blur keeps its width in pixels of the picture.
            let pixels = pass.sigma * f32::from(1_u16 << (pass.level + BLOOM_FIRST_HALVING));
            assert!(pixels > 0.0);
        }
        // The first, 1.2 % of 1920 pixels across, stays on half the picture:
        // a radius of 11.5 pixels, a deviation of 3.84, 1.92 texels there.
        assert_eq!(passes[0].level, 0);
        assert!((passes[0].sigma - 1.92).abs() < 0.01);
        // A blur of weight 0, or no intensity, is not drawn.
        let mut lighter = bloom;
        lighter.blurs[2].weight = 0.0;
        assert_eq!(blur_passes(&lighter, 1920, 8).len(), 5);
        lighter.intensity = 0.0;
        assert!(blur_passes(&lighter, 1920, 8).is_empty());
        // Too wide for the images there are: the last image, wider there.
        let wide = blur_passes(&bloom, 1920, 2);
        assert_eq!(wide.last().map(|pass| pass.level), Some(1));
    }
}
