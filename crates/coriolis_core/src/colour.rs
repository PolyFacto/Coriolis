//! Colours of light: the colour of a black body at a temperature, as the
//! stars of the sky and the lights of a scene are given one.

use glam::Vec3;

/// Coolest temperature the approximation of the Planckian locus holds for,
/// in kelvins: a candle is about 1850.
pub const COOLEST_TEMPERATURE: f32 = 1667.0;
/// Hottest temperature that approximation holds for, in kelvins: a clear
/// blue sky.
pub const HOTTEST_TEMPERATURE: f32 = 25000.0;

/// Kim, Kim, Lee, Lee and Kim (2002), US patent 7,024,034: the chromaticity
/// `x` of a black body as a cubic of `1000 / T`, coefficients of the third
/// power first, below [`KIM_X_SPLIT`] kelvins...
const KIM_X_COOL: [f32; 4] = [-0.266_123_9, -0.234_358_9, 0.877_695_6, 0.179_910];
/// ...and from it.
const KIM_X_HOT: [f32; 4] = [-3.025_847, 2.107_037_9, 0.222_634_7, 0.240_390];
/// Temperature where the cubic of `x` changes, in kelvins.
const KIM_X_SPLIT: f32 = 4000.0;
/// The chromaticity `y` as a cubic of `x`, coefficients of the third power
/// first, below [`KIM_Y_FIRST_SPLIT`] kelvins...
const KIM_Y_COOLEST: [f32; 4] = [-1.106_381_4, -1.348_110_2, 2.185_558_3, -0.202_196_83];
/// ...below [`KIM_Y_SECOND_SPLIT`]...
const KIM_Y_COOL: [f32; 4] = [-0.954_947_6, -1.374_185_9, 2.091_37, -0.167_488_67];
/// ...and from it.
const KIM_Y_HOT: [f32; 4] = [3.081_758, -5.873_387, 3.751_13, -0.370_014_83];
/// First temperature where the cubic of `y` changes, in kelvins.
const KIM_Y_FIRST_SPLIT: f32 = 2222.0;
/// Second temperature where the cubic of `y` changes, in kelvins.
const KIM_Y_SECOND_SPLIT: f32 = 4000.0;
/// Kelvins per unit of the variable of the cubics of `x`.
const KIM_KELVINS: f32 = 1000.0;

/// Rows of the matrix from CIE XYZ to linear sRGB (IEC 61966-2-1, white D65).
const XYZ_TO_LINEAR_SRGB: [[f32; 3]; 3] = [
    [3.240_454_2, -1.537_138_5, -0.498_531_4],
    [-0.969_266, 1.876_010_8, 0.041_556],
    [0.055_643_4, -0.204_025_9, 1.057_225_2],
];
/// Weights of red, green and blue in the luminance of linear sRGB
/// (ITU-R BT.709).
pub const LUMINANCE_WEIGHTS: Vec3 = Vec3::new(0.2126, 0.7152, 0.0722);

/// The colour of a black body at `temperature` kelvins in linear sRGB, of
/// luminance 1: its chromaticity on the Planckian locus by the cubics of Kim
/// et al. (2002), turned into sRGB, the components a display cannot show
/// set to zero. A temperature outside [`COOLEST_TEMPERATURE`] to
/// [`HOTTEST_TEMPERATURE`] takes the colour of the nearest one.
///
/// Unreal's `FLinearColor::MakeFromColorTemperature` finds the same
/// locus by Krystek's approximation in the CIE 1960 UCS; the two stay within
/// 0.0004 of each other in that space from 1700 to 15000 kelvins, under
/// what an eye tells apart.
#[must_use]
pub fn colour_of_temperature(temperature: f32) -> Vec3 {
    let kelvins = temperature.clamp(COOLEST_TEMPERATURE, HOTTEST_TEMPERATURE);
    let inverse = KIM_KELVINS / kelvins;
    let x = cubic(
        if kelvins < KIM_X_SPLIT {
            KIM_X_COOL
        } else {
            KIM_X_HOT
        },
        inverse,
    );
    let y_coefficients = if kelvins < KIM_Y_FIRST_SPLIT {
        KIM_Y_COOLEST
    } else if kelvins < KIM_Y_SECOND_SPLIT {
        KIM_Y_COOL
    } else {
        KIM_Y_HOT
    };
    let y = cubic(y_coefficients, x);
    let xyz = Vec3::new(x / y, 1.0, (1.0 - x - y) / y);
    let rgb = Vec3::from_array(XYZ_TO_LINEAR_SRGB.map(|row| Vec3::from_array(row).dot(xyz)))
        .max(Vec3::ZERO);
    rgb / rgb.dot(LUMINANCE_WEIGHTS)
}

/// The cubic of `coefficients`, that of the third power first, at
/// `variable`.
fn cubic([cube, square, linear, constant]: [f32; 4], variable: f32) -> f32 {
    ((cube * variable + square) * variable + linear) * variable + constant
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_changes_smoothly_across_the_seams_of_the_formula() {
        for seam in [KIM_Y_FIRST_SPLIT, KIM_X_SPLIT] {
            let below = colour_of_temperature(seam - 1.0);
            let above = colour_of_temperature(seam + 1.0);
            assert!(below.abs_diff_eq(above, 0.02), "{seam}: {below} {above}");
        }
    }

    #[test]
    fn white_is_about_6500_kelvins_and_candlelight_is_orange() {
        let white = colour_of_temperature(6500.0);
        assert!(white.max_element() - white.min_element() < 0.1, "{white}");
        let warm = colour_of_temperature(2000.0);
        assert!(warm.x > warm.y && warm.y > warm.z, "{warm}");
        for kelvins in [
            COOLEST_TEMPERATURE,
            2000.0,
            3000.0,
            6500.0,
            HOTTEST_TEMPERATURE,
        ] {
            let colour = colour_of_temperature(kelvins);
            assert!(
                (colour.dot(LUMINANCE_WEIGHTS) - 1.0).abs() < 1e-4,
                "{kelvins}"
            );
            assert!(colour.min_element() >= 0.0, "{kelvins}");
        }
    }
}
