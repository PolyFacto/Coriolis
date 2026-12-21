//! The shading rules of the engine's standard material, as Unreal's Default
//! Lit shading model: a Lambert diffuse and a GGX specular lit by the sun,
//! and the sky as ambient light and reflection through the split-sum
//! approximation (Karis 2013, "Real Shading in Unreal Engine 4").
//!
//! The graphics card applies these rules in its shaders, pixel by pixel.
//! They are written here too, in the same terms, so that they are tested
//! without a graphics card. A change to one side is a change to the other.
//! What does not depend on the pixel is computed here once, at launch, and
//! handed to the shaders: the table of the environment BRDF, the light the
//! sky gives a matte surface as spherical harmonics, and the sky blurred by
//! roughness as a cube image.

use std::f32::consts::{PI, TAU};

use coriolis_core::math::{Vec2, Vec3};

use crate::interface::{LIGHT_COMPLEXITY_COLOURS, OVERDRAW_COLOURS};

/// Roughness below which highlights are clamped, so that a mirror still
/// has a finite highlight from the sun.
pub const MIN_ROUGHNESS: f32 = 0.03;

/// Reflectance of a dielectric at normal incidence (4 %), mixed with the
/// base colour by metal.
pub const DIELECTRIC_REFLECTANCE: f32 = 0.04;

/// Number of faces of a cube image, in Vulkan's order: +X, -X, +Y, -Y, +Z,
/// -Z.
pub const CUBE_FACE_COUNT: usize = 6;

/// Number of coefficients of second-order spherical harmonics: one for the
/// constant band, three for the linear band, five for the quadratic band.
pub const IRRADIANCE_COEFFICIENT_COUNT: usize = 9;

/// Smallest cosine between the normal and the viewer or the light that the
/// specular terms take, as Unreal's: a surface seen edge on keeps a finite
/// highlight instead of a division by zero.
pub(crate) const MIN_COSINE: f32 = 1e-5;

/// Exponent of Schlick's approximation of Fresnel's equations.
pub(crate) const FRESNEL_EXPONENT: i32 = 5;

/// Variance of the filter of a pixel in the space of the slopes of its
/// normals, Tokuyoshi and Kaplanyan's (2019) sigma squared: how much a
/// change of the normal from one pixel to the next roughens the surface the
/// pixel shades.
pub const PIXEL_FILTER_VARIANCE: f32 = 0.25;

/// Most that change may add to the square of a surface's alpha, their
/// threshold, so that the sharp edge between two faces does not turn a whole
/// pixel matte.
pub const MAX_FILTER_ALPHA_SQUARED: f32 = 0.18;

/// How much a light of some size widens a GGX lobe, from the sine of its
/// angular radius, as Unreal widens it for a source of that size (Karis
/// 2013, Unreal's `New_a2`).
pub const DISC_WIDENING: f32 = 0.25;

/// What is added to the cosine between the viewer and the half vector
/// before dividing by it in that widening, as Unreal's.
pub const DISC_WIDENING_BIAS: f32 = 0.001;

/// Position of the centre of a texel or of a cell of a grid within it.
const CELL_CENTRE: f32 = 0.5;

/// Bits of the radical inverse kept for the second coordinate of a
/// Hammersley point: as many as a 32-bit float holds exactly, so that the
/// coordinate stays below 1.
const RADICAL_INVERSE_BITS: u32 = f32::MANTISSA_DIGITS;

/// The solid angle a texel of a cube covers goes as one over this power of
/// one plus the squares of its coordinates across its face, from -1 to 1.
const SOLID_ANGLE_EXPONENT: f32 = 1.5;

/// The solid angle of the whole sphere, 4 pi.
const SPHERE_SOLID_ANGLE: f32 = 2.0 * TAU;

/// The spherical harmonic of the constant band: 1 / (2 sqrt(pi)).
const HARMONIC_CONSTANT: f32 = 0.282_095;

/// The factor of the three harmonics of the linear band: sqrt(3) / (2 sqrt(pi)).
const HARMONIC_LINEAR: f32 = 0.488_603;

/// The factor of the harmonics xy, yz and xz: sqrt(15) / (2 sqrt(pi)).
const HARMONIC_PRODUCT: f32 = 1.092_548;

/// The factor of the harmonic 3z^2 - 1: sqrt(5) / (4 sqrt(pi)).
const HARMONIC_ZONAL: f32 = 0.315_392;

/// The factor of the harmonic x^2 - y^2: sqrt(15) / (4 sqrt(pi)).
const HARMONIC_DIFFERENCE: f32 = 0.546_274;

/// Ramamoorthi and Hanrahan's convolution of each coefficient by the
/// clamped cosine (pi, 2 pi / 3, pi / 4 for bands 0, 1 and 2), divided by
/// pi so that the result is the radiance a white Lambert surface reflects.
const LAMBERT_CONVOLUTION: [f32; IRRADIANCE_COEFFICIENT_COUNT] = [
    1.0,
    2.0 / 3.0,
    2.0 / 3.0,
    2.0 / 3.0,
    0.25,
    0.25,
    0.25,
    0.25,
    0.25,
];

/// Each face of a cube image, in Vulkan's order, as the axis it is centred
/// on, the direction its horizontal texture coordinate grows along and the
/// direction its vertical one grows along (Vulkan's table "Cube map face
/// selection", read backwards).
const CUBE_FACE_AXES: [[Vec3; 3]; CUBE_FACE_COUNT] = [
    [Vec3::X, Vec3::NEG_Z, Vec3::NEG_Y],
    [Vec3::NEG_X, Vec3::Z, Vec3::NEG_Y],
    [Vec3::Y, Vec3::X, Vec3::Z],
    [Vec3::NEG_Y, Vec3::X, Vec3::NEG_Z],
    [Vec3::Z, Vec3::X, Vec3::NEG_Y],
    [Vec3::NEG_Z, Vec3::NEG_X, Vec3::NEG_Y],
];

/// Bits of the mantissa of a 32-bit float.
const F32_MANTISSA_BITS: u32 = f32::MANTISSA_DIGITS - 1;

/// Mask of the mantissa of a 32-bit float.
const F32_MANTISSA_MASK: u32 = (1 << F32_MANTISSA_BITS) - 1;

/// Mask of the exponent of a 32-bit float, once shifted down.
const F32_EXPONENT_MASK: u32 = 0xFF;

/// Bits of the mantissa of a half-precision float.
const F16_MANTISSA_BITS: u32 = 10;

/// Bits of the mantissa a 32-bit float loses in a half.
const MANTISSA_SHIFT: u32 = F32_MANTISSA_BITS - F16_MANTISSA_BITS;

/// Shift that takes the sign of a 32-bit float to that of a half.
const SIGN_SHIFT: u32 = 16;

/// The sign bit of a half.
const F16_SIGN: u32 = 0x8000;

/// The bits of a positive infinite half.
const F16_INFINITY: u32 = 0x7C00;

/// The bit that makes a half not-a-number quiet, so that it never reads as
/// infinity whatever mantissa it keeps.
const F16_QUIET_BIT: u32 = 0x0200;

/// Biased exponent of a 32-bit float minus that of the same value as a half
/// (127 - 15).
const EXPONENT_REBIAS: u32 = 112;

/// Smallest biased exponent of a 32-bit float that is a normal half.
const F16_MIN_NORMAL_EXPONENT: u32 = EXPONENT_REBIAS + 1;

/// Smallest biased exponent of a 32-bit float that is an infinite half
/// whatever its mantissa: a half's largest exponent, 31, is infinity.
const F16_OVERFLOW_EXPONENT: u32 = EXPONENT_REBIAS + 31;

/// Smallest biased exponent of a 32-bit float that may round to a nonzero
/// half: that of half the smallest subnormal half, 2^-25.
const F16_MIN_SUBNORMAL_EXPONENT: u32 = EXPONENT_REBIAS - F16_MANTISSA_BITS;

/// What a surface is made of at a pixel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Surface {
    /// Base colour, linear.
    pub base_colour: Vec3,
    /// Metal, between 0 (dielectric) and 1 (metal).
    pub metal: f32,
    /// Roughness, between 0 (mirror) and 1.
    pub roughness: f32,
    /// Unit normal, in the axes of the world.
    pub normal: Vec3,
}

impl Surface {
    /// Colour of the Lambert diffuse: a metal has none.
    #[must_use]
    pub fn diffuse_colour(&self) -> Vec3 {
        self.base_colour * (1.0 - self.metal)
    }

    /// Reflectance at normal incidence: 4 % for a dielectric, the base
    /// colour for a metal.
    #[must_use]
    pub fn specular_colour(&self) -> Vec3 {
        Vec3::splat(DIELECTRIC_REFLECTANCE).lerp(self.base_colour, self.metal)
    }
}

/// Schlick's approximation of the share of light reflected at an angle of
/// cosine `cos_theta` by a surface of reflectance `f0` at normal incidence.
#[must_use]
pub fn fresnel_schlick(f0: Vec3, cos_theta: f32) -> Vec3 {
    f0 + (Vec3::ONE - f0) * fresnel_weight(cos_theta)
}

