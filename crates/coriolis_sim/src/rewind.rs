//! Where characters were a moment ago.
//!
//! A player sees the other characters where they were a moment earlier: the
//! time their states take to arrive, and the delay they are drawn with. To
//! judge a shot against what its shooter saw, a server keeps for each
//! character the states of its last steps in a [`StateHistory`] and looks
//! a character up a little in the past, between two steps when needed.
//!
//! A character between two steps is worked out by [`BlendedBody::between`].
//! A client draws the other characters with that same function, so what a
//! shooter aims at and what the server judges are the same thing.
//!
//! When a server puts a character somewhere, at a start point for instance,
//! it does not move there: the two places are never blended, and the
//! character cannot be found where it was before.

use std::collections::VecDeque;

use coriolis_core::ecs::{Component, DenseStorage};
use coriolis_core::math::Vec3;

use crate::character::CharacterState;
use crate::movement_tuning::MovementTuning;

/// What is left of a character between two of its states: where its body
/// is and how tall.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlendedBody {
    /// Lowest point of the character's volume.
    pub bottom: Vec3,
    /// Height of the body, gliding during a change of stance.
    pub body_height: f32,
    /// Height of the eyes above `bottom`.
    pub eye_height: f32,
}

impl BlendedBody {
    /// The body of a character in `state`.
    #[must_use]
    pub fn of(state: &CharacterState, tuning: &MovementTuning) -> Self {
        Self {
            bottom: state.position,
            body_height: state.stance.body_height(tuning),
            eye_height: state.stance.eye_height(tuning),
        }
    }

    /// The body `amount` of the way from the state `from` to the state
    /// `to`: 0 is `from`, 1 is `to`.
    #[must_use]
    pub fn between(
        from: &CharacterState,
        to: &CharacterState,
        amount: f32,
        tuning: &MovementTuning,
    ) -> Self {
        let (from, to) = (Self::of(from, tuning), Self::of(to, tuning));
        let lerp = |from: f32, to: f32| from + (to - from) * amount;
        Self {
            bottom: from.bottom.lerp(to.bottom, amount),
            body_height: lerp(from.body_height, to.body_height),
            eye_height: lerp(from.eye_height, to.eye_height),
        }
    }
}

/// A character after one step.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Past {
    step: u32,
    /// How many times the character had been placed by then.
    placements: u16,
    state: CharacterState,
}

/// The states of a character after each of its last steps.
#[derive(Debug, Clone, PartialEq)]
pub struct StateHistory {
    /// The states, oldest first, of steps that follow each other.
    steps: VecDeque<Past>,
    capacity: usize,
}

impl Component for StateHistory {
    type Storage = DenseStorage<Self>;
}

impl StateHistory {
    /// A history that remembers at most `capacity` steps, and at least one.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            steps: VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    /// Number of steps remembered.
    #[must_use]
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    /// Whether nothing is remembered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// The middle of the places remembered and how far from it the
    /// farthest one is: a sphere that holds the lowest point of the
    /// character at every moment remembered. Nothing while nothing is
    /// remembered.
    #[must_use]
    pub fn span(&self) -> Option<(Vec3, f32)> {
        let first = self.steps.front()?.state.position;
        let (min, max) = self.steps.iter().fold((first, first), |(min, max), past| {
            (min.min(past.state.position), max.max(past.state.position))
        });
        let middle = min.midpoint(max);
        Some((middle, middle.distance(max)))
    }

    /// Records the character after step number `step`, the count wrapping
    /// around. `placements` is how many times it was placed so far. A step
    /// that does not follow the last one recorded starts the history
    /// again: nothing is known of the steps in between.
    pub fn record(&mut self, step: u32, placements: u16, state: CharacterState) {
        let follows = self
            .steps
            .back()
            .is_none_or(|last| step == last.step.wrapping_add(1));
        if !follows {
            self.steps.clear();
        }
        if self.steps.len() >= self.capacity {
            self.steps.pop_front();
        }
        self.steps.push_back(Past {
            step,
            placements,
            state,
        });
    }

