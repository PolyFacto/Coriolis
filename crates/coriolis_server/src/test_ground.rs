//! The rules of the engine's sample scenes: every character has a life that
//! hits take from, goes back to where it starts when it runs out, targets
//! walk to and fro across the firing lane of the test ground, and the street
//! lamps of the district are lit while the sun is below the horizon.
//!
//! They show what the engine offers a game and let shooting be judged; they
//! are not the rules of any game.

use std::collections::HashMap;

use coriolis_core::data::{InvalidValue, Record, WatchedRecord, require_positive};
use coriolis_core::math::{StartPoint, Vec3, ViewAngles};
use coriolis_net::CharacterId;
use coriolis_samples::{STREET_LAMP_SWITCH, TargetPace, TargetTrack, street_lamps_lit};
use coriolis_sim::LightSwitch;
use coriolis_sim::astronomy::sky_bodies;
use coriolis_sim::character::MovementIntent;
use serde::Deserialize;

use crate::rules::{HitEvent, RaidControl, Rules};
use crate::server::TuningError;

/// The rules of the test ground, relative to the directory a server is
/// started in.
pub const TEST_GROUND_FILE: &str = "data/test_ground.ron";

/// The rules of the test ground as they were when the program was built,
/// used when the file cannot be.
pub const BUILT_IN_TEST_GROUND: &str = include_str!("../../../data/test_ground.ron");

/// First byte of the notice that says a character lost its whole life.
const KILL_NOTICE: u8 = 1;

/// The values of `data/test_ground.ron`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestGroundTuning {
    /// Life of every character.
    pub life: f32,
    /// Speed, in metres per second, under which a moving target counts as
    /// blocked.
    pub blocked_speed: f32,
    /// Seconds a moving target stays blocked before it turns around.
    pub blocked_patience: f32,
}

impl Record for TestGroundTuning {
    fn validate(&self) -> Result<(), InvalidValue> {
        require_positive(self.life, "life")?;
        require_positive(self.blocked_speed, "blocked_speed")?;
        require_positive(self.blocked_patience, "blocked_patience")
    }
}

/// What the test ground tells a client about its own character with each
/// snapshot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TestGroundStatus {
    /// Life left.
    pub life: f32,
}

impl TestGroundStatus {
    /// The bytes that carry the status.
    #[must_use]
    pub fn encode(self) -> Vec<u8> {
        self.life.to_le_bytes().to_vec()
    }

    /// Reads a status; nothing when the bytes are not one.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let life = f32::from_le_bytes(bytes.try_into().ok()?);
        life.is_finite().then_some(Self { life })
    }
}

/// What the test ground announces to every client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestGroundNotice {
    /// A character lost its whole life and went back to where it starts.
    Kill {
        /// Whose shot took the last of it.
        killer: CharacterId,
        /// Who lost it.
        victim: CharacterId,
    },
}

impl TestGroundNotice {
    /// The bytes that carry the notice.
    #[must_use]
    pub fn encode(self) -> Vec<u8> {
        match self {
            Self::Kill { killer, victim } => vec![KILL_NOTICE, killer.0, victim.0],
        }
    }

    /// Reads a notice; nothing when the bytes are not one.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        match *bytes {
            [KILL_NOTICE, killer, victim] => Some(Self::Kill {
                killer: CharacterId(killer),
                victim: CharacterId(victim),
            }),
            _ => None,
        }
    }
}

/// The angles that look along a horizontal direction.
fn looking_along(direction: Vec3) -> ViewAngles {
    ViewAngles::new((-direction.x).atan2(direction.y), 0.0)
}

/// A target of the firing lane.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Target {
    character: CharacterId,
    track: TargetTrack,
    /// Whether it walks towards the far end of its track or back.
    heads_to_far_end: bool,
    /// Seconds it has been going slower than a blocked target.
    blocked_seconds: f32,
}

impl Target {
    /// Where the target starts, looking along its track.
    fn start(track: TargetTrack) -> StartPoint {
        StartPoint {
            position: track.from,
            angles: looking_along(track.to - track.from),
        }
    }

    /// Where it walks from and to at the moment.
    fn leg(&self) -> (Vec3, Vec3) {
        if self.heads_to_far_end {
            (self.track.from, self.track.to)
        } else {
            (self.track.to, self.track.from)
        }
    }

    fn turn_around(&mut self) {
        self.heads_to_far_end = !self.heads_to_far_end;
        self.blocked_seconds = 0.0;
    }

    /// What the target asks for during the next step: nothing when it
    /// stands still, else to go on along its track, turning around at each
    /// end and when something blocks it.
    fn drive(
        &mut self,
        tuning: &TestGroundTuning,
        raid: &RaidControl<'_>,
    ) -> Option<MovementIntent> {
        let sprint = match self.track.pace {
            TargetPace::Still => return None,
            TargetPace::Walking => false,
            TargetPace::Sprinting => true,
        };
        let state = raid.character(self.character)?;
        let (from, to) = self.leg();
        let along = (to - from).normalize_or_zero();
        let is_blocked = state.velocity.truncate().length() < tuning.blocked_speed;
        self.blocked_seconds = if is_blocked {
            self.blocked_seconds + raid.step_seconds()
        } else {
            0.0
        };
        let has_arrived = (to - state.position).dot(along) <= 0.0;
        if has_arrived || self.blocked_seconds >= tuning.blocked_patience {
            self.turn_around();
        }
        let (from, to) = self.leg();
        Some(MovementIntent {
            forward: 1.0,
            sprint,
            view: looking_along(to - from),
            ..MovementIntent::default()
        })
    }
}

