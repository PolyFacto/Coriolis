//! The smaller versions of a texture, made in main memory before it
//! reaches the GPU.
//!
//! A surface seen from afar reads its texture from one of these smaller
//! versions, so that it does not shimmer. Each version is made from the one
//! before by averaging the texels it covers, in the way that suits what the
//! texture holds: colours are averaged as light, so a fine black and white
//! checker fades to the grey of half the light rather than to a darker one;
//! normals are averaged as directions, so bumps flatten without the normals
//! shrinking; other values are averaged plainly.
//!
//! A cutout texture, such as foliage or a wire fence, can also keep the
//! share of texels it shows at every size, so that leaves and wires do not
//! thin out and vanish with distance.

use std::ops::Range;

use glam::Vec3;

use crate::image::{BYTES_PER_PIXEL, Image, Rgba8};

/// Each smaller version halves both sides of the one before.
const HALVING: u32 = 2;

/// Number of values a byte channel can take.
const BYTE_VALUES: usize = 256;

/// Largest value of a byte channel, as a number.
const BYTE_MAX: f32 = 255.0;

/// Half a step of a byte channel: where rounding moves to the next value.
const HALF_STEP: f32 = 0.5;

/// Position of alpha in a texel.
const ALPHA: usize = 3;

/// Encoded value up to which the sRGB curve is a straight line.
const SRGB_STRAIGHT_PART_END: f32 = 0.040_45;

/// Slope of the straight part of the sRGB curve.
const SRGB_STRAIGHT_SLOPE: f32 = 12.92;

/// Offset of the curved part of the sRGB curve.
const SRGB_CURVE_OFFSET: f32 = 0.055;

/// Exponent of the curved part of the sRGB curve.
const SRGB_CURVE_EXPONENT: f32 = 2.4;

/// What linear red, green and blue weigh in luminance (Rec. 709).
const LUMINANCE_WEIGHTS: Vec3 = Vec3::new(0.2126, 0.7152, 0.0722);

/// Width of the range of a normal component, from -1 to 1, which a normal
/// map stores as a byte from 0 to 255.
const NORMAL_RANGE: f32 = 2.0;

/// Factor that leaves alpha as it is.
const UNCHANGED_SCALE: f32 = 1.0;

/// Largest factor the alpha of a level is multiplied by to keep the share
/// of texels a cutout shows: the one that makes the faintest alpha fully
/// opaque, beyond which nothing changes.
const MAX_ALPHA_SCALE: f32 = BYTE_MAX;

/// Number of halvings of the range searched for the alpha factor: enough
/// for a step finer than the one between two alpha values.
const ALPHA_SCALE_SEARCH_STEPS: u32 = 16;

/// What a texture holds: it decides its colour space and how its smaller
/// versions are made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextureRole {
    /// Base colour (with its alpha): sRGB.
    BaseColour,
    /// Tangent-space normal map, OpenGL convention, stored as v/255*2-1 per
    /// channel: linear.
    Normal,
    /// Packed values that are not colours (occlusion, roughness, metal;
    /// masks): linear.
    Data,
    /// Emissive colour: sRGB.
    Emissive,
    /// Relief in grey, white high, read from the red channel alone:
    /// linear.
    Height,
    /// The colour foliage lights up in when the sun is behind it: sRGB.
    Subsurface,
}

impl TextureRole {
    /// Every role, in this order.
    pub const ALL: [Self; 6] = [
        Self::BaseColour,
        Self::Normal,
        Self::Data,
        Self::Emissive,
        Self::Height,
        Self::Subsurface,
    ];

    /// Whether its texels are sRGB-encoded colours.
    #[must_use]
    pub fn is_srgb(self) -> bool {
        match self {
            Self::BaseColour | Self::Emissive | Self::Subsurface => true,
            Self::Normal | Self::Data | Self::Height => false,
        }
    }
}

/// A texture and its smaller versions, the full image first and each next
/// one half the size of the one before (rounded down, never below 1), down
/// to one texel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MipChain {
    levels: Vec<Image>,
}

