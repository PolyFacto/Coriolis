//! A character as the server describes it, and how it is drawn from that.

use std::time::Instant;

use coriolis_core::math::{Vec3, ViewAngles, WORLD_UP};
use coriolis_net::PlayerSnapshot;
use coriolis_sim::MovementTuning;
use coriolis_sim::character::{CharacterState, Locomotion};

use crate::settings::ViewSettings;

/// What is drawn of a character.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Drawn {
    /// Lowest point of the character's volume.
    pub(crate) bottom: Vec3,
    /// Where the character sees from.
    pub(crate) eye: Vec3,
}

impl Drawn {
    fn lerp(self, towards: Self, amount: f32) -> Self {
        Self {
            bottom: self.bottom.lerp(towards.bottom, amount),
            eye: self.eye.lerp(towards.eye, amount),
        }
    }
}

/// What a replica needs to know to take a new state into account.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Update<'a> {
    /// The movement values of the server.
    pub(crate) tuning: &'a MovementTuning,
    /// Simulated time since the state the replica had, in seconds.
    pub(crate) seconds: f32,
    /// Whether the server put the character somewhere instead of moving it
    /// there: it is then drawn there at once.
    pub(crate) is_placed: bool,
    /// How characters are drawn.
    pub(crate) view: ViewSettings,
    /// When the state arrived.
    pub(crate) now: Instant,
}

/// A character whose states come from the server.
///
/// States arrive at the server's rate, never exactly on time. What is drawn
/// glides from where the character was last drawn to its newest state, over
/// a short time, so that it moves smoothly whatever the frame rate.
/// On stairs a character rises a whole step at once: its eye catches up
/// over a short time instead, so the view does not jolt.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Replica {
    state: CharacterState,
    view: ViewAngles,
    /// How far above its real place the eye is drawn, in metres; negative
    /// when it is drawn below.
    eye_lag: f32,
    /// What was drawn when the newest state arrived, and when that was.
    from: Drawn,
    since: Instant,
    /// What the newest state asks to draw.
    to: Drawn,
}

impl Replica {
    /// A character that just appeared.
    pub(crate) fn new(snapshot: &PlayerSnapshot, tuning: &MovementTuning, now: Instant) -> Self {
        let drawn = Drawn {
            bottom: snapshot.state.position,
            eye: snapshot.state.eye_position(tuning),
        };
        Self {
            state: snapshot.state,
            view: snapshot.view,
            eye_lag: 0.0,
            from: drawn,
            since: now,
            to: drawn,
        }
    }

    /// Takes a newer state of the character into account.
    pub(crate) fn update(&mut self, snapshot: &PlayerSnapshot, update: &Update<'_>) {
        if update.is_placed {
            *self = Self::new(snapshot, update.tuning, update.now);
            return;
        }
        let next = snapshot.state;
        let stays_on_the_ground = self.state.locomotion == Locomotion::Grounded
            && next.locomotion == Locomotion::Grounded;
        if stays_on_the_ground {
            self.eye_lag -= next.position.z - self.state.position.z;
        }
        // The eye never trails by more than the tallest step that is walked
        // over, so a long climb cannot leave it far behind.
        let most = update.tuning.ground.step_height;
        let kept = (-update.seconds / update.view.step_smoothing_time).exp();
        self.eye_lag = (self.eye_lag * kept).clamp(-most, most);

        self.from = self.drawn_at(update.now, update.view.snapshot_blend_time);
        self.since = update.now;
        self.to = Drawn {
            bottom: next.position,
            eye: next.eye_position(update.tuning) + WORLD_UP * self.eye_lag,
        };
        self.state = next;
        self.view = snapshot.view;
    }

    /// The character as the server last described it.
    pub(crate) fn state(&self) -> &CharacterState {
        &self.state
    }

    /// Direction the character looks in, as the server last gave it.
    pub(crate) fn view(&self) -> ViewAngles {
        self.view
    }

