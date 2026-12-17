//! The local character: moved at once by the keys, ahead of the server,
//! and corrected when the server disagrees.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use coriolis_core::math::{Vec3, WORLD_UP};
use coriolis_sim::MovementTuning;
use coriolis_sim::character::{CharacterState, Locomotion, MovementIntent, step_character};
use coriolis_sim::collision::{CollisionWorld, PlacedCapsule};
use coriolis_sim::prediction::{PredictionHistory, Reconciliation};

use crate::settings::ViewSettings;
use crate::smoothing::FadingOffset;

/// Most predicted steps remembered: more than any silence a connection
/// survives holds, at any simulation rate in use.
const HISTORY_CAPACITY: usize = 1024;

/// Time over which the corrections shown in the debug panel are counted.
const CORRECTION_MEMORY: Duration = Duration::from_secs(5);

/// What one step of the local character is computed from.
#[derive(Clone, Copy)]
pub(crate) struct StepContext<'a> {
    /// The movement values of the server.
    pub(crate) tuning: &'a MovementTuning,
    /// The scenery, the same as the server's.
    pub(crate) scenery: &'a dyn CollisionWorld,
    /// The other players, where they are drawn.
    pub(crate) others: &'a [PlacedCapsule],
    /// Duration of a step, in seconds.
    pub(crate) seconds: f32,
}

impl StepContext<'_> {
    fn step(&self, state: &CharacterState, intent: &MovementIntent) -> CharacterState {
        step_character(
            state,
            intent,
            self.tuning,
            self.scenery,
            self.others,
            self.seconds,
        )
        .state
    }
}

/// What is drawn of the local character.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Drawn {
    /// Lowest point of the character's volume.
    pub(crate) bottom: Vec3,
    /// Where the character sees from.
    pub(crate) eye: Vec3,
}

impl Drawn {
    fn of(state: &CharacterState, tuning: &MovementTuning, eye_lag: f32) -> Self {
        Self {
            bottom: state.position,
            eye: state.eye_position(tuning) + WORLD_UP * eye_lag,
        }
    }

    fn moved_by(self, movement: Vec3) -> Self {
        Self {
            bottom: self.bottom + movement,
            eye: self.eye + movement,
        }
    }

    fn lerp(self, towards: Self, amount: f32) -> Self {
        Self {
            bottom: self.bottom.lerp(towards.bottom, amount),
            eye: self.eye.lerp(towards.eye, amount),
        }
    }
}

/// The corrections of the last seconds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct CorrectionStats {
    /// How many there were.
    pub(crate) count: usize,
    /// How far the largest moved the character, in metres.
    pub(crate) largest: f32,
    /// How many there were since the character appeared.
    pub(crate) total: usize,
}

/// The local character, predicted.
///
/// Each simulation step applies the intent of that step at once. What is
/// drawn glides between the last two predicted states, so it moves smoothly
/// whatever the frame rate. On stairs a character rises a whole step at
/// once: its eye catches up over a short time instead, so the view does not
/// jolt. When the server corrects the prediction the real place changes at
/// once and the picture glides to it.
#[derive(Debug, Clone)]
pub(crate) struct Predicted {
    history: PredictionHistory,
    /// The newest state the server gave.
    confirmed: CharacterState,
    /// What the state before the newest predicted one asks to draw.
    previous: Drawn,
    /// What the newest predicted state asks to draw.
    current: Drawn,
    /// How far above its real place the eye is drawn, in metres; negative
    /// when it is drawn below.
    eye_lag: f32,
    /// How far from its real place the character is drawn after a
    /// correction.
    correction: FadingOffset,
    /// When each recent correction happened and how far it moved the
    /// character, in metres.
    corrections: VecDeque<(Instant, f32)>,
    /// How many corrections there were since the character appeared.
    correction_count: usize,
}

impl Predicted {
    /// The character as the server first described it, after it applied
    /// intent number `number`.
    pub(crate) fn new(
        number: u32,
        state: CharacterState,
        tuning: &MovementTuning,
        now: Instant,
    ) -> Self {
        let drawn = Drawn::of(&state, tuning, 0.0);
        Self {
            history: PredictionHistory::new(number, state, HISTORY_CAPACITY),
            confirmed: state,
            previous: drawn,
            current: drawn,
            eye_lag: 0.0,
            correction: FadingOffset::none(now),
            corrections: VecDeque::new(),
            correction_count: 0,
        }
    }

