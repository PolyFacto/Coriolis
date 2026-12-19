//! The rules that choose the level of detail an object is drawn at.
//!
//! A level is shown when the gap between its shape and the full model makes
//! less than a threshold of pixels on screen, seen from the nearest point
//! of the ball that holds the model, so that the choice errs towards
//! detail. The graphics card applies the rules in its shaders, object by
//! object, each frame. They are written here too, in the same terms, so
//! that they are tested without a graphics card. A change to one side is a
//! change to the other.

use coriolis_core::math::Vec3;
use coriolis_geometry::Sphere;

use crate::culling::Placement;
use crate::occlusion::ScreenProjection;
use crate::projection::pixels_as_f32;

/// How far beyond the threshold an object that shows a level must go
/// before it goes to a lighter one, as a share of the threshold: a player
/// standing on the limit then sees nothing change back and forth. Going
/// back to a finer level needs no margin, so that a level never differs
/// from the full model by more than the threshold.
pub const HYSTERESIS: f32 = 0.15;

/// Half of a whole: the screen is seen from its middle.
const HALF: f32 = 0.5;

/// How the error of a level becomes pixels in a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetailProjection {
    /// How many pixels high a metre seen from one metre away looks.
    pixels_per_metre: f32,
    /// How many pixels of error a level may make.
    threshold_pixels: f32,
}

impl DetailProjection {
    /// The projection of a camera that lays what it sees on `projection`,
    /// with a level allowed `threshold_pixels` of error. The resolution and
    /// the field of view both count: in 4K an object stays detailed farther
    /// than in 1080p, and farther with a narrower field of view.
    #[must_use]
    pub fn new(projection: &ScreenProjection, threshold_pixels: f32) -> Self {
        let [_, _, _, vertical_scale] = projection.down_and_scale();
        Self {
            pixels_per_metre: vertical_scale * pixels_as_f32(projection.size().height) * HALF,
            threshold_pixels,
        }
    }

    /// How many pixels an error of `error` metres seen from `distance`
    /// metres makes on screen.
    #[must_use]
    pub fn pixels(&self, error: f32, distance: f32) -> f32 {
        error * self.pixels_per_metre / distance
    }

    /// What the error of a level is multiplied by to be compared with the
    /// distance it is seen from: a level fits when the product is no
    /// larger.
    #[must_use]
    pub fn error_scale(&self) -> f32 {
        self.pixels_per_metre / self.threshold_pixels
    }
}

/// The errors of the levels of an object, as the graphics card takes them:
/// in metres, scaled as the object is placed, and multiplied by its
/// `detail`, so that at 2 each level is kept twice as far.
///
/// `errors` start with that of the full model, zero, and never shrink.
#[must_use]
pub fn instance_errors(errors: &[f32], placement: &Placement, detail: f32) -> Vec<f32> {
    errors
        .iter()
        .map(|error| error * placement.scale() * detail)
        .collect()
}

/// The distance from a viewpoint to the nearest point of the ball that
/// holds a model, never closer than `near`: from inside the ball, the
/// model is seen from as close as anything is.
#[must_use]
pub fn nearest_distance(placement: &Placement, bounds: Sphere, viewpoint: Vec3, near: f32) -> f32 {
    let center = placement.relative_to_camera(viewpoint, bounds.center);
    (center.length() - bounds.radius * placement.scale()).max(near)
}

