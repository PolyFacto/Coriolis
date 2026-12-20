//! Server settings read from a data file.

use std::time::Duration;

use coriolis_core::data::{
    DataError, InvalidValue, Record, WatchedRecord, load_record, parse_record, require,
    require_not_negative, require_positive, watch_with_built_in,
};
use coriolis_net::MAX_PLAYERS;
use coriolis_samples::SampleScene;
use coriolis_sim::clock::ClockSetting;
use serde::Deserialize;
use thiserror::Error;

/// The server settings, relative to the directory a server is started in.
pub const SETTINGS_FILE: &str = "data/server.ron";

/// The server settings as they were when the program was built, used when
/// the file cannot be.
pub const BUILT_IN_SETTINGS: &str = include_str!("../../../data/server.ron");

/// The movement values, relative to the directory a server is started in.
pub const MOVEMENT_FILE: &str = "data/movement.ron";

/// The movement values as they were when the program was built, used when
/// the file cannot be.
pub const BUILT_IN_MOVEMENT: &str = include_str!("../../../data/movement.ron");

/// The shooting values, relative to the directory a server is started in.
pub const SHOOTING_FILE: &str = "data/shooting.ron";

/// The shooting values as they were when the program was built, used when
/// the file cannot be.
pub const BUILT_IN_SHOOTING: &str = include_str!("../../../data/shooting.ron");

/// The list of surface types, relative to the directory a program is
/// started in.
pub const SURFACE_TYPES_FILE: &str = "data/surface_types.ron";

/// The list of surface types as it was when the program was built, used
/// when the file cannot be.
pub const BUILT_IN_SURFACE_TYPES: &str = include_str!("../../../data/surface_types.ron");

/// What may be left out of the picture when it looks small and far,
/// relative to the directory a program is started in.
pub const VISIBILITY_FILE: &str = "data/visibility.ron";

/// What may be left out of the picture as it was when the program was
/// built, used when the file cannot be.
pub const BUILT_IN_VISIBILITY: &str = include_str!("../../../data/visibility.ron");

/// The values of exposure and bloom, relative to the directory a program is
/// started in.
pub const LIGHTING_FILE: &str = "data/lighting.ron";

/// The values of exposure and bloom as they were when the program was
/// built, used when the file cannot be.
pub const BUILT_IN_LIGHTING: &str = include_str!("../../../data/lighting.ron");

/// The copy of a data file built into the program is unusable.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("the built-in copy of {file} is unusable: {error}")]
pub struct BuiltInDataError {
    /// The data file.
    pub file: &'static str,
    /// What is wrong with its built-in copy.
    pub error: DataError,
}

/// Reads values from their data file and keeps in step with it. The values
/// of `built_in`, the text of the file as it was when the program was
/// built, are used for as long as the file cannot be.
///
/// # Errors
///
/// Fails when the built-in values themselves are unusable.
pub fn watch_data_file<T: Record>(
    file: &'static str,
    built_in: &str,
) -> Result<WatchedRecord<T>, BuiltInDataError> {
    watch_with_built_in(file, built_in).map_err(|error| BuiltInDataError { file, error })
}

/// Reads values from their data file, once. The values of `built_in` are
/// used when the file cannot be, and what is wrong with it is logged.
///
/// # Errors
///
/// Fails when the built-in values themselves are unusable.
pub fn read_data_file<T: Record>(
    file: &'static str,
    built_in: &str,
) -> Result<T, BuiltInDataError> {
    load_record(file.as_ref()).or_else(|error| {
        tracing::warn!("{file} is not in use, built-in values are: {error}");
        parse_record(built_in).map_err(|error| BuiltInDataError { file, error })
    })
}

/// Longest lag compensation a server may be set to, in seconds: each
/// character's past is remembered for that long.
const MAX_REWIND_CEILING: f32 = 1.0;

