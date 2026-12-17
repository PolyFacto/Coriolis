//! The other players: drawn slightly in the past, gliding between the
//! states the server gave for them.
//!
//! States arrive late, irregularly or not at all. Each player keeps the
//! states received with the server step they describe, and a shared
//! [`Playback`] decides which moment of the server's time is drawn: the
//! newest moment a regular connection would have delivered, less a delay
//! that grows when arrivals become irregular.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use coriolis_core::math::{Vec3, ViewAngles, WORLD_UP};
use coriolis_sim::MovementTuning;
use coriolis_sim::character::CharacterState;
use coriolis_sim::collision::{Capsule, PlacedCapsule};

use crate::settings::OtherPlayersSettings;
use crate::smoothing::{FadingOffset, Glide};

/// Time over which arrivals are remembered to judge how regular they are.
const ARRIVAL_MEMORY: f64 = 2.0;

/// Time the playback takes to make up most of a gap with the moment it
/// should be drawing, in seconds.
const CATCH_UP_TIME: f64 = 0.5;

/// Most the playback runs faster or slower than real time, as a share.
const MAX_RATE_CHANGE: f64 = 0.1;

/// Gap with the moment it should be drawing, in seconds, beyond which the
/// playback goes there at once: after a stall, running slightly faster
/// would take too long.
const RESYNC_GAP: f64 = 1.0;

/// Most states remembered for one player.
const MAX_SIGHTINGS: usize = 64;

/// A number of steps or seconds brought down to the precision positions
/// are computed with.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the values narrowed are fractions of a step and short delays"
)]
fn narrowed(value: f64) -> f32 {
    value as f32
}

/// Which moment of the server's time the other players are drawn at.
///
/// Server steps are counted from the first snapshot received; time is
/// counted in seconds from the creation of the playback.
#[derive(Debug, Clone)]
pub(crate) struct Playback {
    epoch: Instant,
    step_seconds: f64,
    /// For each recent snapshot: when it arrived, and how long after the
    /// start of its step that was, give or take a constant.
    arrivals: VecDeque<(f64, f64)>,
    /// The step being drawn, fractions included.
    position: Option<f64>,
    advanced_at: f64,
}

impl Playback {
    /// A playback for a server whose steps last `step_seconds`.
    pub(crate) fn new(step_seconds: f32, now: Instant) -> Self {
        Self {
            epoch: now,
            step_seconds: f64::from(step_seconds),
            arrivals: VecDeque::new(),
            position: None,
            advanced_at: 0.0,
        }
    }

    fn seconds(&self, now: Instant) -> f64 {
        now.saturating_duration_since(self.epoch).as_secs_f64()
    }

    /// Records that the snapshot of `step` arrived.
    pub(crate) fn note_arrival(&mut self, step: u32, now: Instant) {
        let arrived = self.seconds(now);
        self.arrivals
            .push_back((arrived, arrived - f64::from(step) * self.step_seconds));
        while self
            .arrivals
            .front()
            .is_some_and(|(when, _)| arrived - when > ARRIVAL_MEMORY)
        {
            self.arrivals.pop_front();
        }
    }

    /// The shortest and the longest of the recent travel times.
    fn travel_times(&self) -> Option<(f64, f64)> {
        let times = || self.arrivals.iter().map(|(_, travel)| *travel);
        Some((
            times().min_by(f64::total_cmp)?,
            times().max_by(f64::total_cmp)?,
        ))
    }

    /// Moves the playback forwards to `now`. It runs slightly faster or
    /// slower than real time to stay the right delay behind the server, so
    /// what is drawn never jumps.
    pub(crate) fn advance(&mut self, settings: &OtherPlayersSettings, now: Instant) {
        let Some((fastest, slowest)) = self.travel_times() else {
            return;
        };
        let (base, ceiling) = (
            f64::from(settings.display_delay),
            f64::from(settings.max_display_delay),
        );
        let delay = (base + (slowest - fastest)).clamp(base, ceiling);
        let time = self.seconds(now);
        let ideal = (time - fastest - delay) / self.step_seconds;
        let elapsed = (time - self.advanced_at) / self.step_seconds;
        // The gap left if the playback simply ran at the speed of time.
        let gap = self
            .position
            .map(|position| (ideal - (position + elapsed)) * self.step_seconds);
        self.position = Some(match (self.position, gap) {
            (Some(position), Some(gap)) if gap.abs() <= RESYNC_GAP => {
                let rate = 1.0 + (gap / CATCH_UP_TIME).clamp(-MAX_RATE_CHANGE, MAX_RATE_CHANGE);
                position + elapsed * rate
            }
            _ => ideal,
        });
        self.advanced_at = time;
    }

