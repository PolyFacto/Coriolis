//! Client settings read from a data file: mouse, free camera and view.

use coriolis_core::data::{InvalidValue, Record, require_positive};
use serde::Deserialize;

/// What the client lets the owner tune that is not part of the simulation.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClientSettings {
    /// View rotation per unit of mouse movement, in radians.
    pub(crate) mouse_sensitivity: f32,
    /// How the free camera flies.
    pub(crate) free_camera: FreeCameraSettings,
    /// How the first-person view follows the character.
    pub(crate) view: ViewSettings,
}

/// How the free camera flies.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FreeCameraSettings {
    /// Flying speed, in metres per second.
    pub(crate) speed: f32,
    /// How many times faster the camera flies while the fast key is held.
    pub(crate) fast_speed_factor: f32,
}

/// How the first-person view follows the character.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ViewSettings {
    /// Time, in seconds, the view takes to catch up with about two thirds
    /// of a stair step.
    pub(crate) step_smoothing_time: f32,
}

impl Record for ClientSettings {
    fn validate(&self) -> Result<(), InvalidValue> {
        require_positive(self.mouse_sensitivity, "mouse_sensitivity")?;
        require_positive(self.free_camera.speed, "free_camera.speed")?;
        require_positive(
            self.free_camera.fast_speed_factor,
            "free_camera.fast_speed_factor",
        )?;
        require_positive(self.view.step_smoothing_time, "view.step_smoothing_time")
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::{DataError, parse_record};

    use super::*;
    use crate::app::BUILT_IN_SETTINGS;

    #[test]
    fn the_shipped_settings_are_valid() {
        assert!(parse_record::<ClientSettings>(BUILT_IN_SETTINGS).is_ok());
    }

    #[test]
    fn a_camera_that_cannot_fly_is_refused() {
        let text = BUILT_IN_SETTINGS.replace("speed: 5.0", "speed: 0.0");
        assert!(matches!(
            parse_record::<ClientSettings>(&text),
            Err(DataError::OutOfRange {
                field: "free_camera.speed",
                ..
            })
        ));
    }
}
