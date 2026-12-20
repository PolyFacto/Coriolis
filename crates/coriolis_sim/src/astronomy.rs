//! Where the sun, the moon and the stars stand in the sky of a map.
//!
//! From the date and hour of the world's clock and the map's place on Earth
//! ([`MapSettings`]: its latitude and where its north is), this gives
//! the direction of the sun and of the moon in the map's world space (X
//! east, Y north, Z up of the map, turned by its north), the moon's phase,
//! the light each brings above the atmosphere, and the rotation that turns
//! the catalogue's stars into the map's sky.
//!
//! **Time.** The hour is the local apparent solar time of the map: at 12 the
//! sun is at its highest, whatever the date. Time zones are the game's
//! affair. To place the moon and the stars against the sun, the map is taken
//! to lie on the meridian of Greenwich: universal time is the hour minus the
//! equation of time, and the local sidereal time is the sun's right
//! ascension plus its hour angle, so that the three agree.
//!
//! **Formulas.** The low-precision formulas of the Astronomical Almanac,
//! "Low precision formulas for the Sun" (section C) and "for the Moon"
//! (section D), as given by the US Naval Observatory: about 0.01 degree for
//! the sun and 0.3 degree for the moon around 2000, a fraction of a degree
//! over the calendar's years. The moon is seen from the surface of the Earth
//! (topocentric), which moves it by up to a degree near the horizon. The
//! phase angle follows Meeus, *Astronomical Algorithms*, chapter 48; the
//! Julian day, chapter 7; the moon's brightness, Krisciunas and Schaefer
//! (1991), "A model of the brightness of moonlight". Stars are given in the
//! J2000 frame and precessed to the date by the general precession in
//! longitude. Atmospheric refraction is not applied: the atmosphere of the
//! renderer bends no light.

use coriolis_core::content::MapSettings;
use coriolis_core::math::{Mat3, Vec3};

use crate::calendar::CalendarDate;

/// The illuminance the sun gives a surface facing it above the atmosphere,
/// at the mean distance of the Earth from the sun (one astronomical unit),
/// in lux: the solar illuminance constant.
pub const SUN_ILLUMINANCE_AT_ONE_AU: f32 = 128_000.0;

/// The illuminance a star of magnitude zero gives above the atmosphere, in
/// lux (Krisciunas and Schaefer: 10^(-0.4 x 16.57) foot-candles).
pub const ZERO_MAGNITUDE_ILLUMINANCE: f32 = 2.54e-6;

/// The hour of local apparent solar time at which the sun is highest.
pub const NOON: f64 = 12.0;

/// Hours in a day.
const HOURS_PER_DAY: f64 = 24.0;
/// Degrees of hour angle in an hour.
const DEGREES_PER_HOUR: f64 = 15.0;
/// Degrees in a full turn.
const DEGREES_PER_TURN: f64 = 360.0;

/// The Julian day of the epoch J2000.0, 2000 January 1 at 12:00.
const J2000_JULIAN_DAY: f64 = 2_451_545.0;
/// Days in a Julian century.
const DAYS_PER_CENTURY: f64 = 36_525.0;

// The Julian day at 0:00 of a Gregorian date, Meeus chapter 7: January and
// February count as the 13th and 14th months of the year before, then the
// days of the years and months since -4716, and the Gregorian correction.
/// The months that count as the end of the year before.
const MONTHS_COUNTED_LAST: u32 = 2;
/// Months in a year.
const MONTHS_PER_YEAR: u32 = 12;
/// The year the count of days starts from, negated.
const JULIAN_EPOCH_YEAR: f64 = 4716.0;
/// Mean days in a Julian year.
const DAYS_PER_JULIAN_YEAR: f64 = 365.25;
/// Mean days in a month of the count, March first.
const DAYS_PER_COUNTED_MONTH: f64 = 30.6001;
/// Years in a century, for the Gregorian correction.
const YEARS_PER_CENTURY: f64 = 100.0;
/// Centuries in the Gregorian cycle of leap centuries.
const CENTURIES_PER_LEAP_CENTURY: f64 = 4.0;
/// The constant of the Gregorian correction.
const GREGORIAN_CORRECTION: f64 = 2.0;
/// What brings the count to the Julian day, which starts at noon.
const JULIAN_DAY_OFFSET: f64 = 1524.5;