/// What a server lets its owner set.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerSettings {
    /// Name of the sample scene to simulate.
    pub scene: String,
    /// UDP port the dedicated server listens on.
    pub port: u16,
    /// Most players at once.
    pub max_players: usize,
    /// Seconds a client may stay silent before it is removed.
    pub silence_timeout: f32,
    /// Most intents kept waiting for each player.
    pub intent_queue_length: usize,
    /// Number of simulation steps for which held keys keep acting when
    /// nothing arrives from a player.
    pub intent_repeat_limit: u32,
    /// Whether development requests, such as returning to a start point,
    /// are accepted.
    pub allow_development_requests: bool,
    /// Seconds between two summary lines in the console.
    pub summary_interval: f32,
    /// Farthest back in time a shot is judged, in seconds: the ceiling of
    /// lag compensation.
    pub max_rewind: f32,
    /// Longest delay, in seconds, a client is believed to draw the other
    /// characters with. It bounds what a client can claim to have seen.
    pub max_display_delay: f32,
    /// Seconds by which what a client claims to have seen may be older
    /// than its ping, its waiting intents and that delay explain.
    pub rewind_tolerance: f32,
    /// What the world's clock is set to when the server starts. A server on
    /// a sample scene follows this block when the file is saved again; see
    /// [`ClockFile`].
    pub clock: ClockSetting,
}

/// The `clock` block of the server settings alone, read again whenever the
/// file is saved so that the clock of a sample scene can be set while its
/// server runs. The other settings of the file are read once, at start.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct ClockFile {
    /// What the world's clock is set to.
    pub clock: ClockSetting,
}

impl Record for ClockFile {
    fn validate(&self) -> Result<(), InvalidValue> {
        self.clock.validate()
    }
}

impl ServerSettings {
    /// Reads the settings from their file, once. The built-in settings are
    /// used when the file cannot be, and what is wrong with it is logged.
    ///
    /// # Errors
    ///
    /// Fails when the built-in settings themselves are unusable.
    pub fn read() -> Result<Self, BuiltInDataError> {
        read_data_file(SETTINGS_FILE, BUILT_IN_SETTINGS)
    }

    /// How long a client may stay silent before it is removed.
    #[must_use]
    pub fn silence_timeout(&self) -> Duration {
        Duration::from_secs_f32(self.silence_timeout)
    }

    /// Time between two summary lines in the console.
    #[must_use]
    pub fn summary_interval(&self) -> Duration {
        Duration::from_secs_f32(self.summary_interval)
    }
}

impl Record for ServerSettings {
    fn validate(&self) -> Result<(), InvalidValue> {
        require(
            SampleScene::from_name(&self.scene).is_some(),
            "scene",
            &format!("be {}", SampleScene::names()),
        )?;
        require(
            (1..=MAX_PLAYERS).contains(&self.max_players),
            "max_players",
            "be between 1 and 16",
        )?;
        require_positive(self.silence_timeout, "silence_timeout")?;
        require(
            self.intent_queue_length >= 1,
            "intent_queue_length",
            "be at least 1",
        )?;
        require_positive(self.summary_interval, "summary_interval")?;
        require(
            (0.0..=MAX_REWIND_CEILING).contains(&self.max_rewind),
            "max_rewind",
            "be between 0 and 1 second",
        )?;
        require_not_negative(self.max_display_delay, "max_display_delay")?;
        require_not_negative(self.rewind_tolerance, "rewind_tolerance")?;
        self.clock.validate()
    }
}

#[cfg(test)]
mod tests {
    use coriolis_sim::{LightingTuning, MovementTuning, ShootingTuning, VisibilityTuning};

    use super::*;

    #[test]
    fn the_shipped_files_are_valid() {
        assert!(parse_record::<ServerSettings>(BUILT_IN_SETTINGS).is_ok());
        assert!(parse_record::<MovementTuning>(BUILT_IN_MOVEMENT).is_ok());
        assert!(parse_record::<ShootingTuning>(BUILT_IN_SHOOTING).is_ok());
        assert!(parse_record::<VisibilityTuning>(BUILT_IN_VISIBILITY).is_ok());
        assert!(parse_record::<LightingTuning>(BUILT_IN_LIGHTING).is_ok());
        assert!(parse_record::<ClockFile>(BUILT_IN_SETTINGS).is_ok());
    }