impl MipChain {
    /// Makes every level of `image` for a texture of `role`.
    ///
    /// When `cutout` gives an alpha threshold (0 to 1, a texel is kept
    /// where its alpha divided by 255 reaches the threshold), the alpha of
    /// each smaller level is rescaled so that the share of texels kept stays
    /// that of the full image (Castaño's coverage-preserving method). Only
    /// alpha changes; each level is still made from the one before as it
    /// was before rescaling, so the corrections do not pile up.
    #[must_use]
    pub fn build(image: Image, role: TextureRole, cutout: Option<f32>) -> Self {
        let mut levels = vec![image];
        match role {
            TextureRole::BaseColour | TextureRole::Emissive | TextureRole::Subsurface => {
                add_smaller_levels(&mut levels, &LightAverage::new());
            }
            TextureRole::Normal => add_smaller_levels(&mut levels, &DirectionAverage),
            TextureRole::Data | TextureRole::Height => {
                add_smaller_levels(&mut levels, &PlainAverage);
            }
        }
        if let Some(cutout) = cutout {
            keep_cutout_coverage(&mut levels, cutout);
        }
        Self { levels }
    }

    /// Puts a chain back together, such as one read from a file.
    ///
    /// # Errors
    ///
    /// Fails when there is no level, when a level is not half the size of
    /// the one before, or when the chain does not end at exactly one texel.
    pub fn from_levels(levels: Vec<Image>) -> Result<Self, InvalidMipChain> {
        let Some(full) = levels.first() else {
            return Err(InvalidMipChain);
        };
        let complete = levels.len() == mip_level_count(full.width(), full.height()) as usize;
        let halving = levels.windows(2).all(|pair| {
            pair[1].width() == half_side(pair[0].width())
                && pair[1].height() == half_side(pair[0].height())
        });
        if complete && halving {
            Ok(Self { levels })
        } else {
            Err(InvalidMipChain)
        }
    }

    /// The levels, the full image first.
    #[must_use]
    pub fn levels(&self) -> &[Image] {
        &self.levels
    }

    /// Number of bytes of every level together.
    #[must_use]
    pub fn byte_count(&self) -> usize {
        self.levels.iter().map(|level| level.pixels().len()).sum()
    }
}

/// Levels that do not make a chain: one of them is not half the one before,
/// or the chain does not end at one texel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the levels do not halve down to one texel")]
pub struct InvalidMipChain;

/// Number of levels of a chain whose full image has these sides, the full
/// image included; none for an image without texels.
#[must_use]
pub fn mip_level_count(width: u32, height: u32) -> u32 {
    u32::BITS - width.max(height).leading_zeros()
}

/// The mean luminance of the colours of `image`, an sRGB image, in linear
/// light from 0 (black) to 1 (white): what a colour map averages as an
/// albedo.
#[must_use]
pub fn mean_luminance(image: &Image) -> f32 {
    let texels = image.pixels().chunks_exact(BYTES_PER_PIXEL);
    let count = texels.len();
    if count == 0 {
        return 0.0;
    }
    let total: f64 = texels
        .map(|texel| {
            let light = Vec3::new(
                srgb_to_light(f32::from(texel[0]) / BYTE_MAX),
                srgb_to_light(f32::from(texel[1]) / BYTE_MAX),
                srgb_to_light(f32::from(texel[2]) / BYTE_MAX),
            );
            f64::from(light.dot(LUMINANCE_WEIGHTS))
        })
        .sum();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "a mean of values from 0 to 1, over a count of texels a float holds closely"
    )]
    let mean = (total / count as f64) as f32;
    mean
}

/// Share of the texels of `image` that a cutout at the alpha threshold
/// `cutout` (0 to 1) keeps: those whose alpha divided by 255 reaches it.
#[must_use]
pub fn alpha_coverage(image: &Image, cutout: f32) -> f32 {
    coverage(&alpha_histogram(image), cutout, UNCHANGED_SCALE)
}

/// Length of a side of the next level.
fn half_side(side: u32) -> u32 {
    (side / HALVING).max(1)
}

/// Adds a level made from the last one until the last one is one texel.
fn add_smaller_levels(levels: &mut Vec<Image>, averaging: &impl Averaging) {
    while let Some(last) = levels.last()
        && (last.width() > 1 || last.height() > 1)
    {
        let next = half(last, averaging);
        levels.push(next);
    }
}

