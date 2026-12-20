//! The moon's disc and the stars, drawn into the sky behind the atmosphere
//! and dimmed by it.
//!
//! The moon is a sphere lit by the sun as a Lambert surface, its colour map
//! giving only the variation of its albedo: the albedo of its disc is worked
//! out so that the light it sends the Earth at its present phase is the
//! illuminance of the moon the scene is lit by, which astronomy gives. Its
//! lit part, its phase, follows from where the sun is.
//!
//! The stars are points of light, each of its illuminance above the
//! atmosphere spread over one pixel, turned with the sky about the pole. A
//! star's light is shared among the two by two pixels nearest its exact
//! place on the screen, in proportion to how near each is, so that it glides
//! from one pixel to the next as the sky turns instead of jumping, its
//! brightness the same wherever it falls.
//! Their light crosses the air as the sun's does, so that they fade near the
//! horizon, and the sky's own light hides them by day once the picture is
//! exposed.

use std::f32::consts::PI;

use bytemuck::{Pod, Zeroable};
use coriolis_core::math::{Mat3, Mat4, Vec2, Vec3};

use crate::interface::STAR_FOOTPRINT_PIXELS;

/// Angular radius of the moon's disc seen from the Earth, in radians: its
/// mean, 0.259 degree.
pub const MOON_ANGULAR_RADIUS: f32 = 0.259 * PI / 180.0;

/// What a Lambert sphere's light at full phase is multiplied by, against a
/// flat disc facing the light: two thirds.
const LAMBERT_SPHERE_FULL_PHASE: f32 = 2.0 / 3.0;

/// Highest albedo the moon's disc is given: past it, near a new moon, the
/// light astronomy gives is earthshine and scattering a Lambert sphere
/// cannot return, and the disc is barely lit anyway.
pub const MAX_MOON_ALBEDO: f32 = 1.0;

/// The turn of the sky and the phase of the moon at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CelestialSphere {
    /// Takes a direction of the equatorial frame (X towards the vernal
    /// equinox, Z towards the north celestial pole) to the axes of the
    /// world: the stars and the moon's north turn with it.
    pub world_from_equatorial: Mat3,
    /// Angle at the moon between the sun and the Earth, in radians: 0 at
    /// full moon, pi at new moon.
    pub moon_phase_angle: f32,
}

impl CelestialSphere {
    /// The sky of a map at the pole of the world, with a full moon: what
    /// the renderer shows until it is told the hour.
    pub const UNTURNED: Self = Self {
        world_from_equatorial: Mat3::IDENTITY,
        moon_phase_angle: 0.0,
    };
}

/// One star: where it is on the sky and what light it gives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Star {
    /// Unit vector towards the star in the equatorial frame.
    pub direction: Vec3,
    /// Illuminance it gives above the atmosphere, in lux, as red, green and
    /// blue.
    pub illuminance: Vec3,
}

/// One star as the graphics card reads it; mirrors `StarInput` in
/// `shaders/stars.slang`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct StarVertex {
    /// Unit vector towards the star in the equatorial frame.
    pub(crate) direction: [f32; 3],
    /// Illuminance above the atmosphere, in lux, red, green and blue.
    pub(crate) illuminance: [f32; 3],
}

impl From<&Star> for StarVertex {
    fn from(star: &Star) -> Self {
        Self {
            direction: star.direction.normalize_or_zero().to_array(),
            illuminance: star.illuminance.max(Vec3::ZERO).to_array(),
        }
    }
}

/// The light a Lambert sphere sends towards a viewer at `phase_angle` (0
/// full, pi new), against what it sends at full phase: from 1 to 0.
#[must_use]
pub fn lambert_sphere_phase(phase_angle: f32) -> f32 {
    let angle = phase_angle.abs().min(PI);
    ((angle.sin() + (PI - angle) * angle.cos()) / PI).max(0.0)
}

/// The albedo the moon's disc is drawn with so that, lit by the sun with
/// `sun_lux` above the atmosphere and seen at `phase_angle`, the light it
/// sends the Earth is `moon_lux`: what a Lambert sphere of that albedo and
/// of the moon's size gives. Between 0 and [`MAX_MOON_ALBEDO`].
#[must_use]
pub fn moon_disc_albedo(sun_lux: f32, moon_lux: f32, phase_angle: f32) -> f32 {
    let solid_angle = PI * MOON_ANGULAR_RADIUS.sin().powi(2);
    let white_sphere =
        LAMBERT_SPHERE_FULL_PHASE * sun_lux * solid_angle / PI * lambert_sphere_phase(phase_angle);
    if white_sphere > 0.0 && moon_lux > 0.0 {
        (moon_lux / white_sphere).min(MAX_MOON_ALBEDO)
    } else {
        0.0
    }
}

