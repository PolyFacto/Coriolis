//! The stars of the night sky, read from a catalogue.
//!
//! A catalogue lists each star by its place on the celestial sphere (right
//! ascension and declination, J2000), its visual magnitude and its colour
//! index B-V, as astronomers publish them. Reading it gives each star as the
//! renderer needs it: a direction, the illuminance it gives above the
//! atmosphere and a colour. Turning the celestial sphere into the sky of a
//! map at a given date and hour is the work of astronomy.
//!
//! The equatorial frame used here is right-handed: +X points to the vernal
//! equinox (right ascension 0, declination 0), +Y to right ascension 90
//! degrees on the celestial equator, +Z to the north celestial pole.

use std::path::Path;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::data::{DataError, InvalidValue, Record, load_record, require};

/// Illuminance, in lux, that a star of visual magnitude 0 gives on a surface
/// facing it above the atmosphere: 2.54e-6 lux, the value given by Allen's
/// Astrophysical Quantities (4th edition, 2000), section 7.4.
pub const ZERO_MAGNITUDE_ILLUMINANCE: f32 = 2.54e-6;

/// Ratio of brightness between two stars five magnitudes apart, by the
/// definition of magnitudes (Pogson's ratio).
const FIVE_MAGNITUDES_RATIO: f32 = 100.0;
/// The magnitudes that ratio spans.
const FIVE_MAGNITUDES: f32 = 5.0;

/// Brightest magnitude a catalogue may give: Sirius, the brightest star of
/// the night, is -1.46.
pub const BRIGHTEST_MAGNITUDE: f32 = -2.0;
/// Faintest magnitude a catalogue may give: the faintest stars of the Bright
/// Star Catalogue are about 8.
pub const FAINTEST_MAGNITUDE: f32 = 9.0;

/// Bluest colour index a catalogue may give. The hottest stars are about
/// -0.4; the formula of the temperature has a pole near -0.67.
pub const BLUEST_COLOUR_INDEX: f32 = -0.6;
/// Reddest colour index a catalogue may give: carbon stars reach about 5.7.
pub const REDDEST_COLOUR_INDEX: f32 = 6.0;

/// Degrees in a full turn of right ascension.
const FULL_TURN_DEGREES: f32 = 360.0;
/// Declination of the celestial poles, in degrees.
const POLE_DECLINATION_DEGREES: f32 = 90.0;

/// Ballesteros (2012), "New insights into black bodies", EPL 97 34008: a
/// star's temperature in kelvins from its colour index,
/// `T = A * (1 / (B * bv + C) + 1 / (B * bv + D))`. This is `A`...
const BALLESTEROS_SCALE: f32 = 4600.0;
/// ...`B`...
const BALLESTEROS_SLOPE: f32 = 0.92;
/// ...`C`...
const BALLESTEROS_FIRST_OFFSET: f32 = 1.7;
/// ...and `D`.
const BALLESTEROS_SECOND_OFFSET: f32 = 0.62;

/// Coolest temperature the approximation of the Planckian locus holds for,
/// in kelvins; cooler stars take its colour.
pub const COOLEST_TEMPERATURE: f32 = 1667.0;
/// Hottest temperature that approximation holds for, in kelvins; hotter
/// stars take its colour.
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
const LUMINANCE_WEIGHTS: Vec3 = Vec3::new(0.2126, 0.7152, 0.0722);

/// One star as the sky draws it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Star {
    /// Unit direction towards the star in the equatorial frame of this
    /// module.
    pub direction: Vec3,
    /// Illuminance it gives above the atmosphere on a surface facing it, in
    /// lux.
    pub illuminance: f32,
    /// Its colour in linear sRGB, of luminance 1: the illuminance sets how
    /// bright it is, the colour only its tint.
    pub colour: Vec3,
}

/// One line of a catalogue, as written in its file.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub struct CatalogueEntry(
    /// Right ascension, in degrees from 0 to 360 (J2000).
    pub f32,
    /// Declination, in degrees from -90 to 90 (J2000).
    pub f32,
    /// Visual magnitude (V).
    pub f32,
    /// Colour index B-V.
    pub f32,
);

impl CatalogueEntry {
    /// The star of this line.
    #[must_use]
    pub fn star(&self) -> Star {
        let Self(right_ascension, declination, magnitude, colour_index) = *self;
        Star {
            direction: equatorial_direction(right_ascension, declination),
            illuminance: illuminance_of_magnitude(magnitude),
            colour: colour_of_temperature(temperature_of_colour_index(colour_index)),
        }
    }

