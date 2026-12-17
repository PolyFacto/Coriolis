//! A camera that flies freely through the scene, for looking around.

use std::time::Duration;

use coriolis_core::math::{Vec3, ViewAngles, WORLD_UP};

use crate::input::turned_by_mouse;
use crate::settings::FreeCameraSettings;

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
    /// Places the camera at `position`, looking along `angles`.
    pub(crate) fn new(position: Vec3, angles: ViewAngles) -> Self {
        Self {
            previous_position: position,
            position,
            angles,
        }
    }

    /// Turns the view by a mouse movement.
    pub(crate) fn look(&mut self, mouse_delta: (f32, f32), sensitivity: f32) {
        self.angles = turned_by_mouse(self.angles, mouse_delta, sensitivity);
    }

    /// Advances the camera by one simulation step.
    pub(crate) fn step(
        &mut self,
        intent: CameraIntent,
        settings: &FreeCameraSettings,
        step: Duration,
    ) {
        let direction = (self.angles.forward() * intent.forward
            + self.angles.right() * intent.right
            + WORLD_UP * intent.up)
            .clamp_length_max(1.0);
        let speed = if intent.fast {
            settings.speed * settings.fast_speed_factor
        } else {
            settings.speed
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
    const SPEED: f32 = 5.0;
    const FAST_SPEED_FACTOR: f32 = 5.0;
    const SETTINGS: FreeCameraSettings = FreeCameraSettings {
        speed: SPEED,
        fast_speed_factor: FAST_SPEED_FACTOR,
    };

    fn camera() -> FreeCamera {
        FreeCamera::new(Vec3::ZERO, ViewAngles::default())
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
            &SETTINGS,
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
            &SETTINGS,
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
            &SETTINGS,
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
        camera.step(intent, &SETTINGS, ONE_SECOND);
        camera.step(intent, &SETTINGS, ONE_SECOND);
        assert_close(camera.position_at(0.0), WORLD_UP * SPEED);
        assert_close(camera.position_at(0.5), WORLD_UP * SPEED * 1.5);
    }

    #[test]
    fn the_mouse_turns_the_view() {
        let mut camera = camera();
        camera.look((100.0, 0.0), 0.002);
        assert!(camera.angles().forward().dot(WORLD_RIGHT) > 0.0);
    }
}