/// GGX / Trowbridge-Reitz normal distribution, alpha = roughness^2
/// (roughness clamped to [`MIN_ROUGHNESS`]).
#[must_use]
pub fn ggx_distribution(n_dot_h: f32, roughness: f32) -> f32 {
    ggx_lobe(n_dot_h, alpha(roughness))
}

/// The GGX lobe of `alpha` at a cosine from its axis, Unreal's `D_GGX`.
#[must_use]
pub fn ggx_lobe(cosine: f32, alpha: f32) -> f32 {
    let alpha_squared = alpha * alpha;
    let cosine = cosine.clamp(0.0, 1.0);
    let denominator = cosine * cosine * (alpha_squared - 1.0) + 1.0;
    alpha_squared / (PI * denominator * denominator)
}

/// Height-correlated Smith visibility term V = G / (4 n.l n.v), Unreal's
/// `Vis_SmithJointApprox`. Both cosines are taken at least 1e-5, as Unreal
/// does, so that a surface seen edge on keeps a finite highlight.
#[must_use]
pub fn smith_visibility(n_dot_v: f32, n_dot_l: f32, roughness: f32) -> f32 {
    let alpha = alpha(roughness);
    let n_dot_v = n_dot_v.clamp(MIN_COSINE, 1.0);
    let n_dot_l = n_dot_l.clamp(MIN_COSINE, 1.0);
    let view = n_dot_l * (n_dot_v * (1.0 - alpha) + alpha);
    let light = n_dot_v * (n_dot_l * (1.0 - alpha) + alpha);
    0.5 / (view + light)
}

/// The roughness a pixel shades with: its own, widened by `normal_change`,
/// the sum of the squared changes of its unit normal to the next pixel
/// across and to the next pixel down (Tokuyoshi and Kaplanyan 2019, Unreal's
/// Normal Curvature to Roughness). A highlight smaller than a pixel, such as
/// the sun on a smooth sphere, then spreads over a pixel or two instead of
/// flickering as the view moves; a flat surface keeps its roughness.
#[must_use]
pub fn filtered_roughness(roughness: f32, normal_change: f32) -> f32 {
    let kernel =
        (2.0 * PIXEL_FILTER_VARIANCE * normal_change.max(0.0)).min(MAX_FILTER_ALPHA_SQUARED);
    let alpha = roughness.clamp(0.0, 1.0).powi(2);
    (alpha * alpha + kernel).min(1.0).sqrt().sqrt()
}

/// The square of the alpha of the GGX lobe that reflects a light seen as a
/// disc of angular radius of sine `sin_radius`, the sun or the moon, rather
/// than as a point: `alpha` widened as Unreal widens it for a source of that
/// size, at the cosine `v_dot_h` between the viewer and the half vector. A
/// mirror then shows the sun as a small disc of finite brightness. Zero
/// leaves the lobe as it is.
#[must_use]
pub fn disc_alpha_squared(alpha: f32, sin_radius: f32, v_dot_h: f32) -> f32 {
    alpha * alpha
        + DISC_WIDENING * sin_radius * (3.0 * alpha + sin_radius)
            / (v_dot_h.max(0.0) + DISC_WIDENING_BIAS)
}

/// Light a surface reflects towards the viewer from a directional light of
/// `radiance` (Lambert + GGX), given the unit direction to the viewer and
/// the unit direction to the light, a disc of angular radius of sine
/// `sin_radius` (see [`disc_alpha_squared`]). Diffuse is
/// `(1 - metal) * base_colour / PI`; the specular reflectance at normal
/// incidence is `mix(DIELECTRIC_REFLECTANCE, base_colour, metal)`. Returns
/// `radiance * (diffuse + specular) * n.l`, zero when the light is behind
/// the surface.
#[must_use]
pub fn direct_light(
    surface: &Surface,
    to_viewer: Vec3,
    to_light: Vec3,
    radiance: Vec3,
    sin_radius: f32,
) -> Vec3 {
    let n_dot_l = surface.normal.dot(to_light);
    if n_dot_l <= 0.0 {
        return Vec3::ZERO;
    }
    let n_dot_v = surface.normal.dot(to_viewer);
    let half = (to_viewer + to_light).normalize_or(surface.normal);
    let n_dot_h = surface.normal.dot(half);
    let v_dot_h = to_viewer.dot(half);
    let widened = disc_alpha_squared(alpha(surface.roughness), sin_radius, v_dot_h).sqrt();
    let specular = fresnel_schlick(surface.specular_colour(), v_dot_h)
        * ggx_lobe(n_dot_h, widened)
        * smith_visibility(n_dot_v, n_dot_l, surface.roughness);
    radiance * (surface.diffuse_colour() / PI + specular) * n_dot_l
}

/// The split-sum environment BRDF (Karis 2013): (scale, bias) such that the
/// specular reflection of the environment is prefiltered * (f0 * scale +
/// bias). Importance-samples GGX with `samples` samples (at least one) of
/// the Hammersley set, so the result is deterministic.
#[must_use]
pub fn environment_brdf(n_dot_v: f32, roughness: f32, samples: u32) -> [f32; 2] {
    let n_dot_v = n_dot_v.clamp(MIN_COSINE, 1.0);
    // The normal is +Z and the viewer in the plane XZ.
    let view = Vec3::new((1.0 - n_dot_v * n_dot_v).sqrt(), 0.0, n_dot_v);
    let alpha = alpha(roughness);
    let count = samples.max(1);
    let mut scale = 0.0;
    let mut bias = 0.0;
    for index in 0..count {
        let half = ggx_half_vector(hammersley(index, count), alpha);
        let v_dot_h = view.dot(half);
        let n_dot_l = (2.0 * v_dot_h * half - view).z;
        if n_dot_l > 0.0 {
            // The specular times n.l over the probability of the light
            // direction, D n.h / (4 v.h), with Fresnel left out.
            let weight =
                smith_visibility(n_dot_v, n_dot_l, roughness) * 4.0 * n_dot_l * v_dot_h / half.z;
            let fresnel = fresnel_weight(v_dot_h);
            scale += (1.0 - fresnel) * weight;
            bias += fresnel * weight;
        }
    }
    [scale / as_f32(count), bias / as_f32(count)]
}

/// The table of [`environment_brdf`] over `size` x `size` texel centres:
/// `index = roughness_row * size + n_dot_v_column`, both from
/// `(i + 0.5) / size`.
#[must_use]
pub fn environment_brdf_table(size: u32, samples: u32) -> Vec<[f32; 2]> {
    (0..size)
        .flat_map(|row| {
            (0..size).map(move |column| {
                environment_brdf(cell_centre(column, size), cell_centre(row, size), samples)
            })
        })
        .collect()
}

/// Second-order spherical harmonics of the light a white Lambert surface
/// reflects, as a function of its normal, from the sky whose radiance
/// (linear) along each unit direction `sky` gives: [`evaluate_irradiance`]
/// of them gives (1/PI) * integral of radiance * max(n.l, 0), so that a
/// constant sky of radiance L gives L. As the shaders of the sky do, the
/// sky is read at the centre of each texel of a cube of `face_size` texels
/// a side (at least one), each texel weighed by the solid angle it covers
/// and the whole scaled to the sphere, then convolved with Ramamoorthi and
/// Hanrahan's constants.
#[must_use]
pub fn irradiance_coefficients(
    sky: impl Fn(Vec3) -> Vec3,
    face_size: u32,
) -> [Vec3; IRRADIANCE_COEFFICIENT_COUNT] {
    let size = face_size.max(1);
    let mut sums = [Vec3::ZERO; IRRADIANCE_COEFFICIENT_COUNT];
    let mut total_solid_angle = 0.0;
    for face in 0..CUBE_FACE_COUNT {
        for row in 0..size {
            for column in 0..size {
                let (u, v) = (cell_centre(column, size), cell_centre(row, size));
                let (across, down) = (2.0 * u - 1.0, 2.0 * v - 1.0);
                let solid_angle = (1.0 + across * across + down * down).powf(-SOLID_ANGLE_EXPONENT);
                let direction = cube_direction(face, u, v);
                let radiance = sky(direction) * solid_angle;
                for (sum, harmonic) in sums.iter_mut().zip(harmonics(direction)) {
                    *sum += radiance * harmonic;
                }
                total_solid_angle += solid_angle;
            }
        }
    }
    let scale = SPHERE_SOLID_ANGLE / total_solid_angle;
    for (sum, convolution) in sums.iter_mut().zip(LAMBERT_CONVOLUTION) {
        *sum *= scale * convolution;
    }
    sums
}

/// What the shaders of the sky multiply each sum of radiance times
/// [`harmonic_polynomials`] by, scaled to the sphere, to give the
/// coefficients the shaders that light surfaces read: the factor of each
/// harmonic twice, once for the projection and once folded for the
/// evaluation, times its Lambert convolution.
pub(crate) fn harmonic_weights() -> [f32; IRRADIANCE_COEFFICIENT_COUNT] {
    let mut weights = LAMBERT_CONVOLUTION;
    for (weight, factor) in weights.iter_mut().zip(HARMONIC_FACTORS) {
        *weight *= factor * factor;
    }
    weights
}