/// The share of a star's light the pixel whose centre is at `pixel` gets,
/// the star being at `centre`, both in pixels: the product along each axis
/// of a tent reaching the edge of the star's point, half
/// [`STAR_FOOTPRINT_PIXELS`] from its place, as `star_splat_weight` in
/// `shaders/stars.slang`. Over the pixels the point covers the shares add
/// up to one, wherever the star falls.
#[must_use]
pub fn star_splat_weight(pixel: Vec2, centre: Vec2) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a few pixels, which a float holds exactly"
    )]
    let radius = STAR_FOOTPRINT_PIXELS as f32 / 2.0;
    let share = (Vec2::splat(radius) - (pixel - centre).abs()).max(Vec2::ZERO) / (radius * radius);
    share.x * share.y
}

/// The solid angle one pixel at the centre of a picture `height` pixels
/// high covers, seen with `vertical_fov` radians: what a star's
/// illuminance is spread over.
#[must_use]
pub(crate) fn pixel_solid_angle(vertical_fov: f32, height: u32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a picture height, which a float holds exactly"
    )]
    let height = height.max(1) as f32;
    let side = 2.0 * (vertical_fov / 2.0).tan() / height;
    side * side
}

/// What the shaders read of the moon and the stars in the values of a
/// frame, as `FrameUniforms` describes each.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CelestialUniforms {
    pub(crate) moon_surface: [f32; 4],
    pub(crate) celestial: [f32; 4],
    pub(crate) world_from_equatorial: [f32; 16],
}