/// The level an object shows, from the errors of its levels as
/// [`instance_errors`] gives them, of which it may use the first
/// `level_count`, seen from `distance` metres. `previous` is the level it
/// showed in the frame before, when known: a lighter level than that one
/// must fit by [`HYSTERESIS`] more.
#[must_use]
pub fn choose_level(
    errors: &[f32],
    level_count: usize,
    error_scale: f32,
    distance: f32,
    previous: Option<usize>,
) -> usize {
    let mut chosen = 0;
    for (level, error) in errors.iter().enumerate().take(level_count).skip(1) {
        let is_lighter = previous.is_some_and(|previous| level > previous);
        let margin = if is_lighter { 1.0 + HYSTERESIS } else { 1.0 };
        if error * error_scale * margin > distance {
            break;
        }
        chosen = level;
    }
    chosen
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::{Mat4, ViewAngles};

    use super::*;
    use crate::occlusion::GridSize;
    use crate::projection::{clip_from_view, view_from_camera_relative_world};

    /// The camera of the tests: the game's vertical field of view of 60
    /// degrees.
    const VERTICAL_FOV: f32 = std::f32::consts::FRAC_PI_3;
    const ASPECT_RATIO: f32 = 16.0 / 9.0;
    const NEAR: f32 = 0.05;
    const FULL_HD: GridSize = GridSize {
        width: 1920,
        height: 1080,
    };
    const ULTRA_HD: GridSize = GridSize {
        width: 3840,
        height: 2160,
    };

    /// The errors of a model of six levels, in metres.
    const ERRORS: [f32; 6] = [0.0, 0.001, 0.002, 0.004, 0.01, 0.03];

    fn projection(fov: f32, size: GridSize, threshold: f32) -> DetailProjection {
        let clip = clip_from_view(fov, ASPECT_RATIO, NEAR)
            * view_from_camera_relative_world(ViewAngles::new(0.3, 0.1).forward());
        DetailProjection::new(&ScreenProjection::new(clip, size), threshold)
    }

    fn at(distance: f32, projection: DetailProjection) -> usize {
        choose_level(
            &ERRORS,
            ERRORS.len(),
            projection.error_scale(),
            distance,
            None,
        )
    }

    #[test]
    fn the_error_on_screen_grows_with_resolution_and_shrinks_with_distance_and_field_of_view() {
        let full_hd = projection(VERTICAL_FOV, FULL_HD, 1.0);
        let ultra_hd = projection(VERTICAL_FOV, ULTRA_HD, 1.0);
        let wide = projection(VERTICAL_FOV * 1.5, FULL_HD, 1.0);
        let error = 0.01;
        assert!((ultra_hd.pixels(error, 10.0) - 2.0 * full_hd.pixels(error, 10.0)).abs() < 1e-4);
        assert!(full_hd.pixels(error, 20.0) < full_hd.pixels(error, 10.0));
        assert!(wide.pixels(error, 10.0) < full_hd.pixels(error, 10.0));
        // A centimetre at ten metres, at 1080p and 60 degrees: about nine
        // pixels.
        let expected = error / 10.0 / (VERTICAL_FOV / 2.0).tan() * 540.0;
        assert!((full_hd.pixels(error, 10.0) - expected).abs() < 1e-3);
        // In 4K the levels change twice as far.
        for distance in [3.0, 10.0, 40.0, 150.0] {
            assert_eq!(at(distance, full_hd), at(2.0 * distance, ultra_hd));
        }
    }

    #[test]
    fn the_level_chosen_never_differs_from_the_full_model_by_more_than_the_threshold() {
        for threshold in [1.0, 2.0, 3.0] {
            let projection = projection(VERTICAL_FOV, FULL_HD, threshold);
            let mut levels_seen = Vec::new();
            for step in 1..=2000_u16 {
                let distance = f32::from(step) * 0.25;
                let level = at(distance, projection);
                assert!(projection.pixels(ERRORS[level], distance) <= threshold * (1.0 + 1e-5));
                // The next level would have made more.
                if level + 1 < ERRORS.len() {
                    assert!(projection.pixels(ERRORS[level + 1], distance) > threshold);
                }
                if levels_seen.last() != Some(&level) {
                    levels_seen.push(level);
                }
            }
            // Farther is never more detailed, and every level is used.
            assert_eq!(levels_seen, [0, 1, 2, 3, 4, 5]);
        }
        // A larger threshold changes level nearer.
        let (one, three) = (
            projection(VERTICAL_FOV, FULL_HD, 1.0),
            projection(VERTICAL_FOV, FULL_HD, 3.0),
        );
        assert!(at(20.0, three) > at(20.0, one));
    }

    #[test]
    fn detail_and_lod_count_take_the_choice_over() {
        let projection = projection(VERTICAL_FOV, FULL_HD, 1.0);
        let placement = Placement::new(Mat4::IDENTITY);
        let normal = instance_errors(&ERRORS, &placement, 1.0);
        let detailed = instance_errors(&ERRORS, &placement, 2.0);
        let choose = |errors: &[f32], count: usize, distance: f32| {
            choose_level(errors, count, projection.error_scale(), distance, None)
        };
        // At twice the detail, a level is shown twice as far.
        for distance in [5.0, 20.0, 60.0] {
            assert_eq!(
                choose(&detailed, ERRORS.len(), 2.0 * distance),
                choose(&normal, ERRORS.len(), distance)
            );
        }
        // `lod_count` caps the level, and at one the model is always whole.
        assert_eq!(choose(&normal, 3, 10_000.0), 2);
        assert_eq!(choose(&normal, 1, 10_000.0), 0);
        // A model placed twice as large makes twice the error.
        let large = instance_errors(
            &ERRORS,
            &Placement::new(Mat4::from_scale(Vec3::splat(2.0))),
            1.0,
        );
        assert_eq!(
            choose(&large, ERRORS.len(), 40.0),
            choose(&normal, ERRORS.len(), 20.0)
        );
        // A model without levels never changes.
        assert_eq!(choose(&[0.0], 1, 10_000.0), 0);
    }

    #[test]
    fn the_nearest_point_of_the_ball_is_what_counts() {
        let placement = Placement::new(Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0)));
        let bounds = Sphere {
            center: Vec3::ZERO,
            radius: 2.0,
        };
        let distance = nearest_distance(&placement, bounds, Vec3::ZERO, NEAR);
        assert!((distance - 8.0).abs() < 1e-5);
        // A larger placement brings the nearest point closer.
        let doubled = Placement::new(
            Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0)) * Mat4::from_scale(Vec3::splat(2.0)),
        );
        assert!((nearest_distance(&doubled, bounds, Vec3::ZERO, NEAR) - 6.0).abs() < 1e-5);
        // From inside the ball, as from inside a building, the model is as
        // near as anything is: it shows its full level.
        let inside = nearest_distance(&placement, bounds, Vec3::new(9.0, 0.0, 0.0), NEAR);
        assert!((inside - NEAR).abs() < 1e-6);
        let projection = projection(VERTICAL_FOV, FULL_HD, 1.0);
        assert_eq!(at(inside, projection), 0);
    }

    #[test]
    fn a_level_is_kept_until_the_object_goes_well_beyond_the_threshold() {
        let projection = projection(VERTICAL_FOV, FULL_HD, 1.0);
        let scale = projection.error_scale();
        // Where level 2 starts to fit.
        let limit = ERRORS[2] * scale;
        let choose = |distance: f32, previous| {
            choose_level(&ERRORS, ERRORS.len(), scale, distance, previous)
        };
        assert_eq!(choose(limit * 1.01, None), 2);
        // Coming from level 1, a little beyond the limit is not enough.
        assert_eq!(choose(limit * 1.01, Some(1)), 1);
        assert_eq!(choose(limit * 1.1, Some(1)), 1);
        assert_eq!(choose(limit * (1.0 + HYSTERESIS) * 1.01, Some(1)), 2);
        // Once on level 2, it stays there back to the limit itself, and
        // goes back to level 1 as soon as level 2 would make too much.
        assert_eq!(choose(limit * 1.01, Some(2)), 2);
        assert_eq!(choose(limit * 0.99, Some(2)), 1);
        // Standing a little beyond the limit, swaying back and forth, the
        // level changes once and stays.
        let mut level = choose(limit * 0.99, None);
        let mut changes = 0;
        for step in 0..200_u16 {
            let sway = 1.0 + 0.05 * (f32::from(step) * 0.7).sin();
            let next = choose(limit * 1.01 * sway, Some(level));
            changes += usize::from(next != level);
            level = next;
        }
        assert!(changes <= 1, "{changes}");
    }
}