/// The light a white Lambert surface of unit `normal` reflects, from the
/// coefficients of [`irradiance_coefficients`].
#[must_use]
pub fn evaluate_irradiance(
    coefficients: &[Vec3; IRRADIANCE_COEFFICIENT_COUNT],
    normal: Vec3,
) -> Vec3 {
    coefficients
        .iter()
        .zip(harmonics(normal))
        .map(|(coefficient, harmonic)| *coefficient * harmonic)
        .sum()
}

/// The unit direction through the texel at (`u`, `v`) in 0..1 (u right,
/// v down, as texel rows) of a face, following Vulkan's cube map selection
/// rules (+X: sc=-z, tc=-y; -X: sc=+z, tc=-y; +Y: sc=+x, tc=+z; -Y: sc=+x,
/// tc=-z; +Z: sc=+x, tc=-y; -Z: sc=-x, tc=-y; s = (sc/|ma| + 1)/2, t =
/// (tc/|ma| + 1)/2). Directions are those the shaders sample with, in the
/// axes of the world: the +Z face is the sky straight up.
///
/// # Panics
///
/// When `face` is not below [`CUBE_FACE_COUNT`].
#[must_use]
pub fn cube_direction(face: usize, u: f32, v: f32) -> Vec3 {
    let [axis, across, down] = CUBE_FACE_AXES[face];
    (axis + across * (2.0 * u - 1.0) + down * (2.0 * v - 1.0)).normalize()
}

/// The sky as a cube image with levels of decreasing size, each blurred by
/// a rougher GGX lobe: what the shaders sample, at the level of a pixel's
/// roughness, for its reflection of the sky.
#[derive(Debug, Clone, PartialEq)]
pub struct PrefilteredSky {
    /// Side of a face of the first level, in texels.
    face_size: u32,
    /// Number of levels.
    level_count: u32,
    /// Texels of each face of each level, level after level, the faces of
    /// a level in Vulkan's order, each row by row from the top.
    faces: Vec<Vec<Vec3>>,
}

impl PrefilteredSky {
    /// Builds the sky whose radiance (linear) along each unit direction
    /// `sky` gives as a cube image of `level_count` levels (at least
    /// one, at most a full chain of mip levels), the first `face_size`
    /// texels a side (at least one), each next level half the one before.
    /// Level k is the sky prefiltered by the GGX lobe of roughness
    /// `k / (level_count - 1)`, by importance sampling with `samples` samples per
    /// texel (at least one), view = normal = reflection direction as in
    /// Karis' split sum, weighted by n.l. Level 0 is the sky itself at texel
    /// centres. Texels are linear RGB radiance.
    #[must_use]
    pub fn build(
        sky: impl Fn(Vec3) -> Vec3,
        face_size: u32,
        level_count: u32,
        samples: u32,
    ) -> Self {
        let face_size = face_size.max(1);
        let full_chain = u32::BITS - face_size.leading_zeros();
        let level_count = level_count.clamp(1, full_chain);
        let samples = samples.max(1);
        let mut faces = Vec::new();
        for level in 0..level_count {
            let size = (face_size >> level).max(1);
            let alpha = alpha(roughness_of_level(level, level_count));
            for face in 0..CUBE_FACE_COUNT {
                let texels = (0..size)
                    .flat_map(|row| {
                        (0..size).map(move |column| {
                            cube_direction(face, cell_centre(column, size), cell_centre(row, size))
                        })
                    })
                    .map(|direction| {
                        if level == 0 {
                            sky(direction)
                        } else {
                            prefiltered_radiance(&sky, direction, alpha, samples)
                        }
                    })
                    .collect();
                faces.push(texels);
            }
        }
        Self {
            face_size,
            level_count,
            faces,
        }
    }

    /// Side of a face of the first level, in texels.
    #[must_use]
    pub fn face_size(&self) -> u32 {
        self.face_size
    }

    /// Number of levels.
    #[must_use]
    pub fn level_count(&self) -> u32 {
        self.level_count
    }

    /// Texels of one face of one level, row by row from the top, as linear
    /// RGB. A face of level k is `face_size >> k` texels a side, at least one.
    ///
    /// # Panics
    ///
    /// When `level` is not below the number of levels or `face` not below
    /// [`CUBE_FACE_COUNT`].
    #[must_use]
    pub fn texels(&self, level: u32, face: usize) -> &[Vec3] {
        assert!(
            level < self.level_count && face < CUBE_FACE_COUNT,
            "no face {face} of level {level}"
        );
        &self.faces[level as usize * CUBE_FACE_COUNT + face]
    }

    /// Roughness the level `level` stands for: `level / (level_count - 1)`.
    #[must_use]
    pub fn level_roughness(&self, level: u32) -> f32 {
        roughness_of_level(level, self.level_count)
    }

    /// The level, fractional, to sample for a surface of `roughness`: the
    /// inverse of [`Self::level_roughness`].
    #[must_use]
    pub fn roughness_level(&self, roughness: f32) -> f32 {
        roughness.clamp(0.0, 1.0) * as_f32(self.level_count - 1)
    }
}

/// The bits of the half-precision float nearest to `value`: rounded to
/// nearest even, infinite when too large, signed zero below half the
/// smallest subnormal, and not-a-number when `value` is.
#[must_use]
pub fn f16_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = (bits >> SIGN_SHIFT) & F16_SIGN;
    let exponent = (bits >> F32_MANTISSA_BITS) & F32_EXPONENT_MASK;
    let mantissa = bits & F32_MANTISSA_MASK;
    let magnitude = if exponent == F32_EXPONENT_MASK {
        if mantissa == 0 {
            F16_INFINITY
        } else {
            F16_INFINITY | F16_QUIET_BIT | (mantissa >> MANTISSA_SHIFT)
        }
    } else if exponent >= F16_OVERFLOW_EXPONENT {
        F16_INFINITY
    } else if exponent >= F16_MIN_NORMAL_EXPONENT {
        // A carry out of the mantissa raises the exponent, up to infinity.
        let truncated =
            ((exponent - EXPONENT_REBIAS) << F16_MANTISSA_BITS) | (mantissa >> MANTISSA_SHIFT);
        round_to_nearest_even(truncated, mantissa, MANTISSA_SHIFT)
    } else if exponent >= F16_MIN_SUBNORMAL_EXPONENT {
        // The implicit leading one becomes explicit in a subnormal half.
        let shift = MANTISSA_SHIFT + F16_MIN_NORMAL_EXPONENT - exponent;
        let full = mantissa | (1 << F32_MANTISSA_BITS);
        round_to_nearest_even(full >> shift, full, shift)
    } else {
        0
    };
    let [_, _, high, low] = (sign | magnitude).to_be_bytes();
    u16::from_be_bytes([high, low])
}

/// `truncated`, the bits of `full` above its lowest `shift` bits, rounded
/// to nearest even by those bits.
fn round_to_nearest_even(truncated: u32, full: u32, shift: u32) -> u32 {
    let halfway = 1 << (shift - 1);
    let rest = full & ((1 << shift) - 1);
    if rest > halfway || (rest == halfway && truncated & 1 == 1) {
        truncated + 1
    } else {
        truncated
    }
}

/// The alpha of GGX for a roughness: its square, roughness clamped to
/// [`MIN_ROUGHNESS`].
fn alpha(roughness: f32) -> f32 {
    roughness.clamp(MIN_ROUGHNESS, 1.0).powi(2)
}

/// The weight of the grazing reflectance in Schlick's approximation.
fn fresnel_weight(cos_theta: f32) -> f32 {
    (1.0 - cos_theta.clamp(0.0, 1.0)).powi(FRESNEL_EXPONENT)
}

/// The factor of each second-order spherical harmonic, in the order of
/// [`harmonic_polynomials`]. The coefficients the shaders read are
/// multiplied by them, so that the shaders evaluate the polynomials alone.
pub(crate) const HARMONIC_FACTORS: [f32; IRRADIANCE_COEFFICIENT_COUNT] = [
    HARMONIC_CONSTANT,
    HARMONIC_LINEAR,
    HARMONIC_LINEAR,
    HARMONIC_LINEAR,
    HARMONIC_PRODUCT,
    HARMONIC_PRODUCT,
    HARMONIC_ZONAL,
    HARMONIC_PRODUCT,
    HARMONIC_DIFFERENCE,
];

/// The second-order spherical harmonics in a unit direction without their
/// factors, in the order the shaders read them: (l, m) = (0, 0), (1, -1),
/// (1, 0), (1, 1), (2, -2), (2, -1), (2, 0), (2, 1), (2, 2), that is 1, y,
/// z, x, xy, yz, 3z^2 - 1, xz, x^2 - y^2.
pub(crate) fn harmonic_polynomials(direction: Vec3) -> [f32; IRRADIANCE_COEFFICIENT_COUNT] {
    let Vec3 { x, y, z } = direction;
    [
        1.0,
        y,
        z,
        x,
        x * y,
        y * z,
        3.0 * z * z - 1.0,
        x * z,
        x * x - y * y,
    ]
}

