//! Client settings read from a data file: mouse, free camera, view, other
//! players, how shots are shown, network, the bad-connection simulator, the
//! content folder and how the scene is drawn.

use std::time::Duration;

use coriolis_core::data::{InvalidValue, Record, require, require_not_negative, require_positive};
use coriolis_core::math::Vec3;
use coriolis_net::{ConnectionSettings, LinkConditions, MAX_INTENTS_PER_PACKET, Version};
use coriolis_render::ShadowResolutions;
use serde::Deserialize;

use crate::shots::MarkKind;
use crate::smoothing::Glide;

/// The client settings, relative to the directory the client is started in.
pub(crate) const SETTINGS_FILE: &str = "data/client.ron";

/// The client settings as they were when the client was built, used when
/// the file cannot be.
pub(crate) const BUILT_IN_SETTINGS: &str = include_str!("../../../data/client.ron");

/// Most the client may be asked to change its pace by: beyond that the
/// character would visibly speed up and slow down.
const MAX_PACE_RANGE: f32 = 0.2;

/// Longest a cross-fade between two levels of detail may last, in seconds:
/// beyond it the grain of the fade would stay on objects as one walks.
const MAX_FADE_TIME: f32 = 2.0;

/// Fewest texels along a side of a shadow map: below, even a building's
/// shadow would blur away.
const MIN_SHADOW_RESOLUTION: u32 = 512;

/// Most texels along a side of a shadow map: a far cascade of this size
/// takes 256 MiB of video memory.
const MAX_SHADOW_RESOLUTION: u32 = 8192;

/// Fewest texels along a side of the shadow map of a spot, or of a face of
/// that of a point light: below, a lamp's shadows would be mere blots.
const MIN_LIGHT_SHADOW_RESOLUTION: u32 = 128;

/// Most texels along a side of the shadow map of a light: the map of a
/// point light of this size takes 384 MiB of video memory.
const MAX_LIGHT_SHADOW_RESOLUTION: u32 = 4096;

/// What the client lets the owner tune that is not part of the simulation.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClientSettings {
    /// View rotation per unit of mouse movement, in radians.
    pub(crate) mouse_sensitivity: f32,
    /// Minutes the world's hour is asked to move for each notch of the
    /// mouse wheel turned while the key that scrolls the clock is held.
    pub(crate) clock_scroll_minutes: f32,
    /// How the free camera flies.
    pub(crate) free_camera: FreeCameraSettings,
    /// How the first-person view follows the character.
    pub(crate) view: ViewSettings,
    /// How the other players are drawn.
    pub(crate) other_players: OtherPlayersSettings,
    /// How shots are shown.
    pub(crate) shooting: ShotDisplaySettings,
    /// How the client talks to its server.
    pub(crate) network: NetworkSettings,
    /// The bad-connection simulator.
    pub(crate) simulator: SimulatorSettings,
    /// How the content folder is followed.
    pub(crate) content: ContentSettings,
    /// How the scene is drawn.
    pub(crate) rendering: RenderingSettings,
}

/// How the scene is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RenderingSettings {
    /// How many pixels a level of detail may differ from the full model on
    /// screen before a more detailed one is drawn.
    pub(crate) level_error_pixels: f32,
    /// How long an object cross-fades between two levels of detail, in
    /// seconds; 0 changes level at once.
    pub(crate) fade_time: f32,
    /// Texels per metre the texture density view shows in green.
    pub(crate) texel_density_target: f32,
    /// Texels along each side of the shadow map of each fine cascade of
    /// the sun and the moon.
    pub(crate) shadow_resolution: u32,
    /// Texels along each side of the shadow map of the far cascade.
    pub(crate) far_shadow_resolution: u32,
    /// Texels along each side of the shadow map of each spot light.
    pub(crate) spot_shadow_resolution: u32,
    /// Texels along each side of each of the six faces of the shadow map
    /// of each point light.
    pub(crate) point_shadow_resolution: u32,
}