    /// Checks the line, naming the star by its place in the catalogue.
    fn validate(&self, place: usize) -> Result<(), InvalidValue> {
        let Self(right_ascension, declination, magnitude, colour_index) = *self;
        require(
            (0.0..FULL_TURN_DEGREES).contains(&right_ascension),
            "stars.right_ascension",
            &format!("be from 0 to under {FULL_TURN_DEGREES} degrees (star {place})"),
        )?;
        require(
            (-POLE_DECLINATION_DEGREES..=POLE_DECLINATION_DEGREES).contains(&declination),
            "stars.declination",
            &format!(
                "be from -{POLE_DECLINATION_DEGREES} to {POLE_DECLINATION_DEGREES} degrees (star {place})"
            ),
        )?;
        require(
            (BRIGHTEST_MAGNITUDE..=FAINTEST_MAGNITUDE).contains(&magnitude),
            "stars.magnitude",
            &format!("be from {BRIGHTEST_MAGNITUDE} to {FAINTEST_MAGNITUDE} (star {place})"),
        )?;
        require(
            (BLUEST_COLOUR_INDEX..=REDDEST_COLOUR_INDEX).contains(&colour_index),
            "stars.colour_index",
            &format!("be from {BLUEST_COLOUR_INDEX} to {REDDEST_COLOUR_INDEX} (star {place})"),
        )
    }
}

/// A star catalogue, as read from its file.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StarCatalogue {
    /// Every star, one line each.
    pub stars: Vec<CatalogueEntry>,
}

impl StarCatalogue {
    /// Reads and checks the catalogue at `path`.
    ///
    /// # Errors
    ///
    /// Reports a file that cannot be read or parsed, or the first star
    /// whose values are out of range.
    pub fn load(path: &Path) -> Result<Self, DataError> {
        load_record(path)
    }

    /// Every star as the sky draws it, in the order of the catalogue.
    pub fn stars(&self) -> impl Iterator<Item = Star> + '_ {
        self.stars.iter().map(CatalogueEntry::star)
    }
}

impl Record for StarCatalogue {
    fn validate(&self) -> Result<(), InvalidValue> {
        self.stars
            .iter()
            .enumerate()
            .try_for_each(|(place, entry)| entry.validate(place))
    }
}

/// Unit direction of a right ascension and a declination, in degrees, in the
/// equatorial frame of this module.
#[must_use]
pub fn equatorial_direction(right_ascension: f32, declination: f32) -> Vec3 {
    let (sin_ra, cos_ra) = right_ascension.to_radians().sin_cos();
    let (sin_dec, cos_dec) = declination.to_radians().sin_cos();
    Vec3::new(cos_dec * cos_ra, cos_dec * sin_ra, sin_dec)
}

/// Illuminance above the atmosphere, in lux, of a star of visual magnitude
/// `magnitude`.
#[must_use]
pub fn illuminance_of_magnitude(magnitude: f32) -> f32 {
    ZERO_MAGNITUDE_ILLUMINANCE * FIVE_MAGNITUDES_RATIO.powf(-magnitude / FIVE_MAGNITUDES)
}

/// A star's temperature in kelvins from its colour index B-V, by Ballesteros'
/// formula, kept within the temperatures [`colour_of_temperature`] holds for.
#[must_use]
pub fn temperature_of_colour_index(colour_index: f32) -> f32 {
    let index = colour_index.clamp(BLUEST_COLOUR_INDEX, REDDEST_COLOUR_INDEX);
    let slope = BALLESTEROS_SLOPE * index;
    let temperature = BALLESTEROS_SCALE
        * (1.0 / (slope + BALLESTEROS_FIRST_OFFSET) + 1.0 / (slope + BALLESTEROS_SECOND_OFFSET));
    temperature.clamp(COOLEST_TEMPERATURE, HOTTEST_TEMPERATURE)
}

