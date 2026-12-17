//! Math types and the engine's coordinate conventions.
//!
//! Distances are in metres and angles in radians. The world is right-handed
//! with Z up, as in Blender: at zero yaw a viewer looks along +Y with +X on
//! their right.

use std::f32::consts::{PI, TAU};

pub use glam::camera;
pub use glam::{Mat3, Mat4, Quat, Vec2, Vec3, Vec4};

/// World axis on the right of a viewer at zero yaw.
pub const WORLD_RIGHT: Vec3 = Vec3::X;

/// World axis a viewer at zero yaw and zero pitch looks along.
pub const WORLD_FORWARD: Vec3 = Vec3::Y;

/// World axis pointing away from the ground.
pub const WORLD_UP: Vec3 = Vec3::Z;

/// Steepest pitch a view can take, just short of straight up or down so the
/// view never flips over.
pub const MAX_VIEW_PITCH: f32 = 89.0_f32.to_radians();

/// Direction a viewer looks in, as a heading and an elevation.
///
/// Yaw turns around [`WORLD_UP`], positive to the left; it is kept within
/// `-PI..PI`. Pitch is positive upwards and limited to [`MAX_VIEW_PITCH`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ViewAngles {
    yaw: f32,
    pitch: f32,
}

impl ViewAngles {
    /// Builds view angles, wrapping the yaw and limiting the pitch.
    #[must_use]
    pub fn new(yaw: f32, pitch: f32) -> Self {
        Self {
            yaw: (yaw + PI).rem_euclid(TAU) - PI,
            pitch: pitch.clamp(-MAX_VIEW_PITCH, MAX_VIEW_PITCH),
        }
    }

    /// Heading around [`WORLD_UP`], positive to the left.
    #[must_use]
    pub fn yaw(self) -> f32 {
        self.yaw
    }

    /// Elevation above the horizon, positive upwards.
    #[must_use]
    pub fn pitch(self) -> f32 {
        self.pitch
    }

    /// The same view turned by the given amounts.
    #[must_use]
    pub fn turned(self, yaw_delta: f32, pitch_delta: f32) -> Self {
        Self::new(self.yaw + yaw_delta, self.pitch + pitch_delta)
    }

    /// Unit vector the viewer looks along.
    #[must_use]
    pub fn forward(self) -> Vec3 {
        let (yaw_sin, yaw_cos) = self.yaw.sin_cos();
        let (pitch_sin, pitch_cos) = self.pitch.sin_cos();
        Vec3::new(-yaw_sin * pitch_cos, yaw_cos * pitch_cos, pitch_sin)
    }

    /// Horizontal unit vector on the viewer's right.
    #[must_use]
    pub fn right(self) -> Vec3 {
        let (yaw_sin, yaw_cos) = self.yaw.sin_cos();
        Vec3::new(yaw_cos, yaw_sin, 0.0)
    }
}

/// A place to stand in a scene and a direction to look in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StartPoint {
    /// Where the feet are, on the floor.
    pub position: Vec3,
    /// Direction to look in.
    pub angles: ViewAngles,
}

/// Axis-aligned box, the building block of code-generated geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    min: Vec3,
    max: Vec3,
}

impl Aabb {
    /// Builds the box spanning two opposite corners, given in any order.
    #[must_use]
    pub fn from_corners(a: Vec3, b: Vec3) -> Self {
        Self {
            min: a.min(b),
            max: a.max(b),
        }
    }

    /// Corner with the smallest coordinates.
    #[must_use]
    pub fn min(self) -> Vec3 {
        self.min
    }

    /// Corner with the largest coordinates.
    #[must_use]
    pub fn max(self) -> Vec3 {
        self.max
    }

    /// Point at the middle of the box.
    #[must_use]
    pub fn center(self) -> Vec3 {
        self.min.midpoint(self.max)
    }

    /// Extent of the box along each axis.
    #[must_use]
    pub fn size(self) -> Vec3 {
        self.max - self.min
    }

    /// Whether the two boxes share some volume; touching faces do not count.
    #[must_use]
    pub fn overlaps(self, other: Self) -> bool {
        self.min.cmplt(other.max).all() && other.min.cmplt(self.max).all()
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use super::*;

    const TOLERANCE: f32 = 1e-6;

    fn assert_close(actual: Vec3, expected: Vec3) {
        assert!(
            actual.abs_diff_eq(expected, TOLERANCE),
            "{actual} is not {expected}"
        );
    }

    #[test]
    fn world_axes_are_right_handed_with_z_up() {
        assert_close(WORLD_RIGHT.cross(WORLD_FORWARD), WORLD_UP);
        assert_close(WORLD_UP, Vec3::Z);
    }

    #[test]
    fn zero_angles_look_forward_with_right_on_the_right() {
        let view = ViewAngles::default();
        assert_close(view.forward(), WORLD_FORWARD);
        assert_close(view.right(), WORLD_RIGHT);
    }

    #[test]
    fn positive_yaw_turns_left() {
        let view = ViewAngles::new(FRAC_PI_2, 0.0);
        assert_close(view.forward(), -WORLD_RIGHT);
        assert_close(view.right(), WORLD_FORWARD);
    }

    #[test]
    fn positive_pitch_looks_up() {
        let view = ViewAngles::new(0.0, 0.5);
        assert!(view.forward().z > 0.0);
        assert!((view.forward().length() - 1.0).abs() < TOLERANCE);
    }

    #[test]
    fn pitch_is_limited_and_yaw_wraps() {
        let view = ViewAngles::default().turned(TAU + 0.25, 10.0);
        assert!((view.yaw() - 0.25).abs() < TOLERANCE);
        assert!((view.pitch() - MAX_VIEW_PITCH).abs() < TOLERANCE);
    }

    #[test]
    fn aabb_orders_its_corners() {
        let aabb = Aabb::from_corners(Vec3::new(1.0, -2.0, 3.0), Vec3::new(-1.0, 2.0, 0.0));
        assert_close(aabb.min(), Vec3::new(-1.0, -2.0, 0.0));
        assert_close(aabb.max(), Vec3::new(1.0, 2.0, 3.0));
        assert_close(aabb.center(), Vec3::new(0.0, 0.0, 1.5));
        assert_close(aabb.size(), Vec3::new(2.0, 4.0, 3.0));
    }

    #[test]
    fn touching_boxes_do_not_overlap() {
        let unit = Aabb::from_corners(Vec3::ZERO, Vec3::ONE);
        let touching = Aabb::from_corners(Vec3::X, Vec3::new(2.0, 1.0, 1.0));
        let crossing = Aabb::from_corners(Vec3::splat(0.5), Vec3::splat(1.5));
        assert!(!unit.overlaps(touching));
        assert!(unit.overlaps(crossing));
    }
}