impl RenderingSettings {
    /// The resolutions of the shadow maps, as the renderer takes them.
    pub(crate) fn shadow_resolutions(&self) -> ShadowResolutions {
        ShadowResolutions {
            cascades: self.shadow_resolution,
            far: self.far_shadow_resolution,
            spot: self.spot_shadow_resolution,
            point: self.point_shadow_resolution,
        }
    }
}

/// How the content folder is followed while the client runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ContentSettings {
    /// Whether models, textures and placed objects are read again by
    /// themselves when their files change.
    pub(crate) auto_reimport: bool,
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

/// How the local character is drawn from what is predicted of it.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ViewSettings {
    /// Time, in seconds, the view takes to catch up with about two thirds
    /// of a stair step.
    pub(crate) step_smoothing_time: f32,
    /// Time, in seconds, the picture takes to glide to the right place
    /// after a correction.
    pub(crate) correction_time: f32,
    /// Distance, in metres, beyond which a correction of the local
    /// character is shown at once.
    pub(crate) correction_snap_distance: f32,
}

impl ViewSettings {
    /// How the picture of the local character absorbs a correction.
    pub(crate) fn glide(&self) -> Glide {
        Glide {
            time: self.correction_time,
            snap_distance: self.correction_snap_distance,
        }
    }
}

/// How the other players are drawn from what the server says of them.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OtherPlayersSettings {
    /// How far in the past they are drawn on a regular connection, in
    /// seconds.
    pub(crate) display_delay: f32,
    /// How far in the past they are drawn at most, in seconds.
    pub(crate) max_display_delay: f32,
    /// Time, in seconds, a player carries on along its movement when
    /// nothing arrives about it.
    pub(crate) extrapolation_limit: f32,
    /// Distance, in metres, beyond which a player that turns out to be
    /// elsewhere is moved there at once.
    pub(crate) teleport_distance: f32,
}

/// How shots are shown: the rounds in flight, where they end and what
/// they hit.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShotDisplaySettings {
    /// Length of the line that shows a round in flight, in metres.
    pub(crate) tracer_length: f32,
    /// Half the size of the cross left where a round ended, in metres.
    pub(crate) impact_mark_size: f32,
    /// Time, in seconds, that cross stays.
    pub(crate) impact_mark_time: f32,
    /// The colour of that cross, for each thing a round does to what it
    /// meets.
    pub(crate) mark_colours: MarkColours,
    /// Time, in seconds, the whole path of a round stays drawn after the
    /// round ended. Zero draws no path.
    pub(crate) trajectory_time: f32,
    /// Radius of the dot in the middle of the screen, in points.
    pub(crate) dot_radius: f32,
    /// Time, in seconds, the mark that tells of a hit stays around the dot.
    pub(crate) hit_mark_time: f32,
    /// Time, in seconds, the line that tells who was sent back to a start
    /// point stays on screen.
    pub(crate) notice_time: f32,
    /// When the impact of one of the user's own rounds on a character is
    /// shown.
    pub(crate) character_impacts: ImpactTiming,
    /// Time, in seconds, the drawings of what the server judged stay: the
    /// path of the user's rounds as the server flew them, and the targets
    /// where it judged them.
    pub(crate) server_view_time: f32,
}

/// A colour as its file writes it: red, green and blue, from 0 to 1.
type Colour = (f32, f32, f32);

/// The colour of the cross a round leaves, for each thing it does to
/// what it meets.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MarkColours {
    /// Where it stopped on a character.
    pub(crate) character: Colour,
    /// Where it stopped on a surface nothing goes through.
    pub(crate) scenery: Colour,
    /// Where it went into matter it came out of.
    pub(crate) entry: Colour,
    /// Where it came out of matter.
    pub(crate) exit: Colour,
    /// Where it bounced.
    pub(crate) ricochet: Colour,
    /// Where it went into matter and stayed.
    pub(crate) stopped_in_matter: Colour,
}