/// The second-order spherical harmonics in a unit direction, in the order
/// of [`harmonic_polynomials`], with their factors.
fn harmonics(direction: Vec3) -> [f32; IRRADIANCE_COEFFICIENT_COUNT] {
    let mut values = harmonic_polynomials(direction);
    for (value, factor) in values.iter_mut().zip(HARMONIC_FACTORS) {
        *value *= factor;
    }
    values
}

/// Height a layer without a height map stands at, and the first layer
/// when it has none: mid-way between the lowest and the highest.
pub const LAYER_NEUTRAL_HEIGHT: f32 = 0.5;

/// Contrast of the transitions between layers at a sharpness of 1: the
/// share of a layer goes from 0 to 1 over a sixteenth of the paint.
pub const LAYER_MAX_CONTRAST: f32 = 16.0;

/// The share of a layer around which its transition turns, and what takes
/// a difference of heights, from -1 to 1, to a value from 0 to 1 around it.
const LAYER_TRANSITION_MIDDLE: f32 = 0.5;

/// Colour of the layers view for a surface whose material is not layered:
/// a neutral grey.
pub const NOT_LAYERED_GREY: Vec3 = Vec3::splat(0.5);

/// The contrast of the transitions of a layered material of `sharpness`,
/// from 0 to 1: 1, a transition as wide as the paint allows, up to
/// [`LAYER_MAX_CONTRAST`].
#[must_use]
pub fn layer_contrast(sharpness: f32) -> f32 {
    1.0 + sharpness.clamp(0.0, 1.0) * (LAYER_MAX_CONTRAST - 1.0)
}

/// The share of a layer laid with `paint`, from 0 to 1, over what is below
/// it, which stands at `below`: a height lerp, as Unreal's `HeightLerp`. A
/// layer with a `height` comes first where it stands higher than what is
/// below, in the joints of a brick wall for a layer over bricks, and covers
/// everything once fully painted; `contrast` sharpens the transition. A
/// layer without a height blends evenly with its paint. No paint never
/// shows the layer and full paint always does.
#[must_use]
pub fn layer_share(below: f32, height: Option<f32>, paint: f32, contrast: f32) -> f32 {
    let paint = paint.clamp(0.0, 1.0);
    let Some(height) = height else {
        return paint;
    };
    // How much higher the layer stands, from 0 (far lower) to 1 (far
    // higher), moved by the paint so that 0 shows nothing and 1 everything.
    let higher = (height - below) * LAYER_TRANSITION_MIDDLE + LAYER_TRANSITION_MIDDLE;
    let reach = (higher + 2.0 * paint - 1.0).clamp(0.0, 1.0);
    ((reach - LAYER_TRANSITION_MIDDLE) * contrast + LAYER_TRANSITION_MIDDLE).clamp(0.0, 1.0)
}

/// The share of each of the three layers of a layered material at a point:
/// the first under everything, the second laid with `red`, the third over
/// both with `green`. `heights` are those of the layers there, none for a
/// layer without a height map. The shares add up to 1.
#[must_use]
pub fn layer_shares(heights: [Option<f32>; 3], red: f32, green: f32, contrast: f32) -> Vec3 {
    let height_of = |layer: Option<f32>| layer.unwrap_or(LAYER_NEUTRAL_HEIGHT);
    let first = height_of(heights[0]);
    let second = layer_share(first, heights[1], red, contrast);
    let below_third = first + (height_of(heights[1]) - first) * second;
    let third = layer_share(below_third, heights[2], green, contrast);
    Vec3::new(
        (1.0 - second) * (1.0 - third),
        second * (1.0 - third),
        third,
    )
}

/// Colour of the texel-density view for a density an octave or more below
/// the target.
pub const DENSITY_TOO_LOW: Vec3 = Vec3::new(0.0, 0.0, 1.0);

/// Colour of the texel-density view for a density on the target.
pub const DENSITY_ON_TARGET: Vec3 = Vec3::new(0.0, 1.0, 0.0);

/// Colour of the texel-density view for a density an octave or more above
/// the target.
pub const DENSITY_TOO_HIGH: Vec3 = Vec3::new(1.0, 0.0, 0.0);

/// Colour of the texel-density view for a surface without a base colour
/// map: a neutral grey.
pub const NO_DENSITY_GREY: Vec3 = Vec3::splat(0.5);

/// The colour the texel-density view gives a surface that shows
/// `texels_per_metre` texels of its base colour map per metre, against
/// `target`: blue an octave or more under, green on it, red an octave or
/// more above, mixed in between along the octaves. The shaders lay a
/// checker of the texels over it.
#[must_use]
pub fn texel_density_colour(texels_per_metre: f32, target: f32) -> Vec3 {
    let octaves = (texels_per_metre / target).log2().clamp(-1.0, 1.0);
    if octaves < 0.0 {
        DENSITY_ON_TARGET.lerp(DENSITY_TOO_LOW, -octaves)
    } else {
        DENSITY_ON_TARGET.lerp(DENSITY_TOO_HIGH, octaves)
    }
}

/// How far around a leaf the light behind it wraps, Unreal's `Wrap` of the
/// Two Sided Foliage model: a leaf lit edge on, or a little from the front,
/// still lets some through.
pub const FOLIAGE_WRAP: f32 = 0.5;

/// The alpha of the GGX lobe through which a leaf scatters the light behind
/// it towards the viewer, Unreal's: brightest looking straight at the light
/// through the leaf.
pub const FOLIAGE_SCATTER_ALPHA: f32 = 0.6;

/// The light a leaf of unit `normal` lets through towards the viewer from a
/// directional light of `radiance` behind it, Unreal's Two Sided Foliage:
/// the light wrapped around the back of the leaf, scattered through it
/// towards the viewer, in its `subsurface` colour. Nothing comes through
/// when the light is in front of the leaf.
#[must_use]
pub fn foliage_transmission(
    normal: Vec3,
    to_viewer: Vec3,
    to_light: Vec3,
    radiance: Vec3,
    subsurface: Vec3,
) -> Vec3 {
    let wrapped =
        ((FOLIAGE_WRAP - normal.dot(to_light)) / (1.0 + FOLIAGE_WRAP).powi(2)).clamp(0.0, 1.0);
    let scatter = ggx_lobe(-to_viewer.dot(to_light), FOLIAGE_SCATTER_ALPHA);
    radiance * wrapped * scatter * subsurface
}

/// The share of each colour of the light from behind that comes through a
/// pane of glass: what its dirt does not cover, what is not reflected at
/// that angle (Schlick's Fresnel for a dielectric, `cos_view` the cosine
/// between the normal and the viewer), what its clear part does not hide,
/// tinted. Head on, clean, clear and untinted, 96 % comes through; at a
/// grazing angle, nothing.
#[must_use]
pub fn glass_transmittance(coverage: f32, opacity: f32, tint: Vec3, cos_view: f32) -> Vec3 {
    let reflected = fresnel_schlick(Vec3::splat(DIELECTRIC_REFLECTANCE), cos_view);
    tint * (1.0 - coverage.clamp(0.0, 1.0))
        * (Vec3::ONE - reflected)
        * (1.0 - opacity.clamp(0.0, 1.0))
}

/// Number of colours of the overdraw view.
pub const OVERDRAW_RAMP_STEPS: usize = OVERDRAW_COLOURS as usize;

/// The colours of the overdraw view, on the screen, for a pixel drawn as
/// many times as the place of the colour, the last for that many times or
/// more: black where nothing is drawn, then dark blue for once, green,
/// yellow, red, and white for five times or more, as Unreal's Quad
/// Overdraw.
pub const OVERDRAW_RAMP: [Vec3; OVERDRAW_RAMP_STEPS] = [
    Vec3::ZERO,
    Vec3::new(0.0, 0.1, 0.5),
    Vec3::new(0.0, 0.8, 0.0),
    Vec3::new(1.0, 1.0, 0.0),
    Vec3::new(1.0, 0.0, 0.0),
    Vec3::ONE,
];

/// The colour of the overdraw view for a pixel drawn `count` times.
#[must_use]
pub fn overdraw_colour(count: u32) -> Vec3 {
    let last = OVERDRAW_RAMP_STEPS - 1;
    OVERDRAW_RAMP[usize::try_from(count).map_or(last, |count| count.min(last))]
}

/// What is added to the square of the distance to a point or spot light
/// before dividing by it, in square metres: Unreal's one square centimetre,
/// which keeps the light of a surface at the light finite.
pub const LIGHT_DISTANCE_BIAS: f32 = 1e-4;

/// The illuminance a point or spot light of one candela gives at a distance
/// whose square is `distance_squared`, in lux, as Unreal's inverse-square
/// falloff: one over the square of the distance, windowed so that it reaches
/// zero at the attenuation radius `radius`,
/// `saturate(1 - (d / r)^4)^2 / (d^2 + LIGHT_DISTANCE_BIAS)`. Nothing at
/// the radius and beyond it.
#[must_use]
pub fn distance_falloff(distance_squared: f32, radius: f32) -> f32 {
    let ratio_squared = distance_squared / (radius * radius);
    let window = (1.0 - ratio_squared * ratio_squared).clamp(0.0, 1.0);
    window * window / (distance_squared + LIGHT_DISTANCE_BIAS)
}