// The sun, Astronomical Almanac section C.
/// Mean longitude at J2000, in degrees, and its motion per day.
const SUN_MEAN_LONGITUDE: (f64, f64) = (280.460, 0.985_647_4);
/// Mean anomaly at J2000, in degrees, and its motion per day.
const SUN_MEAN_ANOMALY: (f64, f64) = (357.528, 0.985_600_3);
/// The equation of the centre: the terms in the sine of the mean anomaly and
/// of twice it, in degrees.
const SUN_EQUATION_OF_CENTRE: (f64, f64) = (1.915, 0.020);
/// The distance to the sun in astronomical units: a constant, then the terms
/// in the cosine of the mean anomaly and of twice it.
const SUN_DISTANCE: (f64, f64, f64) = (1.000_14, -0.016_71, -0.000_14);
/// The obliquity of the ecliptic at J2000, in degrees, and its change per
/// day.
const OBLIQUITY: (f64, f64) = (23.439, -0.000_000_4);

// The moon, Astronomical Almanac section D: each periodic term is an
// amplitude in degrees, a phase in degrees and a rate in degrees per Julian
// century.
/// Mean longitude at J2000, in degrees, and its motion per century.
const MOON_MEAN_LONGITUDE: (f64, f64) = (218.32, 481_267.881);
/// The periodic terms of the ecliptic longitude, in sines.
const MOON_LONGITUDE_TERMS: [(f64, f64, f64); 6] = [
    (6.29, 135.0, 477_198.87),
    (-1.27, 259.3, -413_335.36),
    (0.66, 235.7, 890_534.22),
    (0.21, 269.9, 954_397.74),
    (-0.19, 357.5, 35_999.05),
    (-0.11, 186.5, 966_404.03),
];
/// The periodic terms of the ecliptic latitude, in sines.
const MOON_LATITUDE_TERMS: [(f64, f64, f64); 4] = [
    (5.13, 93.3, 483_202.02),
    (0.28, 228.2, 960_400.89),
    (-0.28, 318.3, 6_003.15),
    (-0.17, 217.6, -407_332.21),
];
/// The horizontal parallax, in degrees: its mean value.
const MOON_MEAN_PARALLAX: f64 = 0.9508;
/// The periodic terms of the horizontal parallax, in cosines.
const MOON_PARALLAX_TERMS: [(f64, f64, f64); 4] = [
    (0.0518, 135.0, 477_198.87),
    (0.0095, 259.3, -413_335.36),
    (0.0078, 235.7, 890_534.22),
    (0.0028, 269.9, 954_397.74),
];
/// The equatorial radius of the Earth in astronomical units, which turns
/// the moon's distance in Earth radii into astronomical units.
const EARTH_RADIUS_IN_AU: f64 = 6_378.14 / 149_597_870.7;

/// The general precession in longitude, in degrees per Julian century: how
/// far the equinox moves along the ecliptic.
const PRECESSION_PER_CENTURY: f64 = 1.396_971;

/// The moon's visual magnitude when full, and the terms in its phase angle
/// in degrees and in its fourth power (Krisciunas and Schaefer).
const MOON_MAGNITUDE: (f64, f64, f64) = (-12.73, 0.026, 4.0e-9);
/// What a magnitude is multiplied by in the power of ten of brightness.
const MAGNITUDE_SCALE: f64 = -0.4;
/// The base of the scale of magnitudes.
const MAGNITUDE_BASE: f64 = 10.0;