/// The next level of `image`: each texel averages the texels it covers.
fn half<A: Averaging>(image: &Image, averaging: &A) -> Image {
    let (width, height) = (half_side(image.width()), half_side(image.height()));
    let row_length = image.width() as usize;
    let (texels, _) = image.pixels().as_chunks::<BYTES_PER_PIXEL>();
    Image::from_fn(width, height, |x, y| {
        let columns = covered(x, width, image.width());
        let mut sum = A::Sum::default();
        let mut count = 0;
        for row in covered(y, height, image.height()) {
            let start = row * row_length;
            for texel in &texels[start + columns.start..start + columns.end] {
                averaging.add(&mut sum, *texel);
                count += 1;
            }
        }
        averaging.average(sum, count)
    })
}

/// The texels along a side of `side` texels that texel `index` of the
/// next level covers, when that level has `next_side` texels along it.
///
/// Each texel covers two, and the last one also takes in the odd texel
/// left over, so that every texel counts once.
fn covered(index: u32, next_side: u32, side: u32) -> Range<usize> {
    let start = index * HALVING;
    let end = if index + 1 == next_side {
        side
    } else {
        start + HALVING
    };
    start as usize..end as usize
}

/// How the texels covered by one texel of the next level are averaged.
trait Averaging {
    /// What adding texels up gathers.
    type Sum: Default;

    /// Adds a texel to `sum`.
    fn add(&self, sum: &mut Self::Sum, texel: Rgba8);

    /// The average of the `count` texels added up in `sum`.
    fn average(&self, sum: Self::Sum, count: u16) -> Rgba8;
}

/// Plain average of every channel, for values that are not colours.
struct PlainAverage;

impl Averaging for PlainAverage {
    type Sum = [u16; BYTES_PER_PIXEL];

    fn add(&self, sum: &mut Self::Sum, texel: Rgba8) {
        for (total, channel) in sum.iter_mut().zip(texel) {
            *total += u16::from(channel);
        }
    }

    fn average(&self, sum: Self::Sum, count: u16) -> Rgba8 {
        sum.map(|total| mean_byte(total, count))
    }
}

/// Sum of three channels as numbers, and of alpha.
#[derive(Default)]
struct ChannelSum {
    channels: Vec3,
    alpha: u16,
}

/// Average of sRGB colours as light; alpha is averaged plainly.
struct LightAverage {
    /// The light of each byte value.
    light: [f32; BYTE_VALUES],
    /// The light from which a colour rounds to each byte value above zero.
    thresholds: [f32; BYTE_VALUES - 1],
}

impl LightAverage {
    /// Works out the light of every byte value.
    fn new() -> Self {
        let mut light = [0.0; BYTE_VALUES];
        for (entry, byte) in light.iter_mut().zip(0..=u8::MAX) {
            *entry = srgb_to_light(f32::from(byte) / BYTE_MAX);
        }
        let mut thresholds = [0.0; BYTE_VALUES - 1];
        for (entry, byte) in thresholds.iter_mut().zip(0..u8::MAX) {
            *entry = srgb_to_light((f32::from(byte) + HALF_STEP) / BYTE_MAX);
        }
        Self { light, thresholds }
    }

    /// The sRGB byte nearest to an amount of light.
    fn encode(&self, light: f32) -> u8 {
        let byte = self
            .thresholds
            .partition_point(|threshold| *threshold <= light);
        u8::try_from(byte).unwrap_or(u8::MAX)
    }
}

impl Averaging for LightAverage {
    type Sum = ChannelSum;

    fn add(&self, sum: &mut Self::Sum, texel: Rgba8) {
        let [red, green, blue, alpha] = texel;
        sum.channels +=
            Vec3::from_array([red, green, blue].map(|channel| self.light[usize::from(channel)]));
        sum.alpha += u16::from(alpha);
    }

    fn average(&self, sum: Self::Sum, count: u16) -> Rgba8 {
        let [red, green, blue] = (sum.channels / f32::from(count)).to_array();
        [
            self.encode(red),
            self.encode(green),
            self.encode(blue),
            mean_byte(sum.alpha, count),
        ]
    }
}

/// Average of normals as directions; alpha is averaged plainly.
struct DirectionAverage;

impl Averaging for DirectionAverage {
    type Sum = ChannelSum;

    fn add(&self, sum: &mut Self::Sum, texel: Rgba8) {
        let [x, y, z, alpha] = texel;
        sum.channels += Vec3::from_array([x, y, z].map(normal_component));
        sum.alpha += u16::from(alpha);
    }