/// The share of the light of a spot that leaves it at an angle of cosine
/// `cos_angle` from where it points, as Unreal's:
/// `saturate((cos_angle - cos_outer) * cone_scale)^2`, `cone_scale` being
/// one over the difference between the cosines of the inner and the outer
/// half angles. All of it inside the inner angle, nothing beyond the outer.
#[must_use]
pub fn spot_cone(cos_angle: f32, cos_outer: f32, cone_scale: f32) -> f32 {
    let share = ((cos_angle - cos_outer) * cone_scale).clamp(0.0, 1.0);
    share * share
}

/// Number of colours of the light complexity view.
pub const LIGHT_COMPLEXITY_RAMP_STEPS: usize = LIGHT_COMPLEXITY_COLOURS as usize;

/// The colours of the light complexity view, on the screen, for a pixel
/// reached by as many point and spot lights as the place of the colour, the
/// last for that many or more: Unreal's `LightComplexityColors` of
/// `BaseEngine.ini`, from black for none through blue, green, yellow, orange
/// and red to near white.
pub const LIGHT_COMPLEXITY_RAMP: [Vec3; LIGHT_COMPLEXITY_RAMP_STEPS] = [
    Vec3::ZERO,
    Vec3::new(0.0, 0.0, 0.4),
    Vec3::new(0.0, 0.3, 1.0),
    Vec3::new(0.0, 0.7, 0.4),
    Vec3::new(0.0, 1.0, 0.0),
    Vec3::new(0.8, 0.8, 0.0),
    Vec3::new(1.0, 0.3, 0.0),
    Vec3::new(0.7, 0.0, 0.0),
    Vec3::new(0.5, 0.0, 0.5),
    Vec3::new(0.7, 0.3, 0.7),
    Vec3::new(1.0, 0.9, 0.9),
];

/// The colour of the light complexity view for a pixel reached by `count`
/// lights.
#[must_use]
pub fn light_complexity_colour(count: u32) -> Vec3 {
    let last = LIGHT_COMPLEXITY_RAMP_STEPS - 1;
    LIGHT_COMPLEXITY_RAMP[usize::try_from(count).map_or(last, |count| count.min(last))]
}

/// Point `index` of a Hammersley set of `count` points in the unit square.
pub(crate) fn hammersley(index: u32, count: u32) -> Vec2 {
    let radical_inverse = as_f32(index.reverse_bits() >> (u32::BITS - RADICAL_INVERSE_BITS))
        / as_f32(1 << RADICAL_INVERSE_BITS);
    Vec2::new(as_f32(index) / as_f32(count), radical_inverse)
}

/// A half vector drawn from the GGX distribution of `alpha` around +Z, from
/// a point of the unit square.
fn ggx_half_vector(point: Vec2, alpha: f32) -> Vec3 {
    let (sin_phi, cos_phi) = (TAU * point.x).sin_cos();
    let cos_theta = ((1.0 - point.y) / (1.0 + (alpha * alpha - 1.0) * point.y)).sqrt();
    let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
    Vec3::new(sin_theta * cos_phi, sin_theta * sin_phi, cos_theta)
}

/// The sky seen in unit direction `normal` through the GGX lobe of
/// `alpha`, with the viewer and the reflection along the normal.
fn prefiltered_radiance(
    sky: &impl Fn(Vec3) -> Vec3,
    normal: Vec3,
    alpha: f32,
    samples: u32,
) -> Vec3 {
    let (tangent, bitangent) = normal.any_orthonormal_pair();
    let mut sum = Vec3::ZERO;
    let mut weight = 0.0;
    for index in 0..samples {
        let local = ggx_half_vector(hammersley(index, samples), alpha);
        let half = tangent * local.x + bitangent * local.y + normal * local.z;
        let light = 2.0 * normal.dot(half) * half - normal;
        let n_dot_l = normal.dot(light);
        if n_dot_l > 0.0 {
            sum += sky(light) * n_dot_l;
            weight += n_dot_l;
        }
    }
    if weight > 0.0 {
        sum / weight
    } else {
        sky(normal)
    }
}

/// Roughness level `level` of `level_count` stands for: 0 for the only
/// level of one.
fn roughness_of_level(level: u32, level_count: u32) -> f32 {
    if level_count > 1 {
        as_f32(level) / as_f32(level_count - 1)
    } else {
        0.0
    }
}

/// Where the centre of cell `index` of `count` lies, from 0 to 1.
fn cell_centre(index: u32, count: u32) -> f32 {
    (as_f32(index) + CELL_CENTRE) / as_f32(count)
}