/// The sky of a map at one moment, in its world space: X east, Y north,
/// Z up of the map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyBodies {
    /// Unit direction from the map towards the centre of the sun.
    pub direction_to_sun: Vec3,
    /// What the sun gives a surface facing it above the atmosphere, in lux,
    /// following the distance of the Earth from the sun.
    pub sun_illuminance: f32,
    /// Unit direction from the map towards the centre of the moon, seen
    /// from the surface of the Earth.
    pub direction_to_moon: Vec3,
    /// What the moon gives a surface facing it above the atmosphere, in
    /// lux, following its phase: about 0.3 when full, nothing when new.
    pub moon_illuminance: f32,
    /// The angle at the moon between the sun and the Earth, in radians: 0
    /// when full, pi when new.
    pub moon_phase_angle: f32,
    /// The share of the moon's disc that is lit, from 0 when new to 1 when
    /// full.
    pub moon_illuminated_fraction: f32,
    /// Takes a unit direction of the J2000 equatorial frame (X towards the
    /// equinox, right ascension 0; Z towards the north celestial pole) to
    /// the map's world space: where a star of the catalogue stands.
    pub world_from_equatorial: Mat3,
}

/// The sky of a map lying at `place` on `date`, at `hour` of its local
/// apparent solar time (0 to 24; any value is taken as that many hours from
/// the start of `date`).
#[must_use]
pub fn sky_bodies(date: CalendarDate, hour: f64, place: &MapSettings) -> SkyBodies {
    let apparent_days = julian_day_at_midnight(date) - J2000_JULIAN_DAY + hour / HOURS_PER_DAY;
    // Universal time is apparent time less the equation of time, which is
    // worked out at the apparent time first: it moves by seconds in a day.
    let first_guess = sun_at(apparent_days);
    let days = apparent_days - first_guess.equation_of_time / DEGREES_PER_TURN;
    let sun = sun_at(days);
    let moon = moon_at(days);

    let sun_hour_angle = ((hour - NOON) * DEGREES_PER_HOUR).to_radians();
    let local_sidereal_time = sun.right_ascension + sun_hour_angle;
    let latitude = place.latitude.to_radians();
    let north = place.north.to_radians();
    let to_world = |equatorial: [f64; 3]| {
        turned_by_north(horizontal(equatorial, local_sidereal_time, latitude), north)
    };

    let sun_direction = to_world(sun.direction);
    let moon_geocentric = to_world(moon.direction);
    // Seen from the surface: the moon from one Earth radius above the
    // centre of the Earth, which lies straight below the map.
    let distance_in_radii = 1.0 / moon.parallax.sin();
    let moon_direction = normalised(sub(scale(moon_geocentric, distance_in_radii), UP));

    let elongation = dot(sun.direction, moon.direction).clamp(-1.0, 1.0).acos();
    let moon_distance = distance_in_radii * EARTH_RADIUS_IN_AU;
    let phase_angle =
        (sun.distance * elongation.sin()).atan2(moon_distance - sun.distance * elongation.cos());

    let precession = precession_since_j2000(days, sun.obliquity);
    let world_from_equatorial = [
        to_world(precession([1.0, 0.0, 0.0])),
        to_world(precession([0.0, 1.0, 0.0])),
        to_world(precession([0.0, 0.0, 1.0])),
    ];

    SkyBodies {
        direction_to_sun: vec3(sun_direction),
        sun_illuminance: single(
            f64::from(SUN_ILLUMINANCE_AT_ONE_AU) / (sun.distance * sun.distance),
        ),
        direction_to_moon: vec3(moon_direction),
        moon_illuminance: moon_illuminance(single(phase_angle)),
        moon_phase_angle: single(phase_angle),
        moon_illuminated_fraction: single(f64::midpoint(1.0, phase_angle.cos())),
        world_from_equatorial: Mat3::from_cols(
            vec3(world_from_equatorial[0]),
            vec3(world_from_equatorial[1]),
            vec3(world_from_equatorial[2]),
        ),
    }
}

/// What the moon gives a surface facing it above the atmosphere, in lux, at
/// a phase angle in radians (0 full, pi new), after Krisciunas and Schaefer.
#[must_use]
pub fn moon_illuminance(phase_angle: f32) -> f32 {
    let degrees = f64::from(phase_angle).to_degrees().abs();
    let (full, linear, quartic) = MOON_MAGNITUDE;
    let magnitude = full + linear * degrees + quartic * degrees.powi(4);
    single(f64::from(ZERO_MAGNITUDE_ILLUMINANCE) * MAGNITUDE_BASE.powf(MAGNITUDE_SCALE * magnitude))
}