    #[test]
    fn a_clock_out_of_range_is_refused_with_the_name_of_its_field() {
        let shipped: ServerSettings = parse_record(BUILT_IN_SETTINGS).unwrap();
        let hour = format!("hour: {:?},", shipped.clock.hour);
        assert!(BUILT_IN_SETTINGS.contains(&hour), "{hour}");
        for (from, to, field) in [
            (hour.as_str(), "hour: 24.5,", "clock.hour"),
            ("speed: 12.0", "speed: -1.0", "clock.speed"),
            ("month: 12", "month: 13", "clock.date"),
        ] {
            let text = BUILT_IN_SETTINGS.replace(from, to);
            assert_ne!(text, BUILT_IN_SETTINGS, "{from}");
            for outcome in [
                parse_record::<ServerSettings>(&text).map(|_| ()),
                parse_record::<ClockFile>(&text).map(|_| ()),
            ] {
                assert!(
                    matches!(&outcome, Err(DataError::OutOfRange { field: found, .. }) if *found == field),
                    "{to}: {outcome:?}"
                );
            }
        }
    }

    #[test]
    fn the_clock_block_alone_is_read_from_the_whole_settings_file() {
        let settings: ServerSettings = parse_record(BUILT_IN_SETTINGS).unwrap();
        let file: ClockFile = parse_record(BUILT_IN_SETTINGS).unwrap();
        assert_eq!(file.clock, settings.clock);
    }

    #[test]
    fn the_player_limit_is_what_the_protocol_can_carry() {
        assert_eq!(MAX_PLAYERS, 16, "update the message of max_players");
        for (players, is_valid) in [("0", false), ("1", true), ("16", true), ("17", false)] {
            let text =
                BUILT_IN_SETTINGS.replace("max_players: 16", &format!("max_players: {players}"));
            let outcome = parse_record::<ServerSettings>(&text);
            assert_eq!(outcome.is_ok(), is_valid, "{players}");
            if !is_valid {
                assert!(matches!(
                    outcome,
                    Err(DataError::OutOfRange {
                        field: "max_players",
                        ..
                    })
                ));
            }
        }
    }

    #[test]
    fn the_scene_is_one_of_the_sample_scenes_and_the_test_ground_unless_changed() {
        let shipped: ServerSettings = parse_record(BUILT_IN_SETTINGS).unwrap();
        assert_eq!(shipped.scene, SampleScene::TestGround.name());
        for scene in SampleScene::ALL {
            let text = BUILT_IN_SETTINGS.replace(
                "scene: \"test_ground\"",
                &format!("scene: \"{}\"", scene.name()),
            );
            let settings: ServerSettings = parse_record(&text).unwrap();
            assert_eq!(settings.scene, scene.name());
        }
        let text = BUILT_IN_SETTINGS.replace("scene: \"test_ground\"", "scene: \"nowhere\"");
        assert!(matches!(
            parse_record::<ServerSettings>(&text),
            Err(DataError::OutOfRange { field: "scene", .. })
        ));
    }

    #[test]
    fn a_server_that_would_drop_everyone_at_once_is_refused() {
        let text = BUILT_IN_SETTINGS.replace("silence_timeout: 5.0", "silence_timeout: 0.0");
        assert!(parse_record::<ServerSettings>(&text).is_err());
        let text = BUILT_IN_SETTINGS.replace("intent_queue_length: 16", "intent_queue_length: 0");
        assert!(parse_record::<ServerSettings>(&text).is_err());
    }

    #[test]
    fn lag_compensation_can_be_switched_off_but_not_set_beyond_what_is_remembered() {
        for (value, is_valid) in [
            ("0.0", true),
            ("1.0", true),
            ("1.5", false),
            ("-0.1", false),
        ] {
            let text =
                BUILT_IN_SETTINGS.replace("max_rewind: 0.2", &format!("max_rewind: {value}"));
            assert_ne!(text, BUILT_IN_SETTINGS);
            assert_eq!(
                parse_record::<ServerSettings>(&text).is_ok(),
                is_valid,
                "{value}"
            );
        }
        let text = BUILT_IN_SETTINGS.replace("rewind_tolerance: 0.05", "rewind_tolerance: -1.0");
        assert!(parse_record::<ServerSettings>(&text).is_err());
    }
}