impl MarkColours {
    /// Each colour with the name of its field.
    fn all(&self) -> [(Colour, &'static str); 6] {
        [
            (self.character, "shooting.mark_colours.character"),
            (self.scenery, "shooting.mark_colours.scenery"),
            (self.entry, "shooting.mark_colours.entry"),
            (self.exit, "shooting.mark_colours.exit"),
            (self.ricochet, "shooting.mark_colours.ricochet"),
            (
                self.stopped_in_matter,
                "shooting.mark_colours.stopped_in_matter",
            ),
        ]
    }

    /// The colour of the cross of a kind of mark.
    pub(crate) fn of(&self, kind: MarkKind) -> Vec3 {
        Vec3::from(match kind {
            MarkKind::Character => self.character,
            MarkKind::Scenery => self.scenery,
            MarkKind::Entry => self.entry,
            MarkKind::Exit => self.exit,
            MarkKind::Ricochet => self.ricochet,
            MarkKind::StoppedInMatter => self.stopped_in_matter,
        })
    }
}

/// When the impact of one of the user's own rounds on a character is
/// shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub(crate) enum ImpactTiming {
    /// As soon as the round reaches the character where it is drawn,
    /// without waiting for the server.
    AtOnce,
    /// Only once the server says that the hit counts.
    WhenConfirmed,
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
    /// Longest time, in seconds, the local character keeps moving ahead of
    /// what the server confirmed.
    pub(crate) prediction_limit: f32,
    /// Number of simulation steps of intents kept in reserve on the server
    /// at the worst moment of the last seconds.
    pub(crate) intent_margin: f32,
    /// Most the client speeds up or slows down its steps, as a share.
    pub(crate) pace_range: f32,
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

/// How bad the connection is while the simulator is on.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SimulatorSettings {
    /// Time added to the ping, in seconds.
    pub(crate) added_ping: f32,
    /// How irregular the delay of each packet is, either way, in seconds.
    pub(crate) irregularity: f32,
    /// Share of the packets lost in each direction, from 0 to 1.
    pub(crate) loss: f32,
}

impl SimulatorSettings {
    /// The connection the simulator imitates with these settings.
    pub(crate) fn conditions(&self) -> LinkConditions {
        LinkConditions {
            added_ping: Duration::from_secs_f32(self.added_ping),
            irregularity: Duration::from_secs_f32(self.irregularity),
            loss: self.loss,
        }
    }
}

impl RenderingSettings {
    /// Checks that each shadow map is a power of two within its range.
    ///
    /// # Errors
    ///
    /// Names the first resolution that is not.
    fn validate_shadow_resolutions(&self) -> Result<(), InvalidValue> {
        let sun = (MIN_SHADOW_RESOLUTION, MAX_SHADOW_RESOLUTION);
        let lights = (MIN_LIGHT_SHADOW_RESOLUTION, MAX_LIGHT_SHADOW_RESOLUTION);
        for (resolution, field, (min, max)) in [
            (self.shadow_resolution, "rendering.shadow_resolution", sun),
            (
                self.far_shadow_resolution,
                "rendering.far_shadow_resolution",
                sun,
            ),
            (
                self.spot_shadow_resolution,
                "rendering.spot_shadow_resolution",
                lights,
            ),
            (
                self.point_shadow_resolution,
                "rendering.point_shadow_resolution",
                lights,
            ),
        ] {
            require(
                resolution.is_power_of_two() && (min..=max).contains(&resolution),
                field,
                &format!("be a power of two from {min} to {max} texels"),
            )?;
        }
        Ok(())
    }
}