/// The sun at a moment, in the equatorial frame of the date.
struct Sun {
    /// Unit direction from the centre of the Earth.
    direction: [f64; 3],
    /// Right ascension, in radians.
    right_ascension: f64,
    /// Distance, in astronomical units.
    distance: f64,
    /// The obliquity of the ecliptic, in radians.
    obliquity: f64,
    /// Apparent less mean solar time, in degrees of hour angle.
    equation_of_time: f64,
}

/// The moon at a moment, in the equatorial frame of the date.
struct Moon {
    /// Unit direction from the centre of the Earth.
    direction: [f64; 3],
    /// Horizontal parallax, in radians: the angle the Earth's radius takes
    /// seen from the moon.
    parallax: f64,
}

/// The sun `days` of universal time after J2000.
fn sun_at(days: f64) -> Sun {
    let mean_longitude = SUN_MEAN_LONGITUDE.0 + SUN_MEAN_LONGITUDE.1 * days;
    let anomaly = (SUN_MEAN_ANOMALY.0 + SUN_MEAN_ANOMALY.1 * days).to_radians();
    let longitude = (mean_longitude
        + SUN_EQUATION_OF_CENTRE.0 * anomaly.sin()
        + SUN_EQUATION_OF_CENTRE.1 * (2.0 * anomaly).sin())
    .to_radians();
    let obliquity = (OBLIQUITY.0 + OBLIQUITY.1 * days).to_radians();
    let direction = equatorial_from_ecliptic(longitude, 0.0, obliquity);
    let right_ascension = direction[1].atan2(direction[0]);
    let distance =
        SUN_DISTANCE.0 + SUN_DISTANCE.1 * anomaly.cos() + SUN_DISTANCE.2 * (2.0 * anomaly).cos();
    Sun {
        direction,
        right_ascension,
        distance,
        obliquity,
        equation_of_time: wrapped_degrees(mean_longitude - right_ascension.to_degrees()),
    }
}

/// The moon `days` of universal time after J2000.
fn moon_at(days: f64) -> Moon {
    let centuries = days / DAYS_PER_CENTURY;
    let sum = |terms: &[(f64, f64, f64)], wave: fn(f64) -> f64| -> f64 {
        terms
            .iter()
            .map(|&(amplitude, phase, rate)| {
                amplitude * wave((phase + rate * centuries).to_radians())
            })
            .sum()
    };
    let longitude = MOON_MEAN_LONGITUDE.0
        + MOON_MEAN_LONGITUDE.1 * centuries
        + sum(&MOON_LONGITUDE_TERMS, f64::sin);
    let latitude = sum(&MOON_LATITUDE_TERMS, f64::sin);
    let parallax = MOON_MEAN_PARALLAX + sum(&MOON_PARALLAX_TERMS, f64::cos);
    let obliquity = (OBLIQUITY.0 + OBLIQUITY.1 * days).to_radians();
    Moon {
        direction: equatorial_from_ecliptic(
            longitude.to_radians(),
            latitude.to_radians(),
            obliquity,
        ),
        parallax: parallax.to_radians(),
    }
}

/// The Julian day at 0:00 universal time of a Gregorian date.
fn julian_day_at_midnight(date: CalendarDate) -> f64 {
    let (year, month) = if date.month <= MONTHS_COUNTED_LAST {
        (
            f64::from(date.year - 1),
            f64::from(date.month + MONTHS_PER_YEAR),
        )
    } else {
        (f64::from(date.year), f64::from(date.month))
    };
    let century = (year / YEARS_PER_CENTURY).floor();
    let correction =
        GREGORIAN_CORRECTION - century + (century / CENTURIES_PER_LEAP_CENTURY).floor();
    (DAYS_PER_JULIAN_YEAR * (year + JULIAN_EPOCH_YEAR)).floor()
        + (DAYS_PER_COUNTED_MONTH * (month + 1.0)).floor()
        + f64::from(date.day)
        + correction
        - JULIAN_DAY_OFFSET
}

