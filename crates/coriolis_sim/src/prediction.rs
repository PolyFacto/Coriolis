//! Recording and replaying the state of a character.
//!
//! A client does not wait for the server to move its own character: it
//! applies each intent at once and remembers what it predicted. The server
//! answers later, saying which intent its state follows. The client then
//! compares that state with its own prediction for the same intent; when
//! they differ it starts again from the server's state and replays the
//! intents the server has not applied yet.
//!
//! [`PredictionHistory`] is that memory: the numbered intents not yet
//! acknowledged, each with the state predicted after it. It knows nothing
//! of collisions or tuning values: whoever owns it passes the function that
//! runs one step. What is predicted is a character, or anything else that
//! is [`Predictable`], such as a character together with its weapon.

use std::collections::VecDeque;

use coriolis_core::counter::is_later;

use crate::character::{CharacterState, MovementIntent};

/// A state a client can predict and compare with its server's.
pub trait Predictable: Copy + PartialEq {
    /// Whether another state describes the same thing at the same moment,
    /// within what two machines may compute differently.
    fn is_close_to(&self, other: &Self) -> bool;
}

impl Predictable for CharacterState {
    fn is_close_to(&self, other: &Self) -> bool {
        CharacterState::is_close_to(self, other)
    }
}

/// One intent that was applied ahead of the server.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PredictedStep<S = CharacterState> {
    /// Number of the intent.
    pub number: u32,
    /// What was asked of the character.
    pub intent: MovementIntent,
    /// What was predicted after that intent.
    pub state: S,
}

/// What comparing a prediction with the server's state led to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reconciliation<S = CharacterState> {
    /// The server's state is the one that was predicted, to within what
    /// rounding explains, or it is older than anything remembered and says
    /// nothing new.
    Confirmed,
    /// The prediction was wrong and was computed again.
    Corrected {
        /// The newest predicted state before the correction.
        before: S,
        /// The newest predicted state after it.
        after: S,
    },
}

/// The intents a client applied that its server has not acknowledged yet,
/// and the state predicted after each.
#[derive(Debug, Clone, PartialEq)]
pub struct PredictionHistory<S = CharacterState> {
    /// Number of the intent the remembered steps follow.
    start_number: u32,
    /// The state after that intent.
    start: S,
    /// The steps predicted since, oldest first, numbered one after the
    /// other from the start.
    steps: VecDeque<PredictedStep<S>>,
    capacity: usize,
}