impl CelestialUniforms {
    /// The values of `sphere` with the sun of `sun_lux` and the moon of
    /// `moon_lux` above the atmosphere, for a moon map whose mean albedo is
    /// `map_mean`, in a picture of `height` pixels seen with
    /// `vertical_fov` radians.
    pub(crate) fn new(
        sphere: &CelestialSphere,
        sun_lux: f32,
        moon_lux: f32,
        map_mean: f32,
        vertical_fov: f32,
        height: u32,
    ) -> Self {
        let north = (sphere.world_from_equatorial * Vec3::Z).normalize_or_zero();
        let albedo = moon_disc_albedo(sun_lux, moon_lux, sphere.moon_phase_angle);
        let per_map_unit = if map_mean > 0.0 {
            albedo / map_mean
        } else {
            0.0
        };
        let pixel = pixel_solid_angle(vertical_fov, height);
        Self {
            moon_surface: north.extend(per_map_unit).to_array(),
            celestial: [
                MOON_ANGULAR_RADIUS.cos(),
                MOON_ANGULAR_RADIUS.sin(),
                1.0 / pixel,
                pixel.sqrt(),
            ],
            world_from_equatorial: Mat4::from_mat3(sphere.world_from_equatorial).to_cols_array(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f32 = 1e-4;

    /// The light a Lambert sphere of `albedo` sends the Earth, summed over
    /// its disc pixel by pixel as the shader draws it.
    fn summed_disc(albedo: f32, sun_lux: f32, phase_angle: f32) -> f32 {
        const STEPS: u16 = 400;
        let to_sun = Vec3::new(phase_angle.sin(), 0.0, phase_angle.cos());
        let radius = MOON_ANGULAR_RADIUS.sin();
        let cell = 2.0 * radius / f32::from(STEPS);
        let mut total = 0.0;
        for row in 0..STEPS {
            for column in 0..STEPS {
                let x = (f32::from(column) + 0.5) * cell - radius;
                let y = (f32::from(row) + 0.5) * cell - radius;
                let across = (x * x + y * y) / (radius * radius);
                if across < 1.0 {
                    // The point of the sphere seen there, its normal towards
                    // the Earth along +Z.
                    let normal = Vec3::new(x / radius, y / radius, (1.0 - across).sqrt());
                    let radiance = albedo * sun_lux * normal.dot(to_sun).max(0.0) / PI;
                    total += radiance * cell * cell;
                }
            }
        }
        total
    }

    #[test]
    fn a_lambert_sphere_fades_from_full_to_new() {
        assert!((lambert_sphere_phase(0.0) - 1.0).abs() < TOLERANCE);
        assert!((lambert_sphere_phase(PI / 2.0) - 1.0 / PI).abs() < TOLERANCE);
        assert!(lambert_sphere_phase(PI).abs() < TOLERANCE);
        let mut previous = 1.0;
        for step in 1..=18_u8 {
            let phase = lambert_sphere_phase(f32::from(step) * PI / 18.0);
            assert!(phase <= previous, "{step}");
            previous = phase;
        }
    }

    #[test]
    fn the_disc_sends_the_light_astronomy_gives() {
        let sun_lux = 128_000.0;
        for (phase_angle, moon_lux) in [(0.0, 0.3), (0.8, 0.1), (PI / 2.0, 0.03), (2.4, 0.004)] {
            let albedo = moon_disc_albedo(sun_lux, moon_lux, phase_angle);
            assert!(
                albedo > 0.0 && albedo < MAX_MOON_ALBEDO,
                "{phase_angle}: {albedo}"
            );
            let summed = summed_disc(albedo, sun_lux, phase_angle);
            assert!(
                (summed - moon_lux).abs() < moon_lux * 0.01,
                "{phase_angle}: {summed} against {moon_lux}"
            );
        }
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the values are set, not computed")]
    fn a_new_moon_or_no_light_leaves_the_disc_dark_and_never_too_bright() {
        assert_eq!(moon_disc_albedo(128_000.0, 0.0, 0.0), 0.0);
        assert_eq!(moon_disc_albedo(0.0, 0.3, 0.0), 0.0);
        assert_eq!(moon_disc_albedo(128_000.0, 0.01, PI), 0.0);
        assert_eq!(moon_disc_albedo(128_000.0, 0.01, 3.1), MAX_MOON_ALBEDO);
    }

    /// The centres of the pixels the point of a star at `centre` covers:
    /// those inside its square of [`STAR_FOOTPRINT_PIXELS`] a side.
    fn covered_pixels(centre: Vec2) -> Vec<Vec2> {
        let half = f32::from(u8::try_from(STAR_FOOTPRINT_PIXELS).unwrap()) / 2.0;
        let first = (centre - Vec2::splat(half)).floor();
        let mut pixels = Vec::new();
        for row in 0..=STAR_FOOTPRINT_PIXELS {
            for column in 0..=STAR_FOOTPRINT_PIXELS {
                let pixel = first
                    + Vec2::new(
                        f32::from(u8::try_from(column).unwrap()),
                        f32::from(u8::try_from(row).unwrap()),
                    )
                    + Vec2::splat(0.5);
                let offset = (pixel - centre).abs();
                if offset.x < half && offset.y < half {
                    pixels.push(pixel);
                }
            }
        }
        pixels
    }

    #[test]
    fn a_star_glides_across_pixels_with_its_whole_light() {
        const STEPS: u16 = 300;
        const ACROSS: Vec2 = Vec2::new(2.5, 0.7);
        let watched = Vec2::new(11.5, 20.5);
        let mut previous: Option<f32> = None;
        for step in 0..=STEPS {
            // Across three pixel edges in x, and slanting in y.
            let along = f32::from(step) / f32::from(STEPS);
            let centre = Vec2::new(10.2 + ACROSS.x * along, 20.1 + ACROSS.y * along);
            // The shares of the pixels the point covers add up to the whole
            // light, and no share falls outside the point.
            let total: f32 = covered_pixels(centre)
                .iter()
                .map(|pixel| star_splat_weight(*pixel, centre))
                .sum();
            assert!((total - 1.0).abs() < TOLERANCE, "{centre}: {total}");
            // A pixel's share changes no faster than the star moves along
            // each axis: it fades in and out, never jumps.
            let share = star_splat_weight(watched, centre);
            if let Some(previous) = previous {
                let moved = (ACROSS.x + ACROSS.y) / f32::from(STEPS);
                assert!((share - previous).abs() <= moved + TOLERANCE, "{centre}");
            }
            previous = Some(share);
        }
    }

    #[test]
    fn a_pixel_covers_the_square_of_its_angle() {
        let fov = 60.0_f32.to_radians();
        let pixel = pixel_solid_angle(fov, 1080);
        let angle = fov / 1080.0;
        // Near the centre a pixel spans the field divided by the height,
        // stretched by the tangent of the half field over that half field.
        let stretch = (fov / 2.0).tan() / (fov / 2.0);
        assert!(pixel > angle * angle, "{pixel}");
        assert!(
            (pixel - angle * angle * stretch * stretch).abs() < pixel * TOLERANCE,
            "{pixel}"
        );
        assert!(pixel_solid_angle(fov, 0).is_finite());
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the star's values are exact")]
    fn the_moons_north_turns_with_the_sky_and_its_albedo_is_per_unit_of_its_map() {
        let turned = CelestialSphere {
            world_from_equatorial: Mat3::from_rotation_x(0.5),
            moon_phase_angle: 0.0,
        };
        let uniforms = CelestialUniforms::new(&turned, 128_000.0, 0.3, 0.5, 1.0, 1080);
        let north = Vec3::new(
            uniforms.moon_surface[0],
            uniforms.moon_surface[1],
            uniforms.moon_surface[2],
        );
        assert!(north.abs_diff_eq(Mat3::from_rotation_x(0.5) * Vec3::Z, TOLERANCE));
        let albedo = moon_disc_albedo(128_000.0, 0.3, 0.0);
        assert!((uniforms.moon_surface[3] - albedo / 0.5).abs() < TOLERANCE);
        assert!((uniforms.celestial[0] - MOON_ANGULAR_RADIUS.cos()).abs() < 1e-7);
        assert!((uniforms.celestial[2] * uniforms.celestial[3].powi(2) - 1.0).abs() < TOLERANCE);
        let star = StarVertex::from(&Star {
            direction: Vec3::new(0.0, 0.0, 2.0),
            illuminance: Vec3::new(1.0, -1.0, 0.5),
        });
        assert_eq!(star.direction, [0.0, 0.0, 1.0]);
        assert_eq!(star.illuminance, [1.0, 0.0, 0.5]);
    }
}