    /// The body of the character `steps_back` steps before the latest one
    /// recorded, which may fall between two steps.
    ///
    /// Nothing is returned when the history does not reach that far back,
    /// or when the character was placed since that moment: it then cannot
    /// be found where it was.
    #[must_use]
    pub fn body(&self, steps_back: f32, tuning: &MovementTuning) -> Option<BlendedBody> {
        if steps_back.is_nan() || steps_back < 0.0 {
            return None;
        }
        let newest = self.steps.back()?;
        let whole = steps_back.floor();
        let part = steps_back - whole;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a number of steps that is not negative; one beyond what is remembered is not found"
        )]
        let later = (self.steps.len() - 1).checked_sub(whole as usize)?;
        let to = self.steps.get(later)?;
        if to.placements != newest.placements {
            return None;
        }
        if part <= 0.0 {
            return Some(BlendedBody::of(&to.state, tuning));
        }
        let from = self.steps.get(later.checked_sub(1)?)?;
        if from.placements != newest.placements {
            return None;
        }
        Some(BlendedBody::between(
            &from.state,
            &to.state,
            1.0 - part,
            tuning,
        ))
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::parse_record;

    use super::*;
    use crate::character::{Stance, StanceState};

    const CAPACITY: usize = 8;
    const TOLERANCE: f32 = 1e-5;

    fn tuning() -> MovementTuning {
        parse_record(include_str!("../../../data/movement.ron")).unwrap()
    }

    /// A character standing `x` metres along X.
    fn at(x: f32) -> CharacterState {
        CharacterState::standing_at(Vec3::new(x, 0.0, 0.0))
    }

    /// A history of `steps` steps, numbered from `first`, of a character
    /// that advances one metre per step from X = 0 and was never placed.
    fn walked(first: u32, steps: u8) -> StateHistory {
        let mut history = StateHistory::new(CAPACITY);
        for step in 0..steps {
            history.record(first.wrapping_add(u32::from(step)), 0, at(f32::from(step)));
        }
        history
    }

    fn x_at(history: &StateHistory, steps_back: f32) -> Option<f32> {
        history
            .body(steps_back, &tuning())
            .map(|body| body.bottom.x)
    }

    #[test]
    fn a_character_is_found_at_a_past_step_and_between_two_steps() {
        let history = walked(10, 5);
        assert_eq!(x_at(&history, 0.0), Some(4.0));
        assert_eq!(x_at(&history, 3.0), Some(1.0));
        let between = x_at(&history, 1.25).unwrap();
        assert!((between - 2.75).abs() < TOLERANCE, "{between}");
        let oldest = x_at(&history, 4.0).unwrap();
        assert!(oldest.abs() < TOLERANCE);
    }

    #[test]
    fn nothing_is_found_beyond_what_is_remembered_or_in_the_future() {
        let history = walked(10, 5);
        assert_eq!(x_at(&history, 4.5), None);
        assert_eq!(x_at(&history, 5.0), None);
        assert_eq!(x_at(&history, 1e9), None);
        assert_eq!(x_at(&history, -0.5), None);
        assert_eq!(x_at(&history, f32::NAN), None);
        assert_eq!(x_at(&StateHistory::new(CAPACITY), 0.0), None);
    }

    #[test]
    fn memory_is_bounded_and_the_oldest_steps_are_forgotten() {
        let history = walked(10, 20);
        assert_eq!(history.len(), CAPACITY);
        assert_eq!(x_at(&history, 0.0), Some(19.0));
        assert_eq!(x_at(&history, 7.0), Some(12.0));
        assert_eq!(x_at(&history, 7.5), None);
        // A history is never without room for the latest step.
        let mut smallest = StateHistory::new(0);
        smallest.record(1, 0, at(1.0));
        smallest.record(2, 0, at(2.0));
        assert_eq!(smallest.len(), 1);
        assert_eq!(x_at(&smallest, 0.0), Some(2.0));
    }

    #[test]
    fn a_placement_is_never_blended_across_nor_looked_behind() {
        let mut history = walked(10, 5);
        // The character is put 100 m away instead of walking on.
        history.record(15, 1, at(100.0));
        assert_eq!(x_at(&history, 0.0), Some(100.0));
        assert_eq!(x_at(&history, 0.5), None);
        assert_eq!(x_at(&history, 1.0), None);
        assert_eq!(x_at(&history, 3.0), None);
        // Once it has lived on from there, its new past is found again.
        history.record(16, 1, at(101.0));
        let between = x_at(&history, 0.5).unwrap();
        assert!((between - 100.5).abs() < TOLERANCE);
        assert_eq!(x_at(&history, 1.0), Some(100.0));
        assert_eq!(x_at(&history, 1.5), None);
    }

    #[test]
    fn a_missing_step_starts_the_history_again() {
        let mut history = walked(10, 5);
        history.record(16, 0, at(9.0));
        assert_eq!(history.len(), 1);
        assert_eq!(x_at(&history, 0.0), Some(9.0));
        assert_eq!(x_at(&history, 1.0), None);
    }

    #[test]
    fn step_numbers_wrap_around() {
        let history = walked(u32::MAX - 1, 4);
        assert_eq!(history.len(), 4);
        assert_eq!(x_at(&history, 3.0), Some(0.0));
    }

    #[test]
    fn a_body_glides_between_two_stances() {
        let tuning = tuning();
        let standing = at(0.0);
        let mut crouched = at(2.0);
        crouched.stance = StanceState::settled(Stance::Crouched);
        let half = BlendedBody::between(&standing, &crouched, 0.5, &tuning);
        let (tall, low) = (
            BlendedBody::of(&standing, &tuning),
            BlendedBody::of(&crouched, &tuning),
        );
        assert!((half.bottom.x - 1.0).abs() < TOLERANCE);
        assert!(
            (half.body_height - f32::midpoint(tall.body_height, low.body_height)).abs() < TOLERANCE
        );
        assert!(
            (half.eye_height - f32::midpoint(tall.eye_height, low.eye_height)).abs() < TOLERANCE
        );
        assert_eq!(
            BlendedBody::between(&standing, &crouched, 0.0, &tuning),
            tall
        );
        assert_eq!(
            BlendedBody::between(&standing, &crouched, 1.0, &tuning),
            low
        );
    }
}