    /// The step being drawn, fractions included; nothing before the first
    /// call to [`Playback::advance`] that follows a snapshot.
    pub(crate) fn position(&self) -> Option<f64> {
        self.position
    }

    /// How far in the past the other players are drawn, compared with the
    /// newest state a regular connection would have delivered by now.
    pub(crate) fn delay(&self) -> Option<Duration> {
        let (fastest, _) = self.travel_times()?;
        let newest = self.advanced_at - fastest;
        let delay = newest - self.position? * self.step_seconds;
        Some(Duration::from_secs_f64(delay.max(0.0)))
    }
}

/// What is known when a player is looked at.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sight<'a> {
    /// The movement values of the server.
    pub(crate) tuning: &'a MovementTuning,
    /// Duration of a server step, in seconds.
    pub(crate) step_seconds: f32,
    /// How the other players are drawn.
    pub(crate) settings: &'a OtherPlayersSettings,
    /// The step being drawn, fractions included.
    pub(crate) position: f64,
}

/// A state the server gave for a player.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sighting {
    /// The server step it describes, counted from the first snapshot.
    step: u32,
    state: CharacterState,
    view: ViewAngles,
}

/// Another player as drawn at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DrawnOther {
    /// Lowest point of the character's volume.
    pub(crate) bottom: Vec3,
    /// Where the character sees from.
    pub(crate) eye: Vec3,
    /// Height of the body, gliding during a change of stance.
    pub(crate) body_height: f32,
    /// The volume that blocks the local character.
    pub(crate) collision: Capsule,
    /// Direction the character looks in.
    pub(crate) view: ViewAngles,
    /// Whether no state was known for that moment: the character was
    /// carried on along its movement, or held where that ended.
    pub(crate) is_carried_on: bool,
}

/// The view between two views, turning the shortest way.
fn blended_view(from: ViewAngles, to: ViewAngles, amount: f32) -> ViewAngles {
    let turn = ViewAngles::new(to.yaw() - from.yaw(), 0.0).yaw();
    ViewAngles::new(
        from.yaw() + turn * amount,
        from.pitch() + (to.pitch() - from.pitch()) * amount,
    )
}

/// Another player, from the states the server gave for it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RemotePlayer {
    /// The states known, oldest first.
    sightings: VecDeque<Sighting>,
    /// How far from its place the player is drawn after it turned out to be
    /// elsewhere.
    offset: FadingOffset,
}

impl RemotePlayer {
    /// A player that just appeared, in `state` at `step`.
    pub(crate) fn new(step: u32, state: CharacterState, view: ViewAngles, now: Instant) -> Self {
        Self {
            sightings: VecDeque::from([Sighting { step, state, view }]),
            offset: FadingOffset::none(now),
        }
    }

    /// Takes a state of the player into account, whatever the order states
    /// arrive in. When it changes what is being drawn, the picture glides
    /// to its new place, or goes there at once when that is too far.
    pub(crate) fn see(
        &mut self,
        step: u32,
        state: CharacterState,
        view: ViewAngles,
        sight: Option<&Sight<'_>>,
        glide_time: f32,
        now: Instant,
    ) {
        let index = self.sightings.partition_point(|known| known.step < step);
        if self
            .sightings
            .get(index)
            .is_some_and(|known| known.step == step)
        {
            return;
        }
        let before = sight.and_then(|sight| self.sample(sight));
        self.sightings.insert(index, Sighting { step, state, view });
        if let (Some(sight), Some(before)) = (sight, before) {
            // What lies before the state just under the playback will never
            // be drawn again.
            while self
                .sightings
                .get(1)
                .is_some_and(|second| f64::from(second.step) <= sight.position)
            {
                self.sightings.pop_front();
            }
            let glide = Glide {
                time: glide_time,
                snap_distance: sight.settings.teleport_distance,
            };
            if let Some(after) = self.sample(sight) {
                self.offset.absorb(before.bottom - after.bottom, glide, now);
            }
        }
        while self.sightings.len() > MAX_SIGHTINGS {
            self.sightings.pop_front();
        }
    }