    fn average(&self, sum: Self::Sum, count: u16) -> Rgba8 {
        let [x, y, z] = sum
            .channels
            .try_normalize()
            .unwrap_or(Vec3::Z)
            .to_array()
            .map(normal_byte);
        [x, y, z, mean_byte(sum.alpha, count)]
    }
}

/// The light of an sRGB-encoded value, both from 0 to 1.
fn srgb_to_light(encoded: f32) -> f32 {
    if encoded <= SRGB_STRAIGHT_PART_END {
        encoded / SRGB_STRAIGHT_SLOPE
    } else {
        ((encoded + SRGB_CURVE_OFFSET) / (1.0 + SRGB_CURVE_OFFSET)).powf(SRGB_CURVE_EXPONENT)
    }
}

/// A normal component from the byte that stores it.
fn normal_component(byte: u8) -> f32 {
    (f32::from(byte) * NORMAL_RANGE - BYTE_MAX) / BYTE_MAX
}

/// The byte that stores a normal component most closely.
fn normal_byte(component: f32) -> u8 {
    nearest_byte((component * BYTE_MAX + BYTE_MAX) / NORMAL_RANGE)
}

/// The byte nearest to the average of `count` bytes adding up to `total`.
fn mean_byte(total: u16, count: u16) -> u8 {
    nearest_byte(f32::from(total) / f32::from(count))
}

/// The byte nearest to a value, or the end of the byte range it lies past.
fn nearest_byte(value: f32) -> u8 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value was just rounded and clamped to the byte range"
    )]
    let byte = value.round().clamp(0.0, BYTE_MAX) as u8;
    byte
}

/// Rescales the alpha of every level after the first so that the share of
/// texels a cutout at `cutout` keeps stays that of the first.
fn keep_cutout_coverage(levels: &mut [Image], cutout: f32) {
    let Some((full, smaller)) = levels.split_first_mut() else {
        return;
    };
    let target = alpha_coverage(full, cutout);
    for level in smaller {
        let scale = coverage_scale(&alpha_histogram(level), cutout, target);
        if scale != UNCHANGED_SCALE {
            *level = with_scaled_alpha(level, scale);
        }
    }
}

/// Number of texels of `image` at each alpha value.
fn alpha_histogram(image: &Image) -> [usize; BYTE_VALUES] {
    let mut histogram = [0; BYTE_VALUES];
    let (texels, _) = image.pixels().as_chunks::<BYTES_PER_PIXEL>();
    for texel in texels {
        histogram[usize::from(texel[ALPHA])] += 1;
    }
    histogram
}

/// Alpha multiplied by `scale`, kept within the byte range.
fn scaled_alpha(alpha: u8, scale: f32) -> u8 {
    nearest_byte(f32::from(alpha) * scale)
}

/// Share of the texels counted in `histogram` that a cutout at `cutout`
/// keeps once their alpha is multiplied by `scale`.
fn coverage(histogram: &[usize; BYTE_VALUES], cutout: f32, scale: f32) -> f32 {
    let kept = (0..=u8::MAX)
        .zip(histogram)
        .filter(|(alpha, _)| f32::from(scaled_alpha(*alpha, scale)) / BYTE_MAX >= cutout)
        .map(|(_, count)| count)
        .sum();
    share(kept, histogram.iter().sum())
}

/// `part` divided by `whole`.
fn share(part: usize, whole: usize) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a share of texels needs no more than the precision of an f32"
    )]
    let share = part as f32 / whole as f32;
    share
}

/// The factor on alpha whose coverage comes closest to `target`, by
/// halving the range of factors (coverage grows with the factor).
fn coverage_scale(histogram: &[usize; BYTE_VALUES], cutout: f32, target: f32) -> f32 {
    let miss = |scale| (coverage(histogram, cutout, scale) - target).abs();
    let mut best = (UNCHANGED_SCALE, miss(UNCHANGED_SCALE));
    let (mut low, mut high) = (0.0, MAX_ALPHA_SCALE);
    for _ in 0..ALPHA_SCALE_SEARCH_STEPS {
        let middle = f32::midpoint(low, high);
        let reached = coverage(histogram, cutout, middle);
        let middle_miss = (reached - target).abs();
        if middle_miss < best.1 {
            best = (middle, middle_miss);
        }
        if reached < target {
            low = middle;
        } else {
            high = middle;
        }
    }
    best.0
}