impl Record for ClientSettings {
    fn validate(&self) -> Result<(), InvalidValue> {
        require_positive(self.mouse_sensitivity, "mouse_sensitivity")?;
        require_positive(self.clock_scroll_minutes, "clock_scroll_minutes")?;
        require_positive(
            self.rendering.level_error_pixels,
            "rendering.level_error_pixels",
        )?;
        require(
            (0.0..=MAX_FADE_TIME).contains(&self.rendering.fade_time),
            "rendering.fade_time",
            &format!("be between 0, no fade, and {MAX_FADE_TIME} seconds"),
        )?;
        require_positive(
            self.rendering.texel_density_target,
            "rendering.texel_density_target",
        )?;
        self.rendering.validate_shadow_resolutions()?;
        require_positive(self.free_camera.speed, "free_camera.speed")?;
        require_positive(
            self.free_camera.fast_speed_factor,
            "free_camera.fast_speed_factor",
        )?;
        require_positive(self.view.step_smoothing_time, "view.step_smoothing_time")?;
        require_positive(self.view.correction_time, "view.correction_time")?;
        require_positive(
            self.view.correction_snap_distance,
            "view.correction_snap_distance",
        )?;

        let others = &self.other_players;
        require_positive(others.display_delay, "other_players.display_delay")?;
        require(
            others.max_display_delay.is_finite()
                && others.max_display_delay >= others.display_delay,
            "other_players.max_display_delay",
            "be at least other_players.display_delay",
        )?;
        require_not_negative(
            others.extrapolation_limit,
            "other_players.extrapolation_limit",
        )?;
        require_positive(others.teleport_distance, "other_players.teleport_distance")?;

        let shooting = &self.shooting;
        require_positive(shooting.tracer_length, "shooting.tracer_length")?;
        require_positive(shooting.impact_mark_size, "shooting.impact_mark_size")?;
        require_not_negative(shooting.impact_mark_time, "shooting.impact_mark_time")?;
        for ((red, green, blue), field) in shooting.mark_colours.all() {
            require(
                [red, green, blue]
                    .iter()
                    .all(|value| (0.0..=1.0).contains(value)),
                field,
                "be three numbers between 0 and 1",
            )?;
        }
        require_not_negative(shooting.trajectory_time, "shooting.trajectory_time")?;
        require_positive(shooting.dot_radius, "shooting.dot_radius")?;
        require_not_negative(shooting.hit_mark_time, "shooting.hit_mark_time")?;
        require_not_negative(shooting.notice_time, "shooting.notice_time")?;
        require_not_negative(shooting.server_view_time, "shooting.server_view_time")?;

        let network = &self.network;
        require_positive(network.connect_timeout, "network.connect_timeout")?;
        require_positive(network.retry_interval, "network.retry_interval")?;
        require_positive(network.silence_timeout, "network.silence_timeout")?;
        require(
            network.intent_repeats < MAX_INTENTS_PER_PACKET,
            "network.intent_repeats",
            "be at most 7",
        )?;
        require_positive(network.prediction_limit, "network.prediction_limit")?;
        require_not_negative(network.intent_margin, "network.intent_margin")?;
        require(
            (0.0..=MAX_PACE_RANGE).contains(&network.pace_range),
            "network.pace_range",
            "be between 0 and 0.2",
        )?;

        require_not_negative(self.simulator.added_ping, "simulator.added_ping")?;
        require_not_negative(self.simulator.irregularity, "simulator.irregularity")?;
        require(
            (0.0..=1.0).contains(&self.simulator.loss),
            "simulator.loss",
            "be between 0 and 1",
        )
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::{DataError, parse_record};

    use super::*;

    fn refused_field(text: &str) -> Option<&'static str> {
        match parse_record::<ClientSettings>(text) {
            Err(DataError::OutOfRange { field, .. }) => Some(field),
            _ => None,
        }
    }

    #[test]
    fn the_shipped_settings_are_valid() {
        assert!(parse_record::<ClientSettings>(BUILT_IN_SETTINGS).is_ok());
    }

    #[test]
    fn a_camera_that_cannot_fly_is_refused() {
        let text = BUILT_IN_SETTINGS.replace("speed: 5.0", "speed: 0.0");
        assert_eq!(refused_field(&text), Some("free_camera.speed"));
    }

    #[test]
    fn a_packet_cannot_be_asked_to_repeat_more_than_it_carries() {
        assert_eq!(MAX_INTENTS_PER_PACKET, 8, "update the message and the file");
        let text = BUILT_IN_SETTINGS.replace("intent_repeats: 4", "intent_repeats: 8");
        assert_eq!(refused_field(&text), Some("network.intent_repeats"));
    }