/// The rules of the test ground, which also light the street lamps of the
/// district.
pub struct TestGroundRules {
    tuning: WatchedRecord<TestGroundTuning>,
    /// Where the targets of the firing lane walk.
    tracks: Vec<TargetTrack>,
    /// The targets, once they are in the raid.
    targets: Option<Vec<Target>>,
    /// Life left of every character that was hit or is a player's.
    lives: HashMap<CharacterId, f32>,
}

impl TestGroundRules {
    /// Rules with the values of `tuning`, kept in step with their file,
    /// and one target for each of `tracks`.
    #[must_use]
    pub fn new(tuning: WatchedRecord<TestGroundTuning>, tracks: Vec<TargetTrack>) -> Self {
        Self {
            tuning,
            tracks,
            targets: None,
            lives: HashMap::new(),
        }
    }

    /// Puts a character whose life ran out back where it starts.
    fn send_back(&mut self, character: CharacterId, raid: &mut RaidControl<'_>) {
        let target = self
            .targets
            .iter_mut()
            .flatten()
            .find(|target| target.character == character);
        match target {
            Some(target) => {
                target.heads_to_far_end = true;
                target.blocked_seconds = 0.0;
                raid.place_at(character, Target::start(target.track));
            }
            None => raid.place_at_start(character),
        }
    }
}

impl Rules for TestGroundRules {
    fn player_joined(&mut self, player: CharacterId, _raid: &mut RaidControl<'_>) {
        self.lives.insert(player, self.tuning.value().life);
    }

    fn player_left(&mut self, player: CharacterId, _raid: &mut RaidControl<'_>) {
        self.lives.remove(&player);
    }

    fn drive_characters(&mut self, raid: &mut RaidControl<'_>) {
        if self.tuning.poll() {
            tracing::info!(
                "test ground rules reloaded from {}",
                self.tuning.path().display()
            );
        }
        let tracks = &self.tracks;
        let targets = self.targets.get_or_insert_with(|| {
            tracks
                .iter()
                .filter_map(|track| {
                    Some(Target {
                        character: raid.add_character(Target::start(*track))?,
                        track: *track,
                        heads_to_far_end: true,
                        blocked_seconds: 0.0,
                    })
                })
                .collect()
        });
        for target in targets {
            if let Some(intent) = target.drive(self.tuning.value(), raid) {
                raid.set_intent(target.character, intent);
            }
        }
    }

    fn judge(&mut self, hits: &[HitEvent], raid: &mut RaidControl<'_>) {
        let full_life = self.tuning.value().life;
        for HitEvent { shooter, hit, .. } in hits {
            let life = self.lives.entry(hit.target).or_insert(full_life);
            *life -= hit.damage;
            if *life > 0.0 {
                continue;
            }
            *life = full_life;
            raid.announce(
                TestGroundNotice::Kill {
                    killer: *shooter,
                    victim: hit.target,
                }
                .encode(),
            );
            self.send_back(hit.target, raid);
        }
    }

    fn switch_lights(&mut self, raid: &mut RaidControl<'_>) {
        let time = raid.world_time();
        let sky = sky_bodies(time.date, time.hour, raid.map_settings());
        let street_lamps = if street_lamps_lit(sky.direction_to_sun) {
            LightSwitch::ON
        } else {
            LightSwitch::OFF
        };
        if let Err(error) = raid.set_light_switch(STREET_LAMP_SWITCH, street_lamps) {
            tracing::error!(
                "the street lamps cannot be switched: {}",
                TuningError::from(error)
            );
        }
    }

    fn status(&self, player: CharacterId) -> Vec<u8> {
        let life = self
            .lives
            .get(&player)
            .copied()
            .unwrap_or(self.tuning.value().life);
        TestGroundStatus { life }.encode()
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::parse_record;

    use super::*;

    #[test]
    fn the_built_in_rules_are_usable() {
        assert!(parse_record::<TestGroundTuning>(BUILT_IN_TEST_GROUND).is_ok());
    }

    #[test]
    fn a_value_that_cannot_be_is_refused() {
        for (shipped, broken) in [
            ("life: 100.0", "life: 0.0"),
            ("blocked_speed: 0.5", "blocked_speed: -1.0"),
            ("blocked_patience: 0.75", "blocked_patience: 0.0"),
        ] {
            let text = BUILT_IN_TEST_GROUND.replace(shipped, broken);
            assert_ne!(text, BUILT_IN_TEST_GROUND);
            assert!(parse_record::<TestGroundTuning>(&text).is_err(), "{broken}");
        }
    }

    #[test]
    fn a_status_and_a_notice_survive_the_trip_and_junk_is_refused() {
        let status = TestGroundStatus { life: 65.0 };
        assert_eq!(TestGroundStatus::decode(&status.encode()), Some(status));
        assert_eq!(TestGroundStatus::decode(&[1, 2]), None);
        assert_eq!(TestGroundStatus::decode(&f32::NAN.to_le_bytes()), None);

        let notice = TestGroundNotice::Kill {
            killer: CharacterId(2),
            victim: CharacterId(17),
        };
        assert_eq!(TestGroundNotice::decode(&notice.encode()), Some(notice));
        assert_eq!(TestGroundNotice::decode(&[9, 2, 17]), None);
        assert_eq!(TestGroundNotice::decode(&[]), None);
    }

    #[test]
    fn looking_along_a_direction_gives_the_angles_that_face_it() {
        for direction in [Vec3::Y, Vec3::X, Vec3::NEG_X, Vec3::new(1.0, -1.0, 0.0)] {
            let forward = looking_along(direction).forward();
            assert!(
                forward.distance(direction.normalize()) < 1e-5,
                "{direction}"
            );
        }
    }
}
