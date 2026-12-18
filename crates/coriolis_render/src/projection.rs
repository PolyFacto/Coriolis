//! Camera matrices for Vulkan's clip space.

use coriolis_core::math::camera::rh::proj::vulkan::perspective_infinite_reverse;
use coriolis_core::math::camera::rh::view::look_to_mat4;
use coriolis_core::math::{Mat4, Vec3, WORLD_UP};

/// Projection from view space to Vulkan clip space.
///
/// Depth is reversed and the far plane is at infinity: the near plane maps to
/// a depth of 1 and distant points tend towards 0, which keeps precision even
/// over kilometres. Clip-space Y points down, as Vulkan expects.
pub(crate) fn clip_from_view(vertical_fov: f32, aspect_ratio: f32, near: f32) -> Mat4 {
    perspective_infinite_reverse(vertical_fov, aspect_ratio, near)
}

/// A pixel count as a float, for viewports, aspect ratios and screen
/// coordinates.
pub(crate) fn pixels_as_f32(pixels: u32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "window sizes are far below the 2^24 pixels a float counts exactly"
    )]
    let pixels = pixels as f32;
    pixels
}

/// Rotation from world space to the view space of a camera at the origin.
///
/// Rendering is camera-relative: positions are expressed relative to the
/// camera before this rotation is applied, so the view has no translation.
pub(crate) fn view_from_camera_relative_world(forward: Vec3) -> Mat4 {
    look_to_mat4(Vec3::ZERO, forward, WORLD_UP)
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use coriolis_core::math::{Vec4, WORLD_FORWARD, WORLD_RIGHT};

    use super::*;

    const TOLERANCE: f32 = 1e-5;
    const NEAR: f32 = 0.1;

    fn project(world_point: Vec3) -> Vec3 {
        let clip_from_world =
            clip_from_view(FRAC_PI_2, 1.0, NEAR) * view_from_camera_relative_world(WORLD_FORWARD);
        let clip: Vec4 = clip_from_world * world_point.extend(1.0);
        clip.truncate() / clip.w
    }

    #[test]
    fn a_point_straight_ahead_lands_in_the_middle_of_the_screen() {
        let projected = project(WORLD_FORWARD * 10.0);
        assert!(projected.x.abs() < TOLERANCE);
        assert!(projected.y.abs() < TOLERANCE);
    }

    #[test]
    fn right_is_right_and_up_is_towards_the_top_of_the_screen() {
        let to_the_right = project(WORLD_FORWARD * 10.0 + WORLD_RIGHT);
        let above = project(WORLD_FORWARD * 10.0 + WORLD_UP);
        assert!(to_the_right.x > 0.0);
        assert!(above.y < 0.0);
    }

    #[test]
    fn depth_is_one_on_the_near_plane_and_falls_towards_zero() {
        let near = project(WORLD_FORWARD * NEAR);
        let far = project(WORLD_FORWARD * 8000.0);
        assert!((near.z - 1.0).abs() < TOLERANCE);
        assert!(far.z > 0.0 && far.z < 1e-3);
    }
}