    /// What to draw of the character at `now`, when a drawn character takes
    /// `blend_time` seconds to reach its newest state.
    pub(crate) fn drawn_at(&self, now: Instant, blend_time: f32) -> Drawn {
        let elapsed = now.saturating_duration_since(self.since).as_secs_f32();
        self.from
            .lerp(self.to, (elapsed / blend_time).clamp(0.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use coriolis_core::data::parse_record;
    use coriolis_net::PlayerId;
    use coriolis_server::BUILT_IN_MOVEMENT;

    use super::*;

    const STEP: f32 = 1.0 / 60.0;
    const STAIR_HEIGHT: f32 = 0.2;
    const TOLERANCE: f32 = 0.01;
    const VIEW: ViewSettings = ViewSettings {
        step_smoothing_time: 0.08,
        snapshot_blend_time: 0.02,
    };

    fn tuning() -> MovementTuning {
        parse_record(BUILT_IN_MOVEMENT).unwrap()
    }

    fn standing_at(position: Vec3) -> PlayerSnapshot {
        PlayerSnapshot {
            player: PlayerId(0),
            state: CharacterState::standing_at(position),
            view: ViewAngles::default(),
        }
    }

    fn moved(tuning: &MovementTuning, now: Instant) -> Update<'_> {
        Update {
            tuning,
            seconds: STEP,
            is_placed: false,
            view: VIEW,
            now,
        }
    }

    #[test]
    fn a_drawn_character_glides_to_its_newest_state() {
        let tuning = tuning();
        let start = Instant::now();
        let mut replica = Replica::new(&standing_at(Vec3::ZERO), &tuning, start);
        replica.update(
            &standing_at(Vec3::new(0.0, 1.0, 0.0)),
            &moved(&tuning, start),
        );
        let at = |milliseconds| {
            replica
                .drawn_at(start + Duration::from_millis(milliseconds), 0.02)
                .bottom
                .y
        };
        assert!(at(0).abs() < 1e-6);
        assert!((at(10) - 0.5).abs() < 1e-3);
        assert!((at(20) - 1.0).abs() < 1e-6);
        assert!((at(500) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_new_state_is_reached_from_where_the_character_was_drawn() {
        let tuning = tuning();
        let start = Instant::now();
        let mut replica = Replica::new(&standing_at(Vec3::ZERO), &tuning, start);
        replica.update(
            &standing_at(Vec3::new(0.0, 1.0, 0.0)),
            &moved(&tuning, start),
        );
        let halfway = start + Duration::from_millis(10);
        replica.update(
            &standing_at(Vec3::new(0.0, 2.0, 0.0)),
            &moved(&tuning, halfway),
        );
        assert!((replica.drawn_at(halfway, 0.02).bottom.y - 0.5).abs() < 1e-3);
        let later = halfway + Duration::from_millis(20);
        assert!((replica.drawn_at(later, 0.02).bottom.y - 2.0).abs() < 1e-6);
    }

    #[test]
    fn the_eye_rises_smoothly_when_the_character_climbs_a_step() {
        let tuning = tuning();
        let mut now = Instant::now();
        let mut replica = Replica::new(&standing_at(Vec3::ZERO), &tuning, now);
        let mut largest_eye_rise = 0.0_f32;
        for _ in 0..60 {
            let eye = replica.drawn_at(now, VIEW.snapshot_blend_time).eye;
            now += Duration::from_secs_f32(STEP);
            let on_the_stair = standing_at(Vec3::new(0.0, 0.0, STAIR_HEIGHT));
            replica.update(&on_the_stair, &moved(&tuning, now));
            let risen = replica.drawn_at(now + Duration::from_secs(1), 0.02).eye.z - eye.z;
            largest_eye_rise = largest_eye_rise.max(risen);
        }
        assert!(largest_eye_rise < STAIR_HEIGHT / 2.0, "{largest_eye_rise}");
        let settled = replica.state().eye_position(&tuning);
        let drawn = replica.drawn_at(now + Duration::from_secs(1), 0.02).eye;
        assert!((drawn.z - settled.z).abs() < TOLERANCE);
    }

    #[test]
    fn a_character_the_server_placed_is_drawn_there_at_once() {
        let tuning = tuning();
        let now = Instant::now();
        let mut replica = Replica::new(&standing_at(Vec3::ZERO), &tuning, now);
        let far = standing_at(Vec3::new(30.0, 0.0, 5.0));
        replica.update(
            &far,
            &Update {
                is_placed: true,
                ..moved(&tuning, now)
            },
        );
        assert_eq!(replica, Replica::new(&far, &tuning, now));
        assert_eq!(replica.drawn_at(now, 0.02).bottom, far.state.position);
    }
}