    /// The character as predicted after the newest intent.
    pub(crate) fn state(&self) -> &CharacterState {
        self.history.newest()
    }

    /// The character as the server last gave it.
    pub(crate) fn confirmed(&self) -> &CharacterState {
        &self.confirmed
    }

    /// Number of steps the character is ahead of what the server confirmed.
    pub(crate) fn steps_ahead(&self) -> usize {
        self.history.len()
    }

    /// Applies the intent of a new step at once.
    pub(crate) fn predict(
        &mut self,
        intent: MovementIntent,
        context: &StepContext<'_>,
        view: &ViewSettings,
    ) {
        let before = *self.history.newest();
        let after = self
            .history
            .predict(intent, |state, intent| context.step(state, intent));
        let stays_on_the_ground =
            before.locomotion == Locomotion::Grounded && after.locomotion == Locomotion::Grounded;
        if stays_on_the_ground {
            self.eye_lag -= after.position.z - before.position.z;
        }
        // The eye never trails by more than the tallest step that is walked
        // over, so a long climb cannot leave it far behind.
        let most = context.tuning.ground.step_height;
        let kept = (-context.seconds / view.step_smoothing_time).exp();
        self.eye_lag = (self.eye_lag * kept).clamp(-most, most);
        self.previous = self.current;
        self.current = Drawn::of(&after, context.tuning, self.eye_lag);
    }

    /// Takes into account the state the server gave after it applied intent
    /// number `acknowledged`. `is_placed` says that the server put the
    /// character somewhere instead of moving it there: it is then drawn
    /// there at once.
    pub(crate) fn reconcile(
        &mut self,
        acknowledged: u32,
        server: &CharacterState,
        is_placed: bool,
        context: &StepContext<'_>,
        view: &ViewSettings,
        now: Instant,
    ) {
        self.confirmed = *server;
        let outcome = self
            .history
            .reconcile(acknowledged, server, |state, intent| {
                context.step(state, intent)
            });
        if let Reconciliation::Corrected { before, after } = outcome {
            let movement = after.position - before.position;
            self.previous = self.previous.moved_by(movement);
            self.current = Drawn::of(&after, context.tuning, self.eye_lag);
            if !is_placed {
                self.correction.absorb(-movement, view.glide(), now);
                self.corrections.push_back((now, movement.length()));
                self.correction_count += 1;
            }
        }
        if is_placed {
            self.eye_lag = 0.0;
            self.correction.clear(now);
            self.current = Drawn::of(self.history.newest(), context.tuning, 0.0);
            self.previous = self.current;
        }
        while self
            .corrections
            .front()
            .is_some_and(|(when, _)| now.saturating_duration_since(*when) > CORRECTION_MEMORY)
        {
            self.corrections.pop_front();
        }
    }

    /// What to draw at `now`, `interpolation` of the way from the previous
    /// step to the newest one.
    pub(crate) fn drawn(&self, interpolation: f32, view: &ViewSettings, now: Instant) -> Drawn {
        self.previous
            .lerp(self.current, interpolation.clamp(0.0, 1.0))
            .moved_by(self.correction.at(now, view.correction_time))
    }