    #[test]
    fn the_longest_display_delay_cannot_be_shorter_than_the_usual_one() {
        let text = BUILT_IN_SETTINGS.replace("max_display_delay: 0.15", "max_display_delay: 0.01");
        assert_eq!(
            refused_field(&text),
            Some("other_players.max_display_delay")
        );
    }

    #[test]
    fn a_tracer_with_no_length_is_refused() {
        let text = BUILT_IN_SETTINGS.replace("tracer_length: 12.0", "tracer_length: 0.0");
        assert_eq!(refused_field(&text), Some("shooting.tracer_length"));
        let text = BUILT_IN_SETTINGS.replace("hit_mark_time: 0.25", "hit_mark_time: -1.0");
        assert_eq!(refused_field(&text), Some("shooting.hit_mark_time"));
        let text =
            BUILT_IN_SETTINGS.replace("ricochet: (1.0, 0.9, 0.1)", "ricochet: (1.0, 9.0, 0.1)");
        assert_eq!(refused_field(&text), Some("shooting.mark_colours.ricochet"));
    }

    #[test]
    fn a_fade_lasts_no_time_or_a_reasonable_one() {
        for (time, is_valid) in [
            ("0.0", true),
            ("2.0", true),
            ("-0.1", false),
            ("3.0", false),
        ] {
            let text = BUILT_IN_SETTINGS.replace("fade_time: 0.25", &format!("fade_time: {time}"));
            let expected = (!is_valid).then_some("rendering.fade_time");
            assert_eq!(refused_field(&text), expected, "{time}");
        }
    }

    #[test]
    fn a_shadow_map_is_a_power_of_two_of_a_reasonable_size() {
        let shipped: ClientSettings = parse_record(BUILT_IN_SETTINGS).unwrap();
        let resolutions = shipped.rendering.shadow_resolutions();
        let sun = [
            (1024, true),
            (8192, true),
            (1000, false),
            (256, false),
            (16_384, false),
        ];
        let lights = [
            (128, true),
            (4096, true),
            (1000, false),
            (64, false),
            (8192, false),
        ];
        for (field, shipped_value, values) in [
            ("shadow_resolution", resolutions.cascades, sun),
            ("far_shadow_resolution", resolutions.far, sun),
            ("spot_shadow_resolution", resolutions.spot, lights),
            ("point_shadow_resolution", resolutions.point, lights),
        ] {
            let line = |value: u32| format!("\n        {field}: {value},");
            assert!(BUILT_IN_SETTINGS.contains(&line(shipped_value)), "{field}");
            for (value, is_valid) in values {
                let text = BUILT_IN_SETTINGS.replace(&line(shipped_value), &line(value));
                let expected = format!("rendering.{field}");
                assert_eq!(
                    refused_field(&text),
                    (!is_valid).then_some(expected.as_str()),
                    "{field}: {value}"
                );
            }
        }
    }

    #[test]
    fn a_simulator_cannot_lose_more_than_everything() {
        let text = BUILT_IN_SETTINGS.replace("loss: 0.02", "loss: 1.5");
        assert_eq!(refused_field(&text), Some("simulator.loss"));
        let text = BUILT_IN_SETTINGS.replace("added_ping: 0.15", "added_ping: -0.1");
        assert_eq!(refused_field(&text), Some("simulator.added_ping"));
    }

    #[test]
    fn the_simulator_imitates_the_connection_of_its_settings() {
        let settings: ClientSettings = parse_record(BUILT_IN_SETTINGS).unwrap();
        let conditions = settings.simulator.conditions();
        assert!((conditions.added_ping.as_secs_f32() - 0.15).abs() < f32::EPSILON);
        assert!((conditions.irregularity.as_secs_f32() - 0.02).abs() < f32::EPSILON);
        assert!((conditions.loss - 0.02).abs() < f32::EPSILON);
    }
}