    /// The newest state received, as the server gave it.
    pub(crate) fn newest(&self) -> Option<&CharacterState> {
        self.sightings.back().map(|sighting| &sighting.state)
    }

    /// The player at the moment being drawn, from the states alone.
    fn sample(&self, sight: &Sight<'_>) -> Option<DrawnOther> {
        let after = self
            .sightings
            .partition_point(|known| f64::from(known.step) <= sight.position);
        let earlier = after.checked_sub(1).and_then(|i| self.sightings.get(i));
        Some(match (earlier, self.sightings.get(after)) {
            (Some(from), Some(to)) => {
                let span = f64::from(to.step - from.step);
                let amount = narrowed((sight.position - f64::from(from.step)) / span);
                let lerp = |from: f32, to: f32| from + (to - from) * amount;
                let nearest = if amount < 0.5 { from } else { to };
                let bottom = from.state.position.lerp(to.state.position, amount);
                let eye_height = lerp(
                    from.state.stance.eye_height(sight.tuning),
                    to.state.stance.eye_height(sight.tuning),
                );
                DrawnOther {
                    bottom,
                    eye: bottom + WORLD_UP * eye_height,
                    body_height: lerp(
                        from.state.stance.body_height(sight.tuning),
                        to.state.stance.body_height(sight.tuning),
                    ),
                    collision: nearest.state.capsule(sight.tuning),
                    view: blended_view(from.view, to.view, amount),
                    is_carried_on: false,
                }
            }
            (Some(only), None) | (None, Some(only)) => {
                // Beyond the newest state the player carries on along its
                // movement for a moment, then is held there.
                let beyond = (sight.position - f64::from(only.step)).max(0.0);
                let carried = narrowed(beyond * f64::from(sight.step_seconds))
                    .min(sight.settings.extrapolation_limit);
                let bottom = only.state.position + only.state.velocity * carried;
                DrawnOther {
                    bottom,
                    eye: bottom + WORLD_UP * only.state.stance.eye_height(sight.tuning),
                    body_height: only.state.stance.body_height(sight.tuning),
                    collision: only.state.capsule(sight.tuning),
                    view: only.view,
                    is_carried_on: beyond > 0.0,
                }
            }
            (None, None) => return None,
        })
    }

    /// The player as drawn at `now`.
    pub(crate) fn drawn(
        &self,
        sight: &Sight<'_>,
        glide_time: f32,
        now: Instant,
    ) -> Option<DrawnOther> {
        let sample = self.sample(sight)?;
        let offset = self.offset.at(now, glide_time);
        Some(DrawnOther {
            bottom: sample.bottom + offset,
            eye: sample.eye + offset,
            ..sample
        })
    }