/// A copy of `image` whose alpha is multiplied by `scale`.
fn with_scaled_alpha(image: &Image, scale: f32) -> Image {
    let mut scaled = [0; BYTE_VALUES];
    for (entry, alpha) in scaled.iter_mut().zip(0..=u8::MAX) {
        *entry = scaled_alpha(alpha, scale);
    }
    let row_length = image.width() as usize;
    let (texels, _) = image.pixels().as_chunks::<BYTES_PER_PIXEL>();
    Image::from_fn(image.width(), image.height(), |x, y| {
        let mut texel = texels[y as usize * row_length + x as usize];
        texel[ALPHA] = scaled[usize::from(texel[ALPHA])];
        texel
    })
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use glam::Vec2;

    use super::*;
    use crate::random::SeededRandom;

    /// Alpha threshold of the cutout tests.
    const CUTOUT: f32 = 0.5;

    fn texel(image: &Image, x: u32, y: u32) -> Rgba8 {
        let (texels, _) = image.pixels().as_chunks::<BYTES_PER_PIXEL>();
        texels[(y * image.width() + x) as usize]
    }

    fn coordinate(texels: u32) -> f32 {
        f32::from(u16::try_from(texels).unwrap())
    }

    fn sizes(chain: &MipChain) -> Vec<(u32, u32)> {
        chain
            .levels()
            .iter()
            .map(|level| (level.width(), level.height()))
            .collect()
    }

    #[test]
    fn each_level_halves_the_one_before_down_to_one_texel() {
        let chain = MipChain::build(Image::plain(5, 3, [0; 4]), TextureRole::Data, None);
        assert_eq!(sizes(&chain), [(5, 3), (2, 1), (1, 1)]);
        assert_eq!(chain.byte_count(), (5 * 3 + 2 + 1) * BYTES_PER_PIXEL);
        assert_eq!(mip_level_count(5, 3), 3);
        assert_eq!(mip_level_count(4096, 4096), 13);
        assert_eq!(mip_level_count(1, 1), 1);
        let tall = MipChain::build(Image::plain(1, 4, [0; 4]), TextureRole::Data, None);
        assert_eq!(sizes(&tall), [(1, 4), (1, 2), (1, 1)]);
    }

    #[test]
    fn only_levels_that_halve_down_to_one_texel_make_a_chain() {
        let chain = MipChain::build(Image::plain(4, 2, [0; 4]), TextureRole::Data, None);
        assert_eq!(
            MipChain::from_levels(chain.levels().to_vec()),
            Ok(chain.clone())
        );
        assert_eq!(MipChain::from_levels(Vec::new()), Err(InvalidMipChain));
        let unfinished = chain.levels()[..2].to_vec();
        assert_eq!(MipChain::from_levels(unfinished), Err(InvalidMipChain));
        let mut wrong_size = chain.levels().to_vec();
        wrong_size[1] = Image::plain(2, 2, [0; 4]);
        assert_eq!(MipChain::from_levels(wrong_size), Err(InvalidMipChain));
        let mut too_long = chain.levels().to_vec();
        too_long.push(Image::plain(1, 1, [0; 4]));
        assert_eq!(MipChain::from_levels(too_long), Err(InvalidMipChain));
    }

    fn checker(width: u32, height: u32) -> Image {
        Image::from_fn(width, height, |x, y| {
            if (x + y).is_multiple_of(2) {
                [0, 0, 0, 255]
            } else {
                [255, 255, 255, 255]
            }
        })
    }

    #[test]
    fn colours_are_averaged_as_light_and_data_plainly() {
        /// sRGB byte of half the light of white: 0.7354 * 255, rounded.
        const HALF_LIGHT: u8 = 188;
        for role in [TextureRole::BaseColour, TextureRole::Emissive] {
            let chain = MipChain::build(checker(4, 4), role, None);
            assert_eq!(
                texel(&chain.levels()[1], 1, 1),
                [HALF_LIGHT, HALF_LIGHT, HALF_LIGHT, 255]
            );
            assert_eq!(
                texel(&chain.levels()[2], 0, 0),
                [HALF_LIGHT, HALF_LIGHT, HALF_LIGHT, 255]
            );
        }
        for role in [TextureRole::Data, TextureRole::Height] {
            let data = MipChain::build(checker(4, 4), role, None);
            assert_eq!(texel(&data.levels()[1], 0, 1), [128, 128, 128, 255]);
        }
    }

    #[test]
    fn a_plain_colour_keeps_its_value_at_every_level() {
        let colour = [17, 99, 230, 41];
        for role in TextureRole::ALL {
            let chain = MipChain::build(Image::plain(7, 5, colour), role, None);
            for level in chain.levels() {
                if role == TextureRole::Normal {
                    assert_eq!(texel(level, 0, 0)[ALPHA], colour[ALPHA]);
                } else {
                    assert_eq!(level, &Image::plain(level.width(), level.height(), colour));
                }
            }
        }
    }

    #[test]
    fn odd_sides_count_every_texel_once() {
        let row = Image::from_fn(3, 1, |x, _| {
            let value = [0, 90, 180][x as usize];
            [value, value, value, value]
        });
        let chain = MipChain::build(row, TextureRole::Data, None);
        assert_eq!(chain.levels()[1], Image::plain(1, 1, [90; 4]));
        let square = Image::from_fn(3, 3, |x, y| [u8::try_from(x * 3 + y).unwrap() * 10; 4]);
        let chain = MipChain::build(square, TextureRole::Data, None);
        assert_eq!(chain.levels()[1], Image::plain(1, 1, [40; 4]));
    }

    fn decoded_normal(texel: Rgba8) -> Vec3 {
        Vec3::from_array([texel[0], texel[1], texel[2]].map(normal_component))
    }

    #[test]
    fn normals_stay_unit_length_at_every_level() {
        /// How far from 1 the length of a stored normal may be.
        const LENGTH_TOLERANCE: f32 = 0.02;
        /// Width of a bump, in texels.
        const BUMP_WIDTH: f32 = 9.0;
        /// Length of a bump, in texels.
        const BUMP_LENGTH: f32 = 7.0;
        /// Steepest slope of a bump.
        const BUMP_STEEPNESS: f32 = 3.0;
        let bumps = Image::from_fn(67, 45, |column, row| {
            let across = coordinate(column) / BUMP_WIDTH * TAU;
            let along = coordinate(row) / BUMP_LENGTH * TAU;
            let slope = Vec3::new(
                -BUMP_STEEPNESS * across.cos() * along.sin(),
                -BUMP_STEEPNESS * across.sin() * along.cos(),
                1.0,
            );
            let [x, y, z] = slope.normalize().to_array().map(normal_byte);
            [x, y, z, 255]
        });
        let chain = MipChain::build(bumps, TextureRole::Normal, None);
        assert_eq!(chain.levels().len(), 7);
        for level in chain.levels() {
            for texel in level.pixels().as_chunks::<BYTES_PER_PIXEL>().0 {
                let length = decoded_normal(*texel).length();
                assert!((length - 1.0).abs() < LENGTH_TOLERANCE, "{length}");
            }
        }
    }

    #[test]
    fn normals_that_cancel_out_point_straight_out() {
        let opposite = Image::from_fn(2, 1, |x, _| {
            if x == 0 {
                [255, 0, 128, 255]
            } else {
                [0, 255, 128, 255]
            }
        });
        let chain = MipChain::build(opposite, TextureRole::Normal, None);
        assert_eq!(texel(&chain.levels()[1], 0, 0), [128, 128, 255, 255]);
    }

    /// Thin grass-like blades at random places and angles, with a soft edge,
    /// over a faint, noisy background.
    fn grass() -> Image {
        /// Number of blades crossing the texture.
        const BLADES: usize = 24;
        /// Side of the texture, in texels.
        const SIDE: u32 = 256;
        /// Distance from the middle of a blade at which its alpha fades to
        /// nothing, in texels.
        const BLADE_REACH: f32 = 1.5;
        /// Alpha of the middle of a blade, before noise.
        const BLADE_ALPHA: f32 = 215.0;
        /// Largest alpha the noise adds.
        const NOISE_ALPHA: f32 = 40.0;
        let mut random = SeededRandom::new(11);
        let side = coordinate(SIDE);
        let blades: Vec<(Vec2, Vec2)> = (0..BLADES)
            .map(|_| {
                let point = Vec2::new(random.unit(), random.unit()) * side;
                (point, Vec2::from_angle(random.unit() * TAU).perp())
            })
            .collect();
        let noise: Vec<f32> = (0..SIDE * SIDE).map(|_| random.unit()).collect();
        Image::from_fn(SIDE, SIDE, |x, y| {
            let place = Vec2::new(coordinate(x), coordinate(y));
            let distance = blades
                .iter()
                .map(|(point, across)| (place - *point).dot(*across).abs())
                .fold(f32::INFINITY, f32::min);
            let blade = (BLADE_REACH - distance).clamp(0.0, 1.0);
            let alpha = blade * BLADE_ALPHA + noise[(y * SIDE + x) as usize] * NOISE_ALPHA;
            [40, 120, 30, nearest_byte(alpha)]
        })
    }

    fn largest_coverage_drift(chain: &MipChain) -> f32 {
        let target = alpha_coverage(&chain.levels()[0], CUTOUT);
        chain
            .levels()
            .iter()
            .filter(|level| level.width() >= 8 && level.height() >= 8)
            .map(|level| (alpha_coverage(level, CUTOUT) - target).abs())
            .fold(0.0, f32::max)
    }

    #[test]
    fn cutouts_keep_the_share_of_texels_they_show() {
        /// Largest drift of coverage allowed when it is kept.
        const KEPT_DRIFT: f32 = 0.05;
        /// Drift that a plain average reaches on the same texture.
        const PLAIN_DRIFT: f32 = 0.1;
        let plain = MipChain::build(grass(), TextureRole::BaseColour, None);
        let kept = MipChain::build(grass(), TextureRole::BaseColour, Some(CUTOUT));
        let full = alpha_coverage(&kept.levels()[0], CUTOUT);
        assert!(full > 0.1 && full < 0.5, "{full}");
        let plain_drift = largest_coverage_drift(&plain);
        let kept_drift = largest_coverage_drift(&kept);
        assert!(plain_drift > PLAIN_DRIFT, "{plain_drift}");
        assert!(kept_drift < KEPT_DRIFT, "{kept_drift}");
        for (plain_level, kept_level) in plain.levels().iter().zip(kept.levels()) {
            let colour = |level: &Image| -> Vec<[u8; 3]> {
                level
                    .pixels()
                    .as_chunks::<BYTES_PER_PIXEL>()
                    .0
                    .iter()
                    .map(|t| [t[0], t[1], t[2]])
                    .collect()
            };
            assert_eq!(colour(plain_level), colour(kept_level));
        }
    }

    #[test]
    fn coverage_counts_the_texels_that_reach_the_threshold() {
        let image = Image::from_fn(4, 1, |x, _| [0, 0, 0, [0, 127, 128, 255][x as usize]]);
        assert!((alpha_coverage(&image, CUTOUT) - 0.5).abs() < f32::EPSILON);
        assert!((alpha_coverage(&image, 0.0) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn building_twice_gives_the_same_chain() {
        let first = MipChain::build(grass(), TextureRole::BaseColour, Some(CUTOUT));
        assert_eq!(
            first,
            MipChain::build(grass(), TextureRole::BaseColour, Some(CUTOUT))
        );
    }

    #[test]
    fn the_mean_luminance_of_a_map_is_its_mean_light() {
        assert!((mean_luminance(&Image::plain(4, 4, [255, 255, 255, 255])) - 1.0).abs() < 1e-5);
        assert!(mean_luminance(&Image::plain(4, 4, [0, 0, 0, 255])).abs() < 1e-9);
        // Half the texels white, half black: half the light, not the light
        // of a mid grey byte.
        let half = Image::from_fn(2, 1, |x, _| if x == 0 { [255; 4] } else { [0, 0, 0, 255] });
        assert!((mean_luminance(&half) - 0.5).abs() < 1e-5);
        let grey = mean_luminance(&Image::plain(1, 1, [128, 128, 128, 255]));
        assert!((grey - 0.2158).abs() < 1e-3, "{grey}");
        // Green weighs most.
        let green = mean_luminance(&Image::plain(1, 1, [0, 255, 0, 255]));
        assert!((green - 0.7152).abs() < 1e-4, "{green}");
    }

    #[test]
    fn only_colours_are_srgb() {
        let srgb: Vec<bool> = TextureRole::ALL.iter().map(|role| role.is_srgb()).collect();
        assert_eq!(srgb, [true, false, false, true, false, true]);
    }
}