/// The colour of a black body at `temperature` kelvins in linear sRGB, of
/// luminance 1: its chromaticity on the Planckian locus by the cubics of Kim
/// et al. (2002), turned into sRGB, the components a display cannot show
/// set to zero.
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
    use crate::data::parse_record;

    use super::*;

    /// Sirius, Polaris, Betelgeuse and Rigel, as the Bright Star Catalogue
    /// gives them, and a star at the vernal equinox.
    const FIXTURE: &str = "(stars: [
        (101.2872, -16.7161, -1.46, 0.00),
        (37.9529, 89.2642, 2.02, 0.60),
        (88.7929, 7.4071, 0.50, 1.85),
        (78.6346, -8.2017, 0.12, -0.03),
        (0.0, 0.0, 5.0, 0.65),
    ])";

    fn refused_field(text: &str) -> Option<&'static str> {
        match parse_record::<StarCatalogue>(text) {
            Err(DataError::OutOfRange { field, .. }) => Some(field),
            _ => None,
        }
    }

    #[test]
    fn a_catalogue_is_read_star_by_star() {
        let catalogue: StarCatalogue = parse_record(FIXTURE).unwrap();
        let stars: Vec<Star> = catalogue.stars().collect();
        assert_eq!(stars.len(), 5);
        for star in &stars {
            assert!((star.direction.length() - 1.0).abs() < 1e-5);
            assert!(star.illuminance > 0.0);
            assert!((star.colour.dot(LUMINANCE_WEIGHTS) - 1.0).abs() < 1e-4);
            assert!(star.colour.min_element() >= 0.0);
        }
        let polaris = stars[1];
        assert!(polaris.direction.z > 0.9998, "{polaris:?}");
        let sirius = stars[0];
        assert!(sirius.illuminance > stars[3].illuminance);
        assert!(sirius.direction.z < 0.0);
    }

    #[test]
    fn the_equatorial_frame_has_its_axes_where_documented() {
        assert!(equatorial_direction(0.0, 0.0).abs_diff_eq(Vec3::X, 1e-6));
        assert!(equatorial_direction(90.0, 0.0).abs_diff_eq(Vec3::Y, 1e-6));
        assert!(equatorial_direction(42.0, 90.0).abs_diff_eq(Vec3::Z, 1e-6));
        assert!(equatorial_direction(180.0, -90.0).abs_diff_eq(Vec3::NEG_Z, 1e-6));
        assert!(Vec3::X.cross(Vec3::Y).abs_diff_eq(Vec3::Z, 1e-6));
    }

    #[test]
    fn five_magnitudes_are_a_hundred_times_fainter() {
        assert!((illuminance_of_magnitude(0.0) - ZERO_MAGNITUDE_ILLUMINANCE).abs() < 1e-12);
        let ratio = illuminance_of_magnitude(1.0) / illuminance_of_magnitude(6.0);
        assert!((ratio - 100.0).abs() < 1e-2, "{ratio}");
        let sirius = illuminance_of_magnitude(-1.46);
        assert!((9.0e-6..1.0e-5).contains(&sirius), "{sirius}");
    }

    #[test]
    fn the_sun_s_colour_index_gives_the_sun_s_temperature() {
        let sun = temperature_of_colour_index(0.65);
        assert!((sun - 5778.0).abs() < 50.0, "{sun}");
        let mut previous = HOTTEST_TEMPERATURE;
        let steps: u16 = 200;
        for step in 0..=steps {
            let index = -0.5 + 6.0 * f32::from(step) / f32::from(steps);
            let temperature = temperature_of_colour_index(index);
            assert!(temperature <= previous, "{index}: {temperature}");
            assert!((COOLEST_TEMPERATURE..=HOTTEST_TEMPERATURE).contains(&temperature));
            previous = temperature;
        }
        assert!((temperature_of_colour_index(5.74) - COOLEST_TEMPERATURE).abs() < 1e-3);
    }

    #[test]
    fn hot_stars_are_blue_and_cool_ones_red() {
        let hot = colour_of_temperature(temperature_of_colour_index(-0.3));
        let sun = colour_of_temperature(temperature_of_colour_index(0.65));
        let cool = colour_of_temperature(temperature_of_colour_index(1.85));
        assert!(hot.z > hot.x, "{hot}");
        assert!(cool.x > cool.z, "{cool}");
        assert!(
            sun.x > sun.z && sun.x / sun.z < cool.x / cool.z.max(1e-6),
            "{sun} {cool}"
        );
        let white = colour_of_temperature(6500.0);
        assert!(white.max_element() - white.min_element() < 0.1, "{white}");
    }

    #[test]
    fn colour_changes_smoothly_across_the_seams_of_the_formula() {
        for seam in [KIM_Y_FIRST_SPLIT, KIM_X_SPLIT] {
            let below = colour_of_temperature(seam - 1.0);
            let above = colour_of_temperature(seam + 1.0);
            assert!(below.abs_diff_eq(above, 0.02), "{seam}: {below} {above}");
        }
    }

    #[test]
    fn values_out_of_range_are_refused_with_the_name_of_the_field() {
        assert_eq!(
            refused_field("(stars: [(360.0, 0.0, 1.0, 0.5)])"),
            Some("stars.right_ascension")
        );
        assert_eq!(
            refused_field("(stars: [(-1.0, 0.0, 1.0, 0.5)])"),
            Some("stars.right_ascension")
        );
        assert_eq!(
            refused_field("(stars: [(10.0, 90.5, 1.0, 0.5)])"),
            Some("stars.declination")
        );
        assert_eq!(
            refused_field("(stars: [(10.0, 0.0, 9.5, 0.5)])"),
            Some("stars.magnitude")
        );
        assert_eq!(
            refused_field("(stars: [(10.0, 0.0, -3.0, 0.5)])"),
            Some("stars.magnitude")
        );
        assert_eq!(
            refused_field("(stars: [(10.0, 0.0, 1.0, -0.7)])"),
            Some("stars.colour_index")
        );
        assert_eq!(
            refused_field("(stars: [(10.0, 0.0, NaN, 0.5)])"),
            Some("stars.magnitude")
        );
        assert!(matches!(
            parse_record::<StarCatalogue>("(stars: [], planets: [])"),
            Err(DataError::Syntax { .. })
        ));
        assert!(matches!(
            parse_record::<StarCatalogue>("(stars: [(1.0, 2.0, 3.0)])"),
            Err(DataError::Syntax { .. })
        ));
    }

    #[test]
    fn a_missing_catalogue_is_reported() {
        assert!(matches!(
            StarCatalogue::load(Path::new("no/such/stars.ron")),
            Err(DataError::Unreadable { .. })
        ));
    }
}