impl<S: Predictable> PredictionHistory<S> {
    /// A history with no predicted step: the character is in `state` after
    /// intent number `number`. At most `capacity` steps are remembered;
    /// beyond that the oldest is forgotten.
    #[must_use]
    pub fn new(number: u32, state: S, capacity: usize) -> Self {
        Self {
            start_number: number,
            start: state,
            steps: VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    /// Number of predicted steps the server has not acknowledged.
    #[must_use]
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    /// Whether no predicted step waits to be acknowledged.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// The predicted steps the server has not acknowledged, oldest first.
    pub fn steps(&self) -> impl Iterator<Item = &PredictedStep<S>> {
        self.steps.iter()
    }

    /// Number of the newest intent applied.
    #[must_use]
    pub fn newest_number(&self) -> u32 {
        self.steps
            .back()
            .map_or(self.start_number, |step| step.number)
    }

    /// The state after the newest intent applied.
    #[must_use]
    pub fn newest(&self) -> &S {
        self.steps.back().map_or(&self.start, |step| &step.state)
    }

    /// Applies the next intent ahead of the server: `step` computes the
    /// state that follows the newest one, and both are remembered. Returns
    /// that state.
    pub fn predict(
        &mut self,
        intent: MovementIntent,
        step: impl FnOnce(&S, &MovementIntent) -> S,
    ) -> S {
        let state = step(self.newest(), &intent);
        if self.steps.len() >= self.capacity
            && let Some(forgotten) = self.steps.pop_front()
        {
            self.start_number = forgotten.number;
            self.start = forgotten.state;
        }
        self.steps.push_back(PredictedStep {
            number: self.newest_number().wrapping_add(1),
            intent,
            state,
        });
        state
    }

    /// Takes into account that the server's character was in `server` after
    /// it applied intent number `acknowledged`.
    ///
    /// The steps up to that intent are forgotten. When the state predicted
    /// for it is not the server's, the server's replaces it and `step` runs
    /// the remaining intents again from there.
    ///
    /// A difference that rounding explains is not a correction, but the
    /// remaining intents are run again all the same: left alone, such a
    /// difference lasts, and one landing or one edge can turn it into a
    /// real one. Once it is gone the two computations are the same and
    /// nothing is run again.
    ///
    /// A server that had no intent for a step makes the held keys act once
    /// more: its state then changes under the same number. That shows here
    /// as a difference with the state last taken for that number, and is
    /// corrected like any other.
    pub fn reconcile(
        &mut self,
        acknowledged: u32,
        server: &S,
        mut step: impl FnMut(&S, &MovementIntent) -> S,
    ) -> Reconciliation<S> {
        if is_later(self.start_number, acknowledged) {
            return Reconciliation::Confirmed;
        }
        let before = *self.newest();
        let acknowledged_steps = acknowledged.wrapping_sub(self.start_number);
        let acknowledged_steps = usize::try_from(acknowledged_steps).unwrap_or(usize::MAX);
        // The server may be ahead of everything remembered, after steps
        // were forgotten for lack of room.
        let predicted = match acknowledged_steps.checked_sub(1) {
            None => Some(self.start),
            Some(index) => self.steps.get(index).map(|step| step.state),
        };
        self.steps.drain(..acknowledged_steps.min(self.steps.len()));
        self.start_number = acknowledged;
        self.start = *server;
        if predicted == Some(*server) {
            return Reconciliation::Confirmed;
        }
        let mut state = *server;
        for predicted in &mut self.steps {
            state = step(&state, &predicted.intent);
            predicted.state = state;
        }
        if predicted.is_some_and(|predicted| predicted.is_close_to(server)) {
            Reconciliation::Confirmed
        } else {
            Reconciliation::Corrected {
                before,
                after: state,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::Vec3;

    use super::*;

    const CAPACITY: usize = 8;
    const FIRST_NUMBER: u32 = 100;

    fn at(x: f32) -> CharacterState {
        CharacterState::standing_at(Vec3::new(x, 0.0, 0.0))
    }

    fn walking(forward: f32) -> MovementIntent {
        MovementIntent {
            forward,
            ..MovementIntent::default()
        }
    }

    /// A step that moves the character along X by what the intent asks.
    fn slide(state: &CharacterState, intent: &MovementIntent) -> CharacterState {
        at(state.position.x + intent.forward)
    }

    /// A history that starts at X = 0 and predicted `steps` steps of 1 m.
    fn history(steps: usize) -> PredictionHistory {
        let mut history = PredictionHistory::new(FIRST_NUMBER, at(0.0), CAPACITY);
        for _ in 0..steps {
            history.predict(walking(1.0), slide);
        }
        history
    }

    #[test]
    fn predicted_steps_are_numbered_one_after_the_other() {
        let mut history = history(0);
        assert!(history.is_empty());
        assert_eq!(history.newest_number(), FIRST_NUMBER);
        assert_eq!(*history.newest(), at(0.0));
        assert_eq!(history.predict(walking(1.0), slide), at(1.0));
        assert_eq!(history.predict(walking(0.5), slide), at(1.5));
        assert_eq!(history.len(), 2);
        assert_eq!(history.newest_number(), FIRST_NUMBER + 2);
        let numbers: Vec<u32> = history.steps().map(|step| step.number).collect();
        assert_eq!(numbers, [FIRST_NUMBER + 1, FIRST_NUMBER + 2]);
    }

    #[test]
    fn a_confirmed_prediction_forgets_the_acknowledged_steps_and_replays_nothing() {
        let mut history = history(5);
        let outcome = history.reconcile(FIRST_NUMBER + 2, &at(2.0), |_, _| {
            panic!("nothing has to be replayed")
        });
        assert_eq!(outcome, Reconciliation::Confirmed);
        assert_eq!(history.len(), 3);
        assert_eq!(*history.newest(), at(5.0));
        assert_eq!(history.newest_number(), FIRST_NUMBER + 5);
    }

    #[test]
    fn a_wrong_prediction_restarts_from_the_server_and_replays_the_rest() {
        let mut history = history(5);
        // The server was stopped by something the client did not see.
        let outcome = history.reconcile(FIRST_NUMBER + 2, &at(1.25), slide);
        assert_eq!(
            outcome,
            Reconciliation::Corrected {
                before: at(5.0),
                after: at(4.25),
            }
        );
        let states: Vec<f32> = history.steps().map(|step| step.state.position.x).collect();
        assert_eq!(states, [2.25, 3.25, 4.25]);
        // The corrected history is then confirmed by what follows.
        let next = history.reconcile(FIRST_NUMBER + 3, &at(2.25), slide);
        assert_eq!(next, Reconciliation::Confirmed);
    }

    #[test]
    fn a_difference_that_rounding_explains_is_no_correction_but_does_not_last() {
        const ROUNDING: f32 = 1e-6;
        let mut history = history(5);
        let outcome = history.reconcile(FIRST_NUMBER + 2, &at(2.0 + ROUNDING), slide);
        assert_eq!(outcome, Reconciliation::Confirmed);
        // What follows was computed again from the server's state.
        let states: Vec<CharacterState> = history.steps().map(|step| step.state).collect();
        assert_eq!(
            states,
            [
                at(2.0 + ROUNDING + 1.0),
                at(2.0 + ROUNDING + 1.0 + 1.0),
                at(2.0 + ROUNDING + 1.0 + 1.0 + 1.0),
            ]
        );
        // The next state of the server is then exactly the predicted one.
        let next = history.reconcile(FIRST_NUMBER + 3, &states[0], |_, _| {
            panic!("nothing has to be replayed")
        });
        assert_eq!(next, Reconciliation::Confirmed);
    }

    #[test]
    fn an_older_acknowledgement_changes_nothing() {
        let mut history = history(5);
        history.reconcile(FIRST_NUMBER + 3, &at(3.0), slide);
        let before = history.clone();
        let outcome = history.reconcile(FIRST_NUMBER + 1, &at(40.0), slide);
        assert_eq!(outcome, Reconciliation::Confirmed);
        assert_eq!(history, before);
    }

    #[test]
    fn a_server_that_repeats_held_keys_is_followed_and_then_agreed_with() {
        let mut history = history(4);
        assert_eq!(
            history.reconcile(FIRST_NUMBER + 1, &at(1.0), slide),
            Reconciliation::Confirmed
        );
        // Nothing reached the server for two steps: the held keys acted
        // twice more under the same number.
        for (repeated, newest) in [(2.0, 5.0), (3.0, 6.0)] {
            let outcome = history.reconcile(FIRST_NUMBER + 1, &at(repeated), slide);
            assert_eq!(
                outcome,
                Reconciliation::Corrected {
                    before: at(newest - 1.0),
                    after: at(newest),
                }
            );
        }
        // The same state under the same number is nothing new.
        assert_eq!(
            history.reconcile(FIRST_NUMBER + 1, &at(3.0), slide),
            Reconciliation::Confirmed
        );
        // The late intents then arrive and the server applies them in turn:
        // the client is not left off.
        for (number, x) in [(2, 4.0), (3, 5.0), (4, 6.0)] {
            let outcome = history.reconcile(FIRST_NUMBER + number, &at(x), slide);
            assert_eq!(outcome, Reconciliation::Confirmed);
        }
        assert!(history.is_empty());
        assert_eq!(*history.newest(), at(6.0));
    }

    #[test]
    fn an_intent_the_server_skipped_is_corrected() {
        let mut history = history(4);
        // Intent 2 never reached the server, which went from 1 to 3.
        let outcome = history.reconcile(FIRST_NUMBER + 3, &at(2.0), slide);
        assert_eq!(
            outcome,
            Reconciliation::Corrected {
                before: at(4.0),
                after: at(3.0),
            }
        );
    }

    #[test]
    fn the_oldest_step_is_forgotten_when_the_history_is_full() {
        let mut history = history(CAPACITY + 3);
        assert_eq!(history.len(), CAPACITY);
        assert_eq!(history.newest_number(), FIRST_NUMBER + 11);
        // What was forgotten is still what later steps were built on.
        let outcome = history.reconcile(FIRST_NUMBER + 3, &at(3.0), slide);
        assert_eq!(outcome, Reconciliation::Confirmed);
        // An acknowledgement of a forgotten step says nothing.
        let mut history = self::history(CAPACITY + 3);
        let outcome = history.reconcile(FIRST_NUMBER + 1, &at(50.0), slide);
        assert_eq!(outcome, Reconciliation::Confirmed);
        assert_eq!(history.len(), CAPACITY);
    }

    #[test]
    fn a_server_ahead_of_everything_remembered_is_taken_as_it_is() {
        let mut history = history(3);
        let outcome = history.reconcile(FIRST_NUMBER + 10, &at(9.0), slide);
        assert_eq!(
            outcome,
            Reconciliation::Corrected {
                before: at(3.0),
                after: at(9.0),
            }
        );
        assert!(history.is_empty());
        assert_eq!(history.newest_number(), FIRST_NUMBER + 10);
        assert_eq!(history.predict(walking(1.0), slide), at(10.0));
    }

    #[test]
    fn intent_numbers_wrap_around() {
        let mut history = PredictionHistory::new(u32::MAX - 1, at(0.0), CAPACITY);
        for _ in 0..4 {
            history.predict(walking(1.0), slide);
        }
        assert_eq!(history.newest_number(), 2);
        let outcome = history.reconcile(0, &at(2.0), slide);
        assert_eq!(outcome, Reconciliation::Confirmed);
        assert_eq!(history.len(), 2);
    }
}