    /// The volume that blocks the local character: where the player is
    /// drawn.
    pub(crate) fn obstacle(
        &self,
        sight: &Sight<'_>,
        glide_time: f32,
        now: Instant,
    ) -> Option<PlacedCapsule> {
        let drawn = self.drawn(sight, glide_time, now)?;
        Some(PlacedCapsule {
            capsule: drawn.collision,
            bottom: drawn.bottom,
        })
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::parse_record;
    use coriolis_server::BUILT_IN_MOVEMENT;

    use super::*;
    use crate::settings::{BUILT_IN_SETTINGS, ClientSettings};

    const STEP_SECONDS: f32 = 1.0 / 60.0;
    const STEP: Duration = Duration::from_nanos(1_000_000_000 / 60);
    const GLIDE_TIME: f32 = 0.1;
    const TOLERANCE: f32 = 1e-4;

    fn tuning() -> MovementTuning {
        parse_record(BUILT_IN_MOVEMENT).unwrap()
    }

    fn settings() -> OtherPlayersSettings {
        let settings: ClientSettings = parse_record(BUILT_IN_SETTINGS).unwrap();
        settings.other_players
    }

    /// A character at `x` metres along X, moving along X at `speed`.
    fn moving(x: f32, speed: f32) -> CharacterState {
        let mut state = CharacterState::standing_at(Vec3::new(x, 0.0, 0.0));
        state.velocity = Vec3::new(speed, 0.0, 0.0);
        state
    }

    fn facing(yaw_degrees: f32) -> ViewAngles {
        ViewAngles::new(yaw_degrees.to_radians(), 0.0)
    }

    fn sight<'a>(
        tuning: &'a MovementTuning,
        settings: &'a OtherPlayersSettings,
        position: f64,
    ) -> Sight<'a> {
        Sight {
            tuning,
            step_seconds: STEP_SECONDS,
            settings,
            position,
        }
    }

    /// Where along X the player is drawn at a playback position.
    fn drawn_x(player: &RemotePlayer, position: f64, now: Instant) -> f32 {
        let (tuning, settings) = (tuning(), settings());
        let sight = sight(&tuning, &settings, position);
        player.drawn(&sight, GLIDE_TIME, now).unwrap().bottom.x
    }

    #[test]
    fn a_player_is_drawn_between_the_states_around_the_moment_drawn() {
        let now = Instant::now();
        let (tuning, settings) = (tuning(), settings());
        let mut player = RemotePlayer::new(10, moving(1.0, 0.0), facing(170.0), now);
        player.see(12, moving(2.0, 0.0), facing(-170.0), None, GLIDE_TIME, now);
        let drawn = player
            .drawn(&sight(&tuning, &settings, 11.0), GLIDE_TIME, now)
            .unwrap();
        assert!((drawn.bottom.x - 1.5).abs() < TOLERANCE);
        assert!(!drawn.is_carried_on);
        // The view turns the shortest way: through the back, not the front.
        assert!((drawn.view.yaw().abs() - std::f32::consts::PI).abs() < TOLERANCE);
        let standing = moving(0.0, 0.0);
        let eye_height = standing.stance.eye_height(&tuning);
        assert!((drawn.eye.z - drawn.bottom.z - eye_height).abs() < TOLERANCE);
        assert!((drawn.body_height - standing.stance.body_height(&tuning)).abs() < TOLERANCE);
    }

    #[test]
    fn beyond_the_newest_state_a_player_carries_on_for_a_moment_then_is_held() {
        const SPEED: f32 = 6.0;
        let now = Instant::now();
        let (tuning, settings) = (tuning(), settings());
        let player = RemotePlayer::new(10, moving(1.0, SPEED), facing(0.0), now);
        let at = |position: f64| {
            player
                .drawn(&sight(&tuning, &settings, position), GLIDE_TIME, now)
                .unwrap()
        };
        assert!(!at(10.0).is_carried_on);
        assert!((at(10.0).bottom.x - 1.0).abs() < TOLERANCE);
        // Three steps later: carried on for three steps of its movement.
        assert!(at(13.0).is_carried_on);
        assert!((at(13.0).bottom.x - (1.0 + SPEED * 3.0 * STEP_SECONDS)).abs() < TOLERANCE);
        // Long after: held where the limit put it.
        let held = 1.0 + SPEED * settings.extrapolation_limit;
        assert!((at(40.0).bottom.x - held).abs() < TOLERANCE);
        assert!((at(400.0).bottom.x - held).abs() < TOLERANCE);
    }

    #[test]
    fn states_are_taken_in_whatever_order_they_arrive() {
        let now = Instant::now();
        let mut player = RemotePlayer::new(10, moving(1.0, 0.0), facing(0.0), now);
        player.see(14, moving(5.0, 0.0), facing(0.0), None, GLIDE_TIME, now);
        assert!((drawn_x(&player, 12.0, now) - 3.0).abs() < TOLERANCE);
        // The state of step 12 arrives late: the player was not half way.
        player.see(12, moving(2.0, 0.0), facing(0.0), None, GLIDE_TIME, now);
        assert!((drawn_x(&player, 12.0, now) - 2.0).abs() < TOLERANCE);
        // A state already known changes nothing.
        player.see(12, moving(9.0, 0.0), facing(0.0), None, GLIDE_TIME, now);
        assert!((drawn_x(&player, 12.0, now) - 2.0).abs() < TOLERANCE);
        assert_eq!(player.newest(), Some(&moving(5.0, 0.0)));
    }

    #[test]
    fn a_player_found_elsewhere_glides_there_or_goes_at_once_when_it_is_far() {
        let now = Instant::now();
        let (tuning, settings) = (tuning(), settings());
        let sight = sight(&tuning, &settings, 12.0);
        let later = now + Duration::from_secs_f32(GLIDE_TIME);

        // Held at 1 m for lack of news, then found half a metre away.
        let mut near = RemotePlayer::new(10, moving(1.0, 0.0), facing(0.0), now);
        let state = moving(1.5, 0.0);
        near.see(12, state, facing(0.0), Some(&sight), GLIDE_TIME, now);
        assert!((drawn_x(&near, 12.0, now) - 1.0).abs() < TOLERANCE);
        let half_way = now + Duration::from_secs_f32(GLIDE_TIME / 2.0);
        assert!((drawn_x(&near, 12.0, half_way) - 1.25).abs() < TOLERANCE);
        assert!((drawn_x(&near, 12.0, later) - 1.5).abs() < TOLERANCE);

        // Found farther than the teleport distance: no glide.
        let mut far = RemotePlayer::new(10, moving(1.0, 0.0), facing(0.0), now);
        let state = moving(1.0 + settings.teleport_distance + 1.0, 0.0);
        far.see(12, state, facing(0.0), Some(&sight), GLIDE_TIME, now);
        assert!((drawn_x(&far, 12.0, now) - state.position.x).abs() < TOLERANCE);
    }

    /// Feeds a playback one snapshot per step, each after the travel time
    /// `travel` gives for its step, and returns the last moment.
    fn play(
        playback: &mut Playback,
        steps: std::ops::Range<u32>,
        start: Instant,
        travel: impl Fn(u32) -> Duration,
    ) -> Instant {
        let settings = settings();
        let mut now = start;
        // Snapshots are taken in when they arrive, in the order they left:
        // the travel times used never differ by a whole step or more.
        for step in steps {
            now = start + STEP * step + travel(step);
            playback.note_arrival(step, now);
            playback.advance(&settings, now);
        }
        now
    }

    #[test]
    fn on_a_regular_connection_the_playback_stays_the_base_delay_behind() {
        const TRAVEL: Duration = Duration::from_millis(30);
        let start = Instant::now();
        let mut playback = Playback::new(STEP_SECONDS, start);
        assert_eq!(playback.position(), None);
        assert_eq!(playback.delay(), None);
        play(&mut playback, 0..120, start, |_| TRAVEL);
        let base = f64::from(settings().display_delay);
        let behind = 119.0 - playback.position().unwrap();
        assert!((behind * f64::from(STEP_SECONDS) - base).abs() < 1e-3);
        let delay = playback.delay().unwrap().as_secs_f64();
        assert!((delay - base).abs() < 1e-3, "{delay}");
    }

    #[test]
    fn irregular_arrivals_lengthen_the_delay_smoothly_up_to_its_ceiling() {
        let short = Duration::from_millis(30);
        let settings = settings();
        let start = Instant::now();
        let mut playback = Playback::new(STEP_SECONDS, start);
        play(&mut playback, 0..120, start, |_| short);

        // Every other snapshot now takes 12 ms longer.
        let uneven = |step: u32| short + Duration::from_millis(12) * (step % 2);
        let mut last = playback.position().unwrap();
        for step in 120..480 {
            play(&mut playback, step..step + 1, start, uneven);
            let position = playback.position().unwrap();
            // The playback never stops, goes back or leaps.
            let moved = position - last;
            assert!(moved > 0.0 && moved < 2.0, "{moved}");
            last = position;
        }
        let delay = playback.delay().unwrap().as_secs_f32();
        assert!(
            (delay - (settings.display_delay + 0.012)).abs() < 2e-3,
            "{delay}"
        );

        // Arrivals far more irregular than the ceiling allows for.
        let wild = |step: u32| short + Duration::from_millis(250) * (step % 2);
        play(&mut playback, 480..1200, start, wild);
        let delay = playback.delay().unwrap().as_secs_f32();
        assert!((delay - settings.max_display_delay).abs() < 2e-3, "{delay}");
    }

    #[test]
    fn after_a_stall_the_playback_goes_straight_to_the_right_moment() {
        const TRAVEL: Duration = Duration::from_millis(30);
        let start = Instant::now();
        let mut playback = Playback::new(STEP_SECONDS, start);
        play(&mut playback, 0..60, start, |_| TRAVEL);
        // The client freezes for five seconds.
        play(&mut playback, 360..361, start, |_| TRAVEL);
        let base = f64::from(settings().display_delay);
        let behind = (360.0 - playback.position().unwrap()) * f64::from(STEP_SECONDS);
        assert!((behind - base).abs() < 1e-3, "{behind}");
    }
}