/// A count as a float.
#[expect(
    clippy::cast_precision_loss,
    reason = "counts of texels, cells and samples stay below 2^24, where floats are exact"
)]
fn as_f32(count: u32) -> f32 {
    count as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atmosphere::{AtmosphereLight, SkyLights, sky_radiance};

    /// Relative tolerance of a numerical integral.
    const TOLERANCE: f32 = 0.01;

    /// Side of a face of the cube the sky is summed over, as the graphics
    /// card's.
    const FACE_SIZE: u32 = 32;

    /// The radiance of a sky the same everywhere.
    const CONSTANT_RADIANCE: Vec3 = Vec3::new(0.4, 0.5, 0.6);

    /// A sky of the same radiance everywhere.
    fn constant_sky(_: Vec3) -> Vec3 {
        CONSTANT_RADIANCE
    }

    /// The computed sky of an afternoon, seen from the ground, as the
    /// scenes are lit, in thousands of nits.
    fn afternoon_sky(direction: Vec3) -> Vec3 {
        let lights = SkyLights {
            sun: AtmosphereLight {
                direction: Vec3::new(-0.45, -0.6, 0.8),
                illuminance_lux: 120_000.0,
            },
            moon: AtmosphereLight {
                direction: Vec3::NEG_Z,
                illuminance_lux: 0.0,
            },
        };
        sky_radiance(direction, &lights, 0.0) / 1000.0
    }

    fn close(a: Vec3, b: Vec3, tolerance: f32) -> bool {
        (a - b).abs().max_element() <= tolerance * b.abs().max_element().max(1.0)
    }

    /// Midpoint-rule integral of `f` over the hemisphere around +Z, on a
    /// grid of rings of equal area times azimuths.
    fn integrate_hemisphere(rings: u32, azimuths: u32, f: impl Fn(Vec3) -> f32) -> f32 {
        let mut sum = 0.0;
        for ring in 0..rings {
            let up = cell_centre(ring, rings);
            let across = (1.0 - up * up).sqrt();
            for azimuth in 0..azimuths {
                let (sin, cos) = (TAU * cell_centre(azimuth, azimuths)).sin_cos();
                sum += f(Vec3::new(across * cos, across * sin, up));
            }
        }
        sum * TAU / as_f32(rings * azimuths)
    }

    /// The face and coordinates Vulkan's selection rules give a direction.
    fn face_and_coordinates(d: Vec3) -> (usize, f32, f32) {
        let a = d.abs();
        let (face, sc, tc, ma) = if a.x >= a.y && a.x >= a.z {
            if d.x > 0.0 {
                (0, -d.z, -d.y, a.x)
            } else {
                (1, d.z, -d.y, a.x)
            }
        } else if a.y >= a.z {
            if d.y > 0.0 {
                (2, d.x, d.z, a.y)
            } else {
                (3, d.x, -d.z, a.y)
            }
        } else if d.z > 0.0 {
            (4, d.x, -d.y, a.z)
        } else {
            (5, -d.x, -d.y, a.z)
        };
        (
            face,
            f32::midpoint(sc / ma, 1.0),
            f32::midpoint(tc / ma, 1.0),
        )
    }

    #[test]
    fn a_leaf_lets_the_sun_through_only_from_behind() {
        let normal = Vec3::Z;
        let radiance = Vec3::splat(3.0);
        let subsurface = Vec3::new(0.5, 1.0, 0.25);
        // The sun in front of the leaf, the viewer too: nothing through.
        let front = foliage_transmission(normal, Vec3::Z, Vec3::Z, radiance, subsurface);
        assert_eq!(front, Vec3::ZERO);
        // The sun behind it, the viewer looking at the sun through it: the
        // most, in the subsurface colour.
        let through = foliage_transmission(normal, Vec3::Z, Vec3::NEG_Z, radiance, subsurface);
        let peak = 1.0 / (PI * FOLIAGE_SCATTER_ALPHA * FOLIAGE_SCATTER_ALPHA);
        let wrapped = (1.0 + FOLIAGE_WRAP) / (1.0 + FOLIAGE_WRAP).powi(2);
        assert!(close(through, radiance * subsurface * wrapped * peak, 1e-5));
        // Looking away from the sun, less comes through.
        let aside = foliage_transmission(normal, Vec3::X, Vec3::NEG_Z, radiance, subsurface);
        assert!(aside.y > 0.0 && aside.y < through.y);
        // Edge on, the light wraps around a little.
        let edge = foliage_transmission(normal, Vec3::Z, Vec3::X, radiance, subsurface);
        assert!(edge.y > 0.0 && edge.y < through.y);
        // The distribution of a roughness is the lobe of its alpha.
        assert!((ggx_distribution(0.8, 0.5) - ggx_lobe(0.8, 0.25)).abs() < 1e-6);
    }

    #[test]
    fn clean_glass_lets_through_all_it_does_not_reflect_and_nothing_at_grazing_angles() {
        let white = Vec3::ONE;
        let head_on = glass_transmittance(0.0, 0.0, white, 1.0);
        assert!(close(
            head_on,
            Vec3::splat(1.0 - DIELECTRIC_REFLECTANCE),
            1e-6
        ));
        assert!(close(
            glass_transmittance(0.0, 0.0, white, 0.0),
            Vec3::ZERO,
            1e-6
        ));
        // The tint filters each colour.
        let green = Vec3::new(0.2, 0.9, 0.3);
        assert!(close(
            glass_transmittance(0.0, 0.0, green, 1.0),
            green * (1.0 - DIELECTRIC_REFLECTANCE),
            1e-6
        ));
        // Dirt and opacity hide their share.
        assert!(close(
            glass_transmittance(0.25, 0.5, white, 1.0),
            head_on * 0.75 * 0.5,
            1e-6
        ));
        assert_eq!(glass_transmittance(1.0, 0.0, white, 1.0), Vec3::ZERO);
        assert_eq!(glass_transmittance(0.0, 1.0, white, 1.0), Vec3::ZERO);
    }

    #[test]
    fn the_overdraw_view_goes_from_black_to_white() {
        assert_eq!(overdraw_colour(0), Vec3::ZERO);
        assert_eq!(overdraw_colour(1), OVERDRAW_RAMP[1]);
        assert_eq!(overdraw_colour(5), Vec3::ONE);
        assert_eq!(overdraw_colour(u32::MAX), Vec3::ONE);
        // Each step is brighter than the one before, but red after yellow.
        let brightness = |colour: Vec3| colour.element_sum();
        assert!(brightness(OVERDRAW_RAMP[1]) < brightness(OVERDRAW_RAMP[3]));
        assert!(brightness(OVERDRAW_RAMP[4]) < brightness(OVERDRAW_RAMP[5]));
    }

    #[test]
    fn the_light_complexity_view_goes_from_black_to_near_white() {
        assert_eq!(light_complexity_colour(0), Vec3::ZERO);
        assert_eq!(light_complexity_colour(4), Vec3::new(0.0, 1.0, 0.0));
        let last = LIGHT_COMPLEXITY_RAMP[LIGHT_COMPLEXITY_RAMP_STEPS - 1];
        assert_eq!(light_complexity_colour(10), last);
        assert_eq!(light_complexity_colour(u32::MAX), last);
        assert!(last.min_element() > 0.8);
    }

    #[test]
    fn the_falloff_of_a_light_is_the_inverse_square_well_inside_its_radius() {
        let radius = 100.0;
        for distance in [0.5_f32, 1.0, 2.0, 5.0] {
            let falloff = distance_falloff(distance * distance, radius);
            let inverse_square = 1.0 / (distance * distance);
            assert!(
                (falloff / inverse_square - 1.0).abs() < 1e-3,
                "{distance}: {falloff} against {inverse_square}"
            );
        }
        // Twice as far, a quarter of the light.
        let ratio = distance_falloff(4.0, radius) / distance_falloff(16.0, radius);
        assert!((ratio - 4.0).abs() < 1e-2, "{ratio}");
        // At the light itself, finite: one over the bias.
        assert!((distance_falloff(0.0, radius) - 1.0 / LIGHT_DISTANCE_BIAS).abs() < 1.0);
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "beyond its radius a light adds exactly nothing"
    )]
    fn the_falloff_of_a_light_reaches_nothing_at_its_radius_and_beyond() {
        let radius = 3.0;
        assert_eq!(distance_falloff(radius * radius, radius), 0.0);
        assert_eq!(distance_falloff(4.0 * radius * radius, radius), 0.0);
        assert_eq!(distance_falloff(1e6, radius), 0.0);
        // It falls all the way, without a step.
        let mut previous = f32::INFINITY;
        for step in 0..=300 {
            #[expect(clippy::cast_precision_loss, reason = "a small count")]
            let distance = radius * step as f32 / 300.0;
            let falloff = distance_falloff(distance * distance, radius);
            assert!(falloff <= previous && falloff >= 0.0, "{distance}");
            previous = falloff;
        }
        assert!(distance_falloff((0.99 * radius).powi(2), radius) < 1e-3);
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "beyond its outer angle a spot adds exactly nothing"
    )]
    fn a_spot_gives_all_its_light_inside_its_inner_angle_and_none_beyond_its_outer() {
        let (inner, outer) = (0.3_f32, 0.5_f32);
        let scale = 1.0 / (inner.cos() - outer.cos());
        for angle in [0.0_f32, 0.1, 0.29, 0.3] {
            assert!((spot_cone(angle.cos(), outer.cos(), scale) - 1.0).abs() < 1e-5);
        }
        for angle in [0.5_f32, 0.51, 1.0, 2.0, PI] {
            assert_eq!(spot_cone(angle.cos(), outer.cos(), scale), 0.0, "{angle}");
        }
        // In between, a smooth fall.
        let middle = spot_cone(0.4_f32.cos(), outer.cos(), scale);
        assert!(middle > 0.0 && middle < 1.0, "{middle}");
        assert!(spot_cone(0.35_f32.cos(), outer.cos(), scale) > middle);
    }

    #[test]
    fn fresnel_is_f0_head_on_and_tends_to_one_at_grazing_incidence() {
        let f0 = Vec3::new(0.04, 0.5, 0.9);
        assert!(close(fresnel_schlick(f0, 1.0), f0, 1e-6));
        assert!(close(fresnel_schlick(f0, 0.0), Vec3::ONE, 1e-6));
        let near_grazing = fresnel_schlick(f0, 0.01);
        assert!(near_grazing.cmpgt(Vec3::splat(0.95)).all());
    }

    #[test]
    fn ggx_covers_the_projected_hemisphere_exactly_once() {
        const STEPS: u32 = 20_000;
        for roughness in [0.2, 0.5, 1.0] {
            let step = PI / 2.0 / as_f32(STEPS);
            let integral: f32 = (0..STEPS)
                .map(|index| {
                    let theta = (as_f32(index) + CELL_CENTRE) * step;
                    let (sin, cos) = theta.sin_cos();
                    ggx_distribution(cos, roughness) * cos * sin * TAU * step
                })
                .sum();
            assert!((integral - 1.0).abs() < 0.02, "{roughness}: {integral}");
        }
    }

    #[test]
    fn the_specular_lobe_never_reflects_more_than_it_receives() {
        // A perfect mirror (f0 = 1): what it reflects of a uniform light is
        // the integral of the specular times n.l over the light directions.
        for roughness in [0.3, 0.6, 1.0] {
            for n_dot_v in [0.1_f32, 0.5, 1.0] {
                let view = Vec3::new((1.0 - n_dot_v * n_dot_v).sqrt(), 0.0, n_dot_v);
                let albedo = integrate_hemisphere(512, 512, |light| {
                    let half = (view + light).normalize();
                    ggx_distribution(half.z, roughness)
                        * smith_visibility(n_dot_v, light.z, roughness)
                        * light.z
                });
                let [scale, bias] = environment_brdf(n_dot_v, roughness, 4096);
                assert!(albedo <= 1.0 + TOLERANCE, "{roughness} {n_dot_v}: {albedo}");
                // Importance sampling finds the same integral.
                assert!(
                    (scale + bias - albedo).abs() < 0.02,
                    "{roughness} {n_dot_v}: {albedo} against {}",
                    scale + bias
                );
            }
        }
        // A smooth mirror reflects most of the light.
        for n_dot_v in [0.2, 0.5, 1.0] {
            let [scale, bias] = environment_brdf(n_dot_v, 0.1, 1024);
            assert!(scale + bias > 0.5, "{n_dot_v}: {}", scale + bias);
        }
    }

    #[test]
    fn the_environment_brdf_stays_within_bounds() {
        for [scale, bias] in environment_brdf_table(16, 256) {
            assert!((0.0..=1.0).contains(&scale), "{scale}");
            assert!((0.0..=1.0).contains(&bias), "{bias}");
            assert!(scale + bias <= 1.01, "{scale} + {bias}");
        }
        // A mirror seen head on reflects f0, untouched.
        let [scale, bias] = environment_brdf(1.0, 0.0, 256);
        assert!((scale - 1.0).abs() < TOLERANCE, "{scale}");
        assert!(bias.abs() < TOLERANCE, "{bias}");
    }

    #[test]
    fn the_environment_brdf_table_is_laid_out_by_roughness_rows() {
        let table = environment_brdf_table(4, 64);
        assert_eq!(table.len(), 16);
        let [scale, bias] = environment_brdf(0.375, 0.625, 64);
        assert_eq!(
            table[2 * 4 + 1].map(f32::to_bits),
            [scale.to_bits(), bias.to_bits()]
        );
    }

    #[test]
    fn no_light_comes_from_behind_the_surface() {
        let surface = Surface {
            base_colour: Vec3::ONE,
            metal: 0.0,
            roughness: 0.5,
            normal: Vec3::Z,
        };
        let below = Vec3::new(0.3, 0.0, -1.0).normalize();
        assert_eq!(
            direct_light(&surface, Vec3::Z, below, Vec3::ONE, 0.0),
            Vec3::ZERO
        );
        assert_eq!(
            direct_light(&surface, Vec3::Z, Vec3::X, Vec3::ONE, 0.0),
            Vec3::ZERO
        );
    }

    #[test]
    fn a_white_rough_dielectric_lit_head_on_reflects_its_diffuse_and_a_faint_highlight() {
        let surface = Surface {
            base_colour: Vec3::ONE,
            metal: 0.0,
            roughness: 1.0,
            normal: Vec3::Z,
        };
        let radiance = Vec3::new(3.0, 2.0, 1.0);
        let reflected = direct_light(&surface, Vec3::Z, Vec3::Z, radiance, 0.0);
        // D = 1 / PI and V = 1 / 4 at roughness 1, head on: the highlight
        // adds 4 % of a quarter, 1 %, to the diffuse.
        let expected = radiance / PI * (1.0 + DIELECTRIC_REFLECTANCE / 4.0);
        assert!(
            close(reflected, expected, 1e-5),
            "{reflected} against {expected}"
        );
        // A metal has no diffuse: it reflects only its highlight, tinted.
        let gold = Surface {
            base_colour: Vec3::new(1.0, 0.8, 0.3),
            metal: 1.0,
            ..surface
        };
        let reflected = direct_light(&gold, Vec3::Z, Vec3::Z, Vec3::ONE, 0.0);
        assert!(
            close(reflected, gold.base_colour / (4.0 * PI), 1e-5),
            "{reflected}"
        );
    }

    #[test]
    fn a_surface_that_turns_within_a_pixel_shades_rougher() {
        // Flat, it keeps its roughness, smooth or not.
        for roughness in [0.0, 0.03, 0.5, 1.0] {
            assert!((filtered_roughness(roughness, 0.0) - roughness).abs() < 1e-6);
        }
        // The more its normal turns from one pixel to the next, the rougher,
        // never less rough than it is, and never by more than the threshold.
        let mut previous = filtered_roughness(0.03, 0.0);
        for change in [1e-5, 1e-4, 1e-3, 1e-2, 1e-1, 1.0, 10.0] {
            let filtered = filtered_roughness(0.03, change);
            assert!(
                filtered >= previous,
                "{change}: {filtered} after {previous}"
            );
            previous = filtered;
        }
        let ceiling = (0.03_f32.powi(4) + MAX_FILTER_ALPHA_SQUARED).sqrt().sqrt();
        assert!(
            (previous - ceiling).abs() < 1e-6,
            "{previous} against {ceiling}"
        );
        assert!(filtered_roughness(0.9, 1.0) <= 1.0);
        // A sphere 300 pixels across turns by about 1/150 radian a pixel:
        // the sun's highlight on its mirror grows past a pixel.
        let sphere = filtered_roughness(0.0, 2.0 * (1.0_f32 / 150.0).powi(2));
        assert!(sphere > 0.05 && sphere < 0.15, "{sphere}");
    }

    #[test]
    fn the_sun_seen_as_a_disc_dims_the_peak_of_a_mirror_and_widens_it() {
        let mirror = Surface {
            base_colour: Vec3::ONE,
            metal: 1.0,
            roughness: 0.0,
            normal: Vec3::Z,
        };
        let sun = 0.267_85_f32.to_radians().sin();
        // A point and a disc of no size are the same.
        assert!((disc_alpha_squared(0.1, 0.0, 0.7) - 0.1 * 0.1).abs() < 1e-9);
        let point = direct_light(&mirror, Vec3::Z, Vec3::Z, Vec3::ONE, 0.0);
        let disc = direct_light(&mirror, Vec3::Z, Vec3::Z, Vec3::ONE, sun);
        assert!(disc.x < point.x / 4.0, "{} against {}", disc.x, point.x);
        // Off the peak, by twice the sun's radius in the half vector, the
        // disc still lights the mirror where the point no longer does much.
        let aside = Vec3::new((2.0 * sun).sin(), 0.0, (2.0 * sun).cos());
        let to_light = (2.0 * aside.z * aside - Vec3::Z).normalize();
        let point_aside = direct_light(&mirror, Vec3::Z, to_light, Vec3::ONE, 0.0);
        let disc_aside = direct_light(&mirror, Vec3::Z, to_light, Vec3::ONE, sun);
        assert!(
            disc_aside.x > point_aside.x,
            "{} against {}",
            disc_aside.x,
            point_aside.x
        );
        // A rough surface hardly notices.
        let rough = Surface {
            roughness: 0.6,
            ..mirror
        };
        let ratio = direct_light(&rough, Vec3::Z, Vec3::Z, Vec3::ONE, sun).x
            / direct_light(&rough, Vec3::Z, Vec3::Z, Vec3::ONE, 0.0).x;
        assert!((ratio - 1.0).abs() < 0.01, "{ratio}");
    }

    #[test]
    fn a_constant_sky_gives_its_own_radiance_to_any_surface() {
        let coefficients = irradiance_coefficients(constant_sky, FACE_SIZE);
        for normal in [
            Vec3::Z,
            Vec3::NEG_Z,
            Vec3::X,
            Vec3::new(1.0, -2.0, 0.5).normalize(),
        ] {
            let light = evaluate_irradiance(&coefficients, normal);
            assert!(
                close(light, CONSTANT_RADIANCE, TOLERANCE),
                "{normal}: {light}"
            );
        }
    }

    #[test]
    fn a_surface_facing_up_receives_more_blue_than_one_facing_down() {
        let coefficients = irradiance_coefficients(afternoon_sky, FACE_SIZE);
        let up = evaluate_irradiance(&coefficients, Vec3::Z);
        let down = evaluate_irradiance(&coefficients, Vec3::NEG_Z);
        // The ground below, lit by the sun, is brighter than the blue sky,
        // but grey: the light from above is the bluer.
        assert!(up.z / up.x > down.z / down.x, "{up} against {down}");
        // The harmonics follow the integral of the sky they stand for.
        for normal in [Vec3::Z, Vec3::NEG_Z, Vec3::X] {
            let (tangent, bitangent) = normal.any_orthonormal_pair();
            let channel = |pick: fn(Vec3) -> f32| {
                integrate_hemisphere(64, 128, |local| {
                    let light = tangent * local.x + bitangent * local.y + normal * local.z;
                    pick(afternoon_sky(light)) * local.z
                }) / PI
            };
            let direct = Vec3::new(channel(|c| c.x), channel(|c| c.y), channel(|c| c.z));
            let harmonic = evaluate_irradiance(&coefficients, normal);
            assert!(
                close(harmonic, direct, 0.05),
                "{normal}: {harmonic} against {direct}"
            );
        }
    }

    #[test]
    fn each_face_of_the_cube_is_centred_on_its_axis_and_keeps_its_directions() {
        let axes = [
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::Z,
            Vec3::NEG_Z,
        ];
        let size = 8;
        for (face, axis) in axes.into_iter().enumerate() {
            assert!(close(cube_direction(face, 0.5, 0.5), axis, 1e-6));
            for row in 0..size {
                for column in 0..size {
                    let (u, v) = (cell_centre(column, size), cell_centre(row, size));
                    let direction = cube_direction(face, u, v);
                    assert!((direction.length() - 1.0).abs() < 1e-6);
                    let (found, s, t) = face_and_coordinates(direction);
                    assert_eq!(found, face, "{direction}");
                    assert!(
                        (s - u).abs() < 1e-5 && (t - v).abs() < 1e-5,
                        "{face} {u} {v}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_first_level_of_the_prefiltered_sky_is_the_sky_itself() {
        let prefiltered = PrefilteredSky::build(afternoon_sky, 8, 4, 16);
        assert_eq!(prefiltered.face_size(), 8);
        assert_eq!(prefiltered.level_count(), 4);
        for face in 0..CUBE_FACE_COUNT {
            let texels = prefiltered.texels(0, face);
            assert_eq!(texels.len(), 64);
            for (index, texel) in (0..).zip(texels) {
                let (row, column) = (index / 8, index % 8);
                let direction = cube_direction(face, cell_centre(column, 8), cell_centre(row, 8));
                assert_eq!(*texel, afternoon_sky(direction));
            }
        }
        assert_eq!(prefiltered.texels(3, 0).len(), 1);
        assert!((prefiltered.level_roughness(3) - 1.0).abs() < 1e-6);
        assert!((prefiltered.roughness_level(prefiltered.level_roughness(2)) - 2.0).abs() < 1e-6);
    }

    #[test]
    fn the_prefiltered_sky_keeps_its_light() {
        let constant = PrefilteredSky::build(constant_sky, 8, 4, 64);
        for level in 0..constant.level_count() {
            for face in 0..CUBE_FACE_COUNT {
                for texel in constant.texels(level, face) {
                    assert!(close(*texel, CONSTANT_RADIANCE, 1e-4), "{level}: {texel}");
                }
            }
        }
        // Blurring moves light around the sphere without adding or losing
        // any: the average over the sphere, each texel weighed by the solid
        // angle it covers, stays that of the sky.
        let gradient = PrefilteredSky::build(afternoon_sky, 32, 4, 64);
        let average = |level: u32| {
            let size = gradient.face_size() >> level;
            let mut sum = Vec3::ZERO;
            let mut solid_angle = 0.0;
            for face in 0..CUBE_FACE_COUNT {
                for (index, texel) in (0..).zip(gradient.texels(level, face)) {
                    let u = 2.0 * cell_centre(index % size, size) - 1.0;
                    let v = 2.0 * cell_centre(index / size, size) - 1.0;
                    let weight = (1.0 + u * u + v * v).powf(-SOLID_ANGLE_EXPONENT);
                    sum += *texel * weight;
                    solid_angle += weight;
                }
            }
            sum / solid_angle
        };
        let sky = average(0);
        for level in 1..gradient.level_count() {
            let blurred = average(level);
            let difference = ((blurred - sky) / sky).abs().max_element();
            assert!(difference < 0.03, "{level}: {blurred} against {sky}");
        }
    }

    #[test]
    fn levels_never_fall_below_one_texel() {
        let prefiltered = PrefilteredSky::build(constant_sky, 4, 10, 8);
        assert_eq!(prefiltered.level_count(), 3);
        assert_eq!(prefiltered.texels(2, 5).len(), 1);
    }

    #[test]
    fn floats_become_the_nearest_half() {
        assert_eq!(f16_bits(1.0), 0x3C00);
        assert_eq!(f16_bits(-2.0), 0xC000);
        assert_eq!(f16_bits(0.5), 0x3800);
        assert_eq!(f16_bits(65504.0), 0x7BFF);
        assert_eq!(f16_bits(1e6), 0x7C00);
        assert_eq!(f16_bits(f32::NEG_INFINITY), 0xFC00);
        assert_eq!(f16_bits(0.0), 0);
        assert_eq!(f16_bits(-0.0), 0x8000);
        // The smallest normal half, the smallest subnormal and its double.
        assert_eq!(f16_bits(2.0_f32.powi(-14)), 0x0400);
        assert_eq!(f16_bits(2.0_f32.powi(-24)), 0x0001);
        assert_eq!(f16_bits(2.0_f32.powi(-23)), 0x0002);
        // Halfway cases go to the even neighbour; others to the nearest.
        assert_eq!(f16_bits(2.0_f32.powi(-25)), 0);
        assert_eq!(f16_bits(1.5 * 2.0_f32.powi(-24)), 0x0002);
        assert_eq!(f16_bits(1.0 + 2.0_f32.powi(-11)), 0x3C00);
        assert_eq!(f16_bits(1.0 + 3.0 * 2.0_f32.powi(-11)), 0x3C02);
        assert_eq!(f16_bits(65520.0), 0x7C00);
        // Below half the smallest subnormal, zero keeps its sign.
        assert_eq!(f16_bits(-(2.0_f32.powi(-26))), 0x8000);
        let nan = f16_bits(f32::NAN);
        assert_eq!(nan & 0x7C00, 0x7C00);
        assert_ne!(nan & 0x03FF, 0);
    }

    #[test]
    fn the_shaders_evaluate_the_same_irradiance_from_folded_coefficients() {
        let coefficients = irradiance_coefficients(afternoon_sky, FACE_SIZE);
        let folded: Vec<Vec3> = coefficients
            .iter()
            .zip(HARMONIC_FACTORS)
            .map(|(coefficient, factor)| *coefficient * factor)
            .collect();
        for normal in [
            Vec3::Z,
            -Vec3::Z,
            Vec3::X,
            Vec3::new(0.3, -0.5, 0.8).normalize(),
        ] {
            let shader: Vec3 = folded
                .iter()
                .zip(harmonic_polynomials(normal))
                .map(|(coefficient, polynomial)| *coefficient * polynomial)
                .sum();
            assert!(close(
                shader,
                evaluate_irradiance(&coefficients, normal),
                1e-5
            ));
        }
    }

    #[test]
    fn no_paint_never_shows_a_layer_and_full_paint_always_does() {
        for below in [0.0, 0.3, 1.0] {
            for height in [None, Some(0.0), Some(0.5), Some(1.0)] {
                for sharpness in [0.0, 0.5, 1.0] {
                    let contrast = layer_contrast(sharpness);
                    assert!(layer_share(below, height, 0.0, contrast).abs() < 1e-6);
                    assert!((layer_share(below, height, 1.0, contrast) - 1.0).abs() < 1e-6);
                }
            }
        }
    }

    #[test]
    fn a_layer_without_height_blends_evenly_with_its_paint() {
        for paint in [0.0, 0.25, 0.5, 0.8, 1.0] {
            for below in [0.0, 0.5, 1.0] {
                assert!(
                    (layer_share(below, None, paint, layer_contrast(1.0)) - paint).abs() < 1e-6
                );
            }
        }
    }

    #[test]
    fn a_layer_comes_first_where_it_stands_higher_than_what_it_covers() {
        // A little paint of plaster, its surface flat, over bricks: it fills
        // the joints, which stand low, before it covers the faces.
        let contrast = layer_contrast(0.5);
        let in_joint = layer_share(0.1, Some(0.5), 0.45, contrast);
        let on_face = layer_share(0.9, Some(0.5), 0.45, contrast);
        assert!(in_joint > 0.5, "{in_joint}");
        assert!(on_face < 0.01, "{on_face}");
        // More paint reaches the faces too.
        assert!(layer_share(0.9, Some(0.5), 0.8, contrast) > on_face);
    }

    #[test]
    fn sharpness_goes_from_a_soft_ramp_to_a_step() {
        let below = 0.5;
        let height = Some(0.5);
        // Soft: the share follows the paint over half its range.
        let soft = layer_contrast(0.0);
        assert!((layer_share(below, height, 0.375, soft) - 0.25).abs() < 1e-6);
        assert!((layer_share(below, height, 0.625, soft) - 0.75).abs() < 1e-6);
        // Sharp: nothing below half the paint, everything above, but for a
        // narrow band.
        let sharp = layer_contrast(1.0);
        assert!(layer_share(below, height, 0.47, sharp) < 1e-6);
        assert!((layer_share(below, height, 0.53, sharp) - 1.0).abs() < 1e-6);
        assert!((layer_contrast(2.0) - LAYER_MAX_CONTRAST).abs() < 1e-6);
        assert!((layer_contrast(-1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_shares_of_three_layers_follow_the_paint_and_add_up_to_one() {
        let contrast = layer_contrast(0.5);
        let heights = [Some(0.7), Some(0.4), None];
        assert!(close(
            layer_shares(heights, 0.0, 0.0, contrast),
            Vec3::X,
            1e-6
        ));
        assert!(close(
            layer_shares(heights, 1.0, 0.0, contrast),
            Vec3::Y,
            1e-6
        ));
        assert!(close(
            layer_shares(heights, 0.3, 1.0, contrast),
            Vec3::Z,
            1e-6
        ));
        for red in [0.0, 0.2, 0.6, 1.0] {
            for green in [0.0, 0.4, 0.9] {
                let shares = layer_shares(heights, red, green, contrast);
                assert!((shares.element_sum() - 1.0).abs() < 1e-5, "{shares}");
                assert!(shares.cmpge(Vec3::ZERO).all(), "{shares}");
            }
        }
        // The third layer, without height, follows the green alone.
        assert!((layer_shares(heights, 0.5, 0.4, contrast).z - 0.4).abs() < 1e-6);
    }

    #[test]
    fn texel_density_is_green_on_target_blue_under_and_red_over() {
        const TARGET: f32 = 1024.0;
        assert_eq!(texel_density_colour(TARGET, TARGET), DENSITY_ON_TARGET);
        assert_eq!(texel_density_colour(TARGET / 2.0, TARGET), DENSITY_TOO_LOW);
        assert_eq!(texel_density_colour(TARGET / 16.0, TARGET), DENSITY_TOO_LOW);
        assert_eq!(texel_density_colour(TARGET * 2.0, TARGET), DENSITY_TOO_HIGH);
        assert_eq!(
            texel_density_colour(TARGET * 16.0, TARGET),
            DENSITY_TOO_HIGH
        );
        // Half an octave under is half way between green and blue.
        let between = texel_density_colour(TARGET / 2.0_f32.sqrt(), TARGET);
        assert!(close(between, Vec3::new(0.0, 0.5, 0.5), 1e-5));
    }
}
