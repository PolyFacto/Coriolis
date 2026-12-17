//! A camera that flies freely through the scene, for looking around.

use std::time::Duration;

use coriolis_core::math::{Vec3, ViewAngles, WORLD_UP};
use coriolis_samples::ViewPoint;

/// Flying speed, in metres per second.
const SPEED: f32 = 5.0;

/// How many times faster the camera flies while the fast key is held.
const FAST_SPEED_FACTOR: f32 = 5.0;

/// View rotation per unit of mouse movement, in radians.
const MOUSE_SENSITIVITY: f32 = 0.002;

/// What the user asks of the camera during one simulation step.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct CameraIntent {
    /// Along the view direction: 1 forwards, -1 backwards.
    pub(crate) forward: f32,
    /// Sideways: 1 to the right, -1 to the left.
    pub(crate) right: f32,
    /// Vertically: 1 up, -1 down.
    pub(crate) up: f32,
    /// Whether to fly at the fast speed.
    pub(crate) fast: bool,
}

/// A free-flying camera.
///
/// Its position advances in fixed simulation steps and is blended between
/// the last two steps for drawing; its view angles follow the mouse directly.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FreeCamera {
    previous_position: Vec3,
    position: Vec3,
    angles: ViewAngles,
}

impl FreeCamera {
    /// Places the camera at a view point.
    pub(crate) fn new(start: ViewPoint) -> Self {
        Self {
            previous_position: start.position,
            position: start.position,
            angles: start.angles,
        }
    }

    /// Turns the view by a mouse movement: right turns right, down looks down.
    pub(crate) fn look(&mut self, mouse_delta_x: f32, mouse_delta_y: f32) {
        self.angles = self.angles.turned(
            -mouse_delta_x * MOUSE_SENSITIVITY,
            -mouse_delta_y * MOUSE_SENSITIVITY,
        );
    }

    /// Advances the camera by one simulation step.
    pub(crate) fn step(&mut self, intent: CameraIntent, step: Duration) {
        let direction = (self.angles.forward() * intent.forward
            + self.angles.right() * intent.right
            + WORLD_UP * intent.up)
            .clamp_length_max(1.0);
        let speed = if intent.fast {
            SPEED * FAST_SPEED_FACTOR
        } else {
            SPEED
        };
        self.previous_position = self.position;
        self.position += direction * speed * step.as_secs_f32();
    }

    /// Position to draw from, `interpolation` of the way from the previous
    /// step (0) to the latest one (1).
    pub(crate) fn position_at(&self, interpolation: f32) -> Vec3 {
        self.previous_position.lerp(self.position, interpolation)
    }

    /// Direction the camera looks in.
    pub(crate) fn angles(&self) -> ViewAngles {
        self.angles
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::{WORLD_FORWARD, WORLD_RIGHT};

    use super::*;

    const TOLERANCE: f32 = 1e-4;
    const ONE_SECOND: Duration = Duration::from_secs(1);

    fn camera() -> FreeCamera {
        FreeCamera::new(ViewPoint {
            position: Vec3::ZERO,
            angles: ViewAngles::default(),
        })
    }

    fn assert_close(actual: Vec3, expected: Vec3) {
        assert!(
            actual.abs_diff_eq(expected, TOLERANCE),
            "{actual} is not {expected}"
        );
    }

    #[test]
    fn flying_forward_follows_the_view_direction() {
        let mut camera = camera();
        camera.step(
            CameraIntent {
                forward: 1.0,
                ..CameraIntent::default()
            },
            ONE_SECOND,
        );
        assert_close(camera.position_at(1.0), WORLD_FORWARD * SPEED);
    }

    #[test]
    fn diagonal_flight_is_not_faster() {
        let mut camera = camera();
        camera.step(
            CameraIntent {
                forward: 1.0,
                right: 1.0,
                up: 1.0,
                fast: false,
            },
            ONE_SECOND,
        );
        assert!((camera.position_at(1.0).length() - SPEED).abs() < TOLERANCE);
    }

    #[test]
    fn the_fast_key_multiplies_the_speed() {
        let mut camera = camera();
        camera.step(
            CameraIntent {
                right: 1.0,
                fast: true,
                ..CameraIntent::default()
            },
            ONE_SECOND,
        );
        assert_close(
            camera.position_at(1.0),
            WORLD_RIGHT * SPEED * FAST_SPEED_FACTOR,
        );
    }

    #[test]
    fn drawing_blends_the_last_two_steps() {
        let mut camera = camera();
        let intent = CameraIntent {
            up: 1.0,
            ..CameraIntent::default()
        };
        camera.step(intent, ONE_SECOND);
        camera.step(intent, ONE_SECOND);
        assert_close(camera.position_at(0.0), WORLD_UP * SPEED);
        assert_close(camera.position_at(0.5), WORLD_UP * SPEED * 1.5);
    }

    #[test]
    fn moving_the_mouse_right_and_down_turns_right_and_down() {
        let mut camera = camera();
        camera.look(100.0, 100.0);
        let forward = camera.angles().forward();
        assert!(forward.dot(WORLD_RIGHT) > 0.0);
        assert!(forward.dot(WORLD_UP) < 0.0);
    }
}