/// The unit direction of ecliptic `longitude` and `latitude` in the
/// equatorial frame, all angles in radians.
fn equatorial_from_ecliptic(longitude: f64, latitude: f64, obliquity: f64) -> [f64; 3] {
    let ecliptic = [
        latitude.cos() * longitude.cos(),
        latitude.cos() * longitude.sin(),
        latitude.sin(),
    ];
    turned_about_x(ecliptic, obliquity)
}

/// Turns J2000 equatorial directions to the equatorial frame of the date,
/// `days` after J2000: around the pole of the ecliptic by the precession.
fn precession_since_j2000(days: f64, obliquity_of_date: f64) -> impl Fn([f64; 3]) -> [f64; 3] {
    let obliquity_at_j2000 = OBLIQUITY.0.to_radians();
    let precession = (PRECESSION_PER_CENTURY * days / DAYS_PER_CENTURY).to_radians();
    move |equatorial| {
        let ecliptic = turned_about_x(equatorial, -obliquity_at_j2000);
        let moved = turned_about_z(ecliptic, precession);
        turned_about_x(moved, obliquity_of_date)
    }
}

/// An equatorial direction of the date in the horizontal frame of a place
/// (X east, Y north, Z up) at `latitude`, when the local sidereal time is
/// `sidereal_time`, both in radians.
fn horizontal(equatorial: [f64; 3], sidereal_time: f64, latitude: f64) -> [f64; 3] {
    // In the frame of the meridian, X lies where the hour angle is zero,
    // Y six hours before it, towards the east, Z on the celestial pole.
    let [meridian, east, pole] = turned_about_z(equatorial, -sidereal_time);
    let (sine, cosine) = latitude.sin_cos();
    [
        east,
        cosine * pole - sine * meridian,
        sine * pole + cosine * meridian,
    ]
}

/// A direction of the true horizontal frame in the map's frame, whose +Y
/// points to the compass bearing `north`, in radians.
fn turned_by_north(true_frame: [f64; 3], north: f64) -> [f64; 3] {
    turned_about_z(true_frame, north)
}

/// `v` turned by `angle` radians around X, counter-clockwise seen from +X.
fn turned_about_x(v: [f64; 3], angle: f64) -> [f64; 3] {
    let (sine, cosine) = angle.sin_cos();
    [
        v[0],
        cosine * v[1] - sine * v[2],
        sine * v[1] + cosine * v[2],
    ]
}

/// `v` turned by `angle` radians around Z, counter-clockwise seen from +Z.
fn turned_about_z(v: [f64; 3], angle: f64) -> [f64; 3] {
    let (sine, cosine) = angle.sin_cos();
    [
        cosine * v[0] - sine * v[1],
        sine * v[0] + cosine * v[1],
        v[2],
    ]
}

/// An angle in degrees brought within -180 to 180.
fn wrapped_degrees(degrees: f64) -> f64 {
    let half = DEGREES_PER_TURN / 2.0;
    (degrees + half).rem_euclid(DEGREES_PER_TURN) - half
}

/// Straight up in the horizontal frame.
const UP: [f64; 3] = [0.0, 0.0, 1.0];

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(v: [f64; 3], factor: f64) -> [f64; 3] {
    [v[0] * factor, v[1] * factor, v[2] * factor]
}

fn normalised(v: [f64; 3]) -> [f64; 3] {
    scale(v, 1.0 / dot(v, v).sqrt())
}

/// A value worked out in double precision, handed over in single.
#[expect(
    clippy::cast_possible_truncation,
    reason = "directions, angles, shares and illuminances of the sky need no more than single \
              precision once worked out"
)]
fn single(value: f64) -> f32 {
    value as f32
}