    /// The corrections of the last seconds before `now`.
    pub(crate) fn corrections(&self, now: Instant) -> CorrectionStats {
        let recent = self
            .corrections
            .iter()
            .filter(|(when, _)| now.saturating_duration_since(*when) <= CORRECTION_MEMORY);
        CorrectionStats {
            count: recent.clone().count(),
            largest: recent.map(|(_, size)| *size).fold(0.0, f32::max),
            total: self.correction_count,
        }
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::parse_record;
    use coriolis_physics::StaticCollisionWorld;
    use coriolis_samples::TestGround;
    use coriolis_server::BUILT_IN_MOVEMENT;

    use super::*;
    use crate::settings::{BUILT_IN_SETTINGS, ClientSettings};

    const STEP_SECONDS: f32 = 1.0 / 60.0;
    const TOLERANCE: f32 = 1e-4;

    /// A stretch of open ground of the test ground.
    const START: Vec3 = Vec3::new(-12.0, 0.0, 0.0);

    /// Number of steps predicted, and the one the server answers about.
    const PREDICTED_STEPS: u32 = 10;
    const ACKNOWLEDGED: u32 = 5;

    fn walking() -> MovementIntent {
        MovementIntent {
            forward: 1.0,
            ..MovementIntent::default()
        }
    }

    /// Predicts some steps of walking, then lets the server answer that
    /// after one of them the character was `error` away from where it was
    /// predicted. Calls `check` with the character, what was drawn just
    /// before the answer, and the moment of the answer.
    fn corrected_by(error: Vec3, is_placed: bool, check: impl Fn(&Predicted, Drawn, Instant)) {
        let tuning: MovementTuning = parse_record(BUILT_IN_MOVEMENT).unwrap();
        let settings: ClientSettings = parse_record(BUILT_IN_SETTINGS).unwrap();
        let scenery = StaticCollisionWorld::new(TestGround::generate().solids()).unwrap();
        let context = StepContext {
            tuning: &tuning,
            scenery: &scenery,
            others: &[],
            seconds: STEP_SECONDS,
        };
        let now = Instant::now();
        let start = CharacterState::standing_at(START);
        let mut predicted = Predicted::new(0, start, &tuning, now);
        let mut server = start;
        for number in 1..=PREDICTED_STEPS {
            predicted.predict(walking(), &context, &settings.view);
            if number <= ACKNOWLEDGED {
                server = context.step(&server, &walking());
            }
        }
        let before = predicted.drawn(1.0, &settings.view, now);
        let newest_before = *predicted.state();
        server.position += error;
        predicted.reconcile(
            ACKNOWLEDGED,
            &server,
            is_placed,
            &context,
            &settings.view,
            now,
        );
        assert_eq!(*predicted.confirmed(), server);
        assert_eq!(predicted.steps_ahead(), 5);
        let moved = predicted.state().position - newest_before.position;
        assert!((moved - error).length() < 1e-3, "{moved:?}");
        check(&predicted, before, now);
    }

    fn view() -> ViewSettings {
        let settings: ClientSettings = parse_record(BUILT_IN_SETTINGS).unwrap();
        settings.view
    }

    #[test]
    fn a_prediction_the_server_agrees_with_changes_nothing() {
        corrected_by(Vec3::ZERO, false, |predicted, before, now| {
            assert_eq!(predicted.drawn(1.0, &view(), now), before);
            assert_eq!(predicted.corrections(now), CorrectionStats::default());
        });
    }

    #[test]
    fn a_small_correction_moves_the_character_at_once_and_the_picture_smoothly() {
        let error = Vec3::new(0.5, 0.0, 0.0);
        corrected_by(error, false, |predicted, before, now| {
            let view = view();
            // The picture has not moved yet.
            let drawn = predicted.drawn(1.0, &view, now);
            assert!(drawn.bottom.distance(before.bottom) < TOLERANCE);
            assert!(drawn.eye.distance(before.eye) < TOLERANCE);
            // It is half way after half the time, then in the right place.
            let half_way = now + Duration::from_secs_f32(view.correction_time / 2.0);
            let drawn = predicted.drawn(1.0, &view, half_way);
            assert!(drawn.bottom.distance(before.bottom + error / 2.0) < TOLERANCE);
            let after = now + Duration::from_secs_f32(view.correction_time);
            let drawn = predicted.drawn(1.0, &view, after);
            assert!(drawn.bottom.distance(predicted.state().position) < TOLERANCE);

            let stats = predicted.corrections(now);
            assert_eq!((stats.count, stats.total), (1, 1));
            assert!((stats.largest - 0.5).abs() < 1e-3);
            // The panel forgets it after a while; the total does not.
            let stats = predicted.corrections(now + CORRECTION_MEMORY * 2);
            assert_eq!((stats.count, stats.total), (0, 1));
        });
    }

    #[test]
    fn a_correction_beyond_the_snap_distance_is_shown_at_once() {
        let error = Vec3::new(view().correction_snap_distance + 1.0, 0.0, 0.0);
        corrected_by(error, false, |predicted, _, now| {
            let drawn = predicted.drawn(1.0, &view(), now);
            assert!(drawn.bottom.distance(predicted.state().position) < TOLERANCE);
            assert_eq!(predicted.corrections(now).total, 1);
        });
    }

    #[test]
    fn a_placement_is_shown_at_once_and_is_no_correction() {
        let error = Vec3::new(0.5, 0.0, 0.0);
        corrected_by(error, true, |predicted, _, now| {
            let view = view();
            let place = predicted.state().position;
            // Wherever between two steps the frame falls.
            assert_eq!(predicted.drawn(0.0, &view, now).bottom, place);
            assert_eq!(predicted.drawn(1.0, &view, now).bottom, place);
            assert_eq!(predicted.corrections(now).total, 0);
        });
    }
}
