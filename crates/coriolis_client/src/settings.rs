//! Client settings read from a data file: mouse, free camera, view and
//! network.

use std::time::Duration;

use coriolis_core::data::{InvalidValue, Record, require, require_positive};
use coriolis_net::{ConnectionSettings, MAX_INTENTS_PER_PACKET, Version};
use serde::Deserialize;

/// The client settings, relative to the directory the client is started in.
pub(crate) const SETTINGS_FILE: &str = "data/client.ron";

/// The client settings as they were when the client was built, used when
/// the file cannot be.
pub(crate) const BUILT_IN_SETTINGS: &str = include_str!("../../../data/client.ron");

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
    /// How the client talks to its server.
    pub(crate) network: NetworkSettings,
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

/// How characters are drawn from what the server says of them.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ViewSettings {
    /// Time, in seconds, the view takes to catch up with about two thirds
    /// of a stair step.
    pub(crate) step_smoothing_time: f32,
    /// Time, in seconds, a drawn character takes to reach the place the
    /// server last gave for it.
    pub(crate) snapshot_blend_time: f32,
}

/// How the client talks to its server.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NetworkSettings {
    /// Time, in seconds, after which a server that does not answer is given
    /// up on.
    pub(crate) connect_timeout: f32,
    /// Time, in seconds, between two attempts to reach the server.
    pub(crate) retry_interval: f32,
    /// Time, in seconds, without hearing from the server after which the
    /// connection is considered lost.
    pub(crate) silence_timeout: f32,
    /// How many of the previous steps' intents each packet repeats.
    pub(crate) intent_repeats: usize,
}

impl NetworkSettings {
    /// How a connection is made with these settings.
    pub(crate) fn connection(&self) -> ConnectionSettings {
        ConnectionSettings {
            connect_timeout: Duration::from_secs_f32(self.connect_timeout),
            retry_interval: Duration::from_secs_f32(self.retry_interval),
            silence_timeout: Duration::from_secs_f32(self.silence_timeout),
            version: Version::current(),
        }
    }
}

impl Record for ClientSettings {
    fn validate(&self) -> Result<(), InvalidValue> {
        require_positive(self.mouse_sensitivity, "mouse_sensitivity")?;
        require_positive(self.free_camera.speed, "free_camera.speed")?;
        require_positive(
            self.free_camera.fast_speed_factor,
            "free_camera.fast_speed_factor",
        )?;
        require_positive(self.view.step_smoothing_time, "view.step_smoothing_time")?;
        require_positive(self.view.snapshot_blend_time, "view.snapshot_blend_time")?;
        require_positive(self.network.connect_timeout, "network.connect_timeout")?;
        require_positive(self.network.retry_interval, "network.retry_interval")?;
        require_positive(self.network.silence_timeout, "network.silence_timeout")?;
        require(
            self.network.intent_repeats < MAX_INTENTS_PER_PACKET,
            "network.intent_repeats",
            "must be at most 7",
        )
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::{DataError, parse_record};

    use super::*;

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

    #[test]
    fn a_packet_cannot_be_asked_to_repeat_more_than_it_carries() {
        assert_eq!(MAX_INTENTS_PER_PACKET, 8, "update the message and the file");
        let text = BUILT_IN_SETTINGS.replace("intent_repeats: 2", "intent_repeats: 8");
        assert!(matches!(
            parse_record::<ClientSettings>(&text),
            Err(DataError::OutOfRange {
                field: "network.intent_repeats",
                ..
            })
        ));
    }
}