fn vec3(v: [f64; 3]) -> Vec3 {
    Vec3::new(single(v[0]), single(v[1]), single(v[2]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Paris, whose published times of sunrise and sunset the tests use.
    const PARIS: MapSettings = MapSettings {
        latitude: 48.8566,
        north: 0.0,
    };

    /// The height of the centre of the sun and of the upper edge of its disc
    /// lifted by refraction at sunrise and sunset, as almanacs count them,
    /// in degrees.
    const ALMANAC_SUNRISE_ALTITUDE: f64 = -0.833;

    fn place(latitude: f64) -> MapSettings {
        MapSettings {
            latitude,
            north: 0.0,
        }
    }

    fn date(year: i32, month: u32, day: u32) -> CalendarDate {
        CalendarDate { year, month, day }
    }

    fn altitude(direction: Vec3) -> f64 {
        f64::from(direction.z).clamp(-1.0, 1.0).asin().to_degrees()
    }

    fn sun_altitude(day: CalendarDate, hour: f64, at: &MapSettings) -> f64 {
        altitude(sky_bodies(day, hour, at).direction_to_sun)
    }

    fn degrees_between(a: Vec3, b: Vec3) -> f64 {
        f64::from(a.dot(b)).clamp(-1.0, 1.0).acos().to_degrees()
    }

    /// The hour between `early` and `late` at which the sun crosses
    /// `height`, rising or setting, found by halving.
    fn sun_crossing(
        day: CalendarDate,
        at: &MapSettings,
        height: f64,
        (mut early, mut late): (f64, f64),
    ) -> f64 {
        let rising = sun_altitude(day, late, at) > sun_altitude(day, early, at);
        for _ in 0..40 {
            let middle = f64::midpoint(early, late);
            if (sun_altitude(day, middle, at) > height) == rising {
                late = middle;
            } else {
                early = middle;
            }
        }
        f64::midpoint(early, late)
    }

    #[test]
    fn the_julian_day_agrees_with_meeus() {
        assert!((julian_day_at_midnight(date(2000, 1, 1)) - 2_451_544.5).abs() < 1e-9);
        assert!((julian_day_at_midnight(date(1957, 10, 4)) - 2_436_115.5).abs() < 1e-9);
        assert!((julian_day_at_midnight(date(1988, 1, 27)) - 2_447_187.5).abs() < 1e-9);
        assert!((julian_day_at_midnight(date(1900, 1, 1)) - 2_415_020.5).abs() < 1e-9);
        assert!((julian_day_at_midnight(date(2026, 12, 20)) - 2_461_394.5).abs() < 1e-9);
    }

    #[test]
    fn the_sun_is_highest_at_noon_and_due_south_or_north() {
        for day in [
            date(2026, 3, 20),
            date(2026, 6, 21),
            date(2026, 9, 23),
            date(2026, 12, 21),
        ] {
            for at in [PARIS, place(0.0), place(-33.87), place(69.65)] {
                let noon = sun_altitude(day, NOON, &at);
                for offset in [-2.0, -0.5, -0.1, 0.1, 0.5, 2.0] {
                    assert!(
                        sun_altitude(day, NOON + offset, &at) < noon,
                        "{day:?} {at:?} {offset}"
                    );
                }
            }
        }
        let paris = sky_bodies(date(2026, 6, 21), NOON, &PARIS).direction_to_sun;
        assert!(paris.x.abs() < 1e-4 && paris.y < 0.0, "{paris}");
        let sydney = sky_bodies(date(2026, 6, 21), NOON, &place(-33.87)).direction_to_sun;
        assert!(sydney.x.abs() < 1e-4 && sydney.y > 0.0, "{sydney}");
        let morning = sky_bodies(date(2026, 3, 20), 9.0, &PARIS).direction_to_sun;
        assert!(morning.x > 0.0, "the morning sun is to the east: {morning}");
    }

    #[test]
    fn the_height_of_the_sun_at_noon_follows_the_seasons() {
        // 90 degrees less the latitude plus the declination of the sun at
        // noon: about -0.04 at the equinox of 20 March 2026 (14:46 UT),
        // 23.44 and -23.44 at the solstices.
        for (at, day, expected) in [
            (PARIS, date(2026, 3, 20), 41.10),
            (PARIS, date(2026, 6, 21), 64.58),
            (PARIS, date(2026, 12, 21), 17.71),
            (place(0.0), date(2026, 3, 20), 89.96),
            (place(-33.87), date(2026, 6, 21), 32.69),
            (place(69.65), date(2026, 6, 21), 43.79),
            (place(69.65), date(2026, 12, 21), -3.09),
        ] {
            let found = sun_altitude(day, NOON, &at);
            assert!((found - expected).abs() < 0.15, "{at:?} {day:?}: {found}");
        }
        // The midnight sun north of the Arctic Circle.
        let midnight = sun_altitude(date(2026, 6, 21), 0.0, &place(69.65));
        assert!((midnight - 3.09).abs() < 0.15, "{midnight}");
    }

    #[test]
    fn sunrise_and_sunset_agree_with_published_times() {
        // Paris on 21 June 2026: sunrise at 05:47 and sunset at 21:58,
        // summer time, a day of 16 h 11 min around the apparent noon.
        let day = date(2026, 6, 21);
        let day_length = 16.0 + 11.0 / 60.0;
        let half_day = day_length / 2.0;
        let sunrise = sun_crossing(day, &PARIS, ALMANAC_SUNRISE_ALTITUDE, (2.0, 6.0));
        let sunset = sun_crossing(day, &PARIS, ALMANAC_SUNRISE_ALTITUDE, (18.0, 22.0));
        assert!((sunrise - (NOON - half_day)).abs() < 0.06, "{sunrise}");
        assert!((sunset - (NOON + half_day)).abs() < 0.06, "{sunset}");
        // At the equator on the equinox the centre of the sun rises at six.
        let equator = sun_crossing(date(2026, 3, 20), &place(0.0), 0.0, (4.0, 8.0));
        assert!((equator - 6.0).abs() < 0.05, "{equator}");
    }

    #[test]
    fn the_moon_is_full_and_new_on_the_dates_of_the_eclipses_of_2026() {
        // Greatest eclipse in universal time, less the equation of time of
        // the day: the hour of the clock on the meridian of Greenwich.
        let full = [(date(2026, 3, 3), 11.35), (date(2026, 8, 28), 4.2)];
        let new = [(date(2026, 2, 17), 11.97), (date(2026, 8, 12), 17.68)];
        for (day, hour) in full {
            let sky = sky_bodies(day, hour, &PARIS);
            assert!(sky.moon_illuminated_fraction > 0.999, "{day:?}: {sky:?}");
            assert!((0.25..0.35).contains(&sky.moon_illuminance), "{sky:?}");
        }
        for (day, hour) in new {
            let sky = sky_bodies(day, hour, &PARIS);
            assert!(sky.moon_illuminated_fraction < 0.001, "{day:?}: {sky:?}");
            assert!(sky.moon_illuminance < 1e-4, "{sky:?}");
        }
        // Halfway, a quarter: half the disc lit.
        let quarter = sky_bodies(date(2026, 2, 24), NOON, &PARIS);
        assert!(
            (quarter.moon_illuminated_fraction - 0.5).abs() < 0.12,
            "{quarter:?}"
        );
    }

    #[test]
    fn the_moon_covers_the_sun_in_the_total_eclipse_of_12_august_2026() {
        // Totality crosses the meridian of Greenwich near Castellon, Spain,
        // close to sunset, at about 18:28 UT (20:28 summer time): 18:23 of
        // apparent solar time.
        let castellon = place(39.98);
        let closest = (0..=60)
            .map(|step| {
                let hour = 17.5 + f64::from(step) / 30.0;
                let sky = sky_bodies(date(2026, 8, 12), hour, &castellon);
                (
                    degrees_between(sky.direction_to_sun, sky.direction_to_moon),
                    hour,
                )
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((separation, hour)) = closest else {
            panic!("no hour was tried");
        };
        assert!(separation < 0.3, "{separation} at {hour}");
        assert!((hour - 18.38).abs() < 0.3, "{hour}");
    }

    #[test]
    fn the_north_of_the_map_turns_everything() {
        let day = date(2026, 12, 20);
        let true_north = sky_bodies(day, 15.5, &PARIS);
        let turned = sky_bodies(
            day,
            15.5,
            &MapSettings {
                north: 90.0,
                ..PARIS
            },
        );
        let quarter_turn = Mat3::from_rotation_z(std::f32::consts::FRAC_PI_2);
        assert!(
            turned
                .direction_to_sun
                .abs_diff_eq(quarter_turn * true_north.direction_to_sun, 1e-5)
        );
        assert!(
            turned
                .direction_to_moon
                .abs_diff_eq(quarter_turn * true_north.direction_to_moon, 1e-5)
        );
        assert!(
            turned
                .world_from_equatorial
                .abs_diff_eq(quarter_turn * true_north.world_from_equatorial, 1e-5)
        );
        // With the map's +Y to the east, the noon sun, due south, lies
        // along +X.
        let noon = sky_bodies(
            day,
            NOON,
            &MapSettings {
                north: 90.0,
                ..PARIS
            },
        )
        .direction_to_sun;
        assert!(noon.x > 0.0 && noon.y.abs() < 1e-4, "{noon}");
    }

    #[test]
    fn the_pole_star_stands_at_the_height_of_the_latitude_over_the_north() {
        // Polaris, J2000: right ascension 2 h 31 min 49 s, declination
        // 89.264 degrees.
        let (right_ascension, declination) = (37.9545_f32.to_radians(), 89.2641_f32.to_radians());
        let polaris = Vec3::new(
            declination.cos() * right_ascension.cos(),
            declination.cos() * right_ascension.sin(),
            declination.sin(),
        );
        for latitude in [20.0, PARIS.latitude, 70.0] {
            for hour in [0.0, 6.0, 12.0, 18.0, 23.5] {
                let sky = sky_bodies(date(2026, 12, 20), hour, &place(latitude));
                let seen = sky.world_from_equatorial * polaris;
                assert!(
                    (altitude(seen) - latitude).abs() < 1.0,
                    "{latitude} {hour}: {seen}"
                );
                assert!(
                    seen.x.abs() < 0.015 && seen.y > 0.0,
                    "{latitude} {hour}: {seen}"
                );
                assert!((sky.world_from_equatorial.determinant() - 1.0).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn the_stars_turn_once_in_a_sidereal_day() {
        let sidereal_day = 23.934_47;
        let day = date(2026, 12, 20);
        let first = sky_bodies(day, 21.0, &PARIS).world_from_equatorial;
        let next = sky_bodies(day, 21.0 + sidereal_day, &PARIS).world_from_equatorial;
        let solar_day = sky_bodies(day.next(), 21.0, &PARIS).world_from_equatorial;
        // Back where they were, but for the difference between apparent and
        // mean time over a day: half a minute at most, an eighth of a degree.
        let back = degrees_between(first * Vec3::X, next * Vec3::X);
        assert!(back < 0.15, "{back}");
        // A solar day later they stand about a degree further west.
        let moved = degrees_between(first * Vec3::X, solar_day * Vec3::X);
        assert!((0.8..1.2).contains(&moved), "{moved}");
    }

    #[test]
    fn the_sun_is_brighter_at_perihelion_than_at_aphelion() {
        let january = sky_bodies(date(2026, 1, 3), NOON, &PARIS).sun_illuminance;
        let july = sky_bodies(date(2026, 7, 6), NOON, &PARIS).sun_illuminance;
        assert!(january > july);
        assert!(
            (january / SUN_ILLUMINANCE_AT_ONE_AU - 1.034).abs() < 0.002,
            "{january}"
        );
        assert!(
            (july / SUN_ILLUMINANCE_AT_ONE_AU - 0.967).abs() < 0.002,
            "{july}"
        );
    }

    #[test]
    fn the_moon_dims_away_from_full() {
        let full = moon_illuminance(0.0);
        assert!((full - 0.31).abs() < 0.01, "{full}");
        let quarter = moon_illuminance(std::f32::consts::FRAC_PI_2);
        assert!(quarter < full / 5.0 && quarter > full / 20.0, "{quarter}");
        assert!(moon_illuminance(std::f32::consts::PI) < quarter / 100.0);
    }
}
