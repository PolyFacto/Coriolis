//! Standing, crouched and prone, and the time it takes to change.

use coriolis_core::bytes::{ByteError, ByteReader, ByteWriter};

use super::{MovementIntent, PROGRESS_TOLERANCE, smoothstep};
use crate::movement_tuning::MovementTuning;

/// How a character holds its body, from the lowest to the tallest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stance {
    /// Lying down.
    Prone,
    /// Crouched.
    Crouched,
    /// Upright.
    Standing,
}

impl Stance {
    /// The byte that stands for the stance in a packet.
    fn wire_code(self) -> u8 {
        match self {
            Self::Prone => 0,
            Self::Crouched => 1,
            Self::Standing => 2,
        }
    }

    /// The stance a byte of a packet stands for.
    fn from_wire_code(code: u8) -> Result<Self, ByteError> {
        [Self::Prone, Self::Crouched, Self::Standing]
            .into_iter()
            .find(|stance| stance.wire_code() == code)
            .ok_or(ByteError::Invalid("stance"))
    }
}

/// The stances that can be risen to, tallest first.
const RAISED_STANCES: [Stance; 2] = [Stance::Standing, Stance::Crouched];

/// The stance of a character, possibly on its way from one to another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StanceState {
    /// The stance being left; meaningless once the change is complete.
    from: Stance,
    /// The stance held or being taken.
    to: Stance,
    /// How far the change has gone, from 0 to 1.
    progress: f32,
}

impl StanceState {
    /// A character fully in `stance`.
    #[must_use]
    pub fn settled(stance: Stance) -> Self {
        Self {
            from: stance,
            to: stance,
            progress: 1.0,
        }
    }

    /// Writes the stance to a packet.
    pub(super) fn encode(self, writer: &mut ByteWriter) {
        writer.u8(self.from.wire_code());
        writer.u8(self.to.wire_code());
        writer.f32(self.progress);
    }

    /// Reads a stance from a packet.
    pub(super) fn decode(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        let stance = Self {
            from: Stance::from_wire_code(reader.u8()?)?,
            to: Stance::from_wire_code(reader.u8()?)?,
            progress: reader.f32()?,
        };
        if (0.0..=1.0).contains(&stance.progress) {
            Ok(stance)
        } else {
            Err(ByteError::Invalid("stance progress"))
        }
    }

    /// The stance held or being taken.
    #[must_use]
    pub fn goal(self) -> Stance {
        self.to
    }

    /// Whether no change of stance is under way.
    #[must_use]
    pub fn is_settled(self) -> bool {
        self.progress >= 1.0
    }

    /// The stance whose volume collides with the world. During a change it
    /// is the taller of the two, so the character never grows into a space
    /// that is too low for it.
    #[must_use]
    pub fn collision_stance(self) -> Stance {
        if self.is_settled() {
            self.to
        } else {
            self.from.max(self.to)
        }
    }

    /// Height of the eyes above the feet, gliding from one stance to the
    /// other during a change.
    #[must_use]
    pub fn eye_height(self, tuning: &MovementTuning) -> f32 {
        let from = tuning.stances.shape(self.from).eye_height;
        let to = tuning.stances.shape(self.to).eye_height;
        from + (to - from) * smoothstep(self.progress)
    }

    /// Height of the body, gliding from one stance to the other during a
    /// change. It is what to draw; what collides is the volume of
    /// [`StanceState::collision_stance`].
    #[must_use]
    pub fn body_height(self, tuning: &MovementTuning) -> f32 {
        let from = tuning.stances.shape(self.from).height;
        let to = tuning.stances.shape(self.to).height;
        from + (to - from) * smoothstep(self.progress)
    }

    /// Whether another stance is the same one at the same moment of a
    /// change, within what two machines may compute differently.
    pub(super) fn is_close_to(self, other: Self) -> bool {
        self.to == other.to
            && (self.from == other.from || (self.is_settled() && other.is_settled()))
            && (self.progress - other.progress).abs() <= PROGRESS_TOLERANCE
    }

    /// Top speed on the ground without sprinting. During a change it is the
    /// slower of the two stances.
    pub(super) fn speed(self, tuning: &MovementTuning) -> f32 {
        if self.is_settled() {
            tuning.speed(self.to)
        } else {
            tuning.speed(self.from).min(tuning.speed(self.to))
        }
    }

    /// Whether the character is upright enough to jump or vault.
    pub(super) fn allows_jump(self) -> bool {
        self.to == Stance::Standing && (self.is_settled() || self.from == Stance::Crouched)
    }

    /// Whether the character stands, with no change under way.
    pub(super) fn is_standing(self) -> bool {
        self.to == Stance::Standing && self.is_settled()
    }

    /// Starts changing towards `goal` when that is possible.
    ///
    /// Rising goes to the tallest stance, up to `goal`, for which `fits`
    /// holds, and nowhere when none does. A change under way can only be
    /// turned back.
    pub(super) fn heading_for(self, goal: Stance, fits: impl Fn(Stance) -> bool) -> Self {
        if !self.is_settled() {
            return if goal == self.from {
                Self {
                    from: self.to,
                    to: self.from,
                    progress: 1.0 - self.progress,
                }
            } else {
                self
            };
        }
        let current = self.to;
        let target = if goal < current {
            Some(goal)
        } else {
            RAISED_STANCES
                .into_iter()
                .find(|stance| *stance <= goal && *stance > current && fits(*stance))
        };
        target.map_or(self, |to| Self {
            from: current,
            to,
            progress: 0.0,
        })
    }

    /// The stance after `seconds` more of any change under way.
    pub(super) fn advanced(self, tuning: &MovementTuning, seconds: f32) -> Self {
        if self.is_settled() {
            return self;
        }
        let duration = tuning.stances.transition_time(self.from, self.to);
        Self {
            progress: (self.progress + seconds / duration).min(1.0),
            ..self
        }
    }
}

/// The stance an intent asks for, if it asks for a change.
///
/// The crouch and prone keys are toggles. Jumping or sprinting while not
/// standing asks to stand up.
pub(super) fn requested(stance: StanceState, intent: &MovementIntent) -> Option<Stance> {
    let goal = stance.goal();
    let toggled = |target: Stance| {
        if goal == target {
            Stance::Standing
        } else {
            target
        }
    };
    if intent.toggle_prone {
        Some(toggled(Stance::Prone))
    } else if intent.toggle_crouch {
        Some(toggled(Stance::Crouched))
    } else if goal != Stance::Standing && (intent.jump || intent.wants_sprint()) {
        Some(Stance::Standing)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn always(_: Stance) -> bool {
        true
    }

    #[test]
    fn stances_are_ordered_by_height() {
        assert!(Stance::Prone < Stance::Crouched && Stance::Crouched < Stance::Standing);
    }

    #[test]
    fn a_stance_survives_a_packet_and_an_unknown_one_is_refused() {
        let lowering = StanceState {
            from: Stance::Standing,
            to: Stance::Prone,
            progress: 0.25,
        };
        let mut writer = ByteWriter::new();
        lowering.encode(&mut writer);
        let mut bytes = writer.into_bytes();
        assert_eq!(
            StanceState::decode(&mut ByteReader::new(&bytes)),
            Ok(lowering)
        );
        bytes[0] = 3;
        assert!(StanceState::decode(&mut ByteReader::new(&bytes)).is_err());
    }

    #[test]
    fn lowering_never_needs_room() {
        let stance = StanceState::settled(Stance::Standing).heading_for(Stance::Prone, |_| false);
        assert_eq!(stance.goal(), Stance::Prone);
        assert!(!stance.is_settled());
        assert_eq!(stance.collision_stance(), Stance::Standing);
    }

    #[test]
    fn rising_stops_at_the_tallest_stance_that_fits() {
        let prone = StanceState::settled(Stance::Prone);
        assert_eq!(
            prone.heading_for(Stance::Standing, always).goal(),
            Stance::Standing
        );
        let only_crouched = |stance| stance == Stance::Crouched;
        assert_eq!(
            prone.heading_for(Stance::Standing, only_crouched).goal(),
            Stance::Crouched
        );
        assert_eq!(prone.heading_for(Stance::Standing, |_| false), prone);
    }

    #[test]
    fn a_change_under_way_can_only_be_turned_back() {
        let lowering = StanceState {
            from: Stance::Standing,
            to: Stance::Crouched,
            progress: 0.25,
        };
        assert_eq!(lowering.heading_for(Stance::Prone, always), lowering);
        let back = lowering.heading_for(Stance::Standing, |_| false);
        assert_eq!(back.goal(), Stance::Standing);
        assert!((back.progress - 0.75).abs() < 1e-6);
    }

    #[test]
    fn the_keys_toggle_and_jumping_or_sprinting_stands_up() {
        let crouched = StanceState::settled(Stance::Crouched);
        let intent = |change: fn(&mut MovementIntent)| {
            let mut intent = MovementIntent::default();
            change(&mut intent);
            intent
        };
        let crouch = intent(|intent| intent.toggle_crouch = true);
        let prone = intent(|intent| intent.toggle_prone = true);
        let jump = intent(|intent| intent.jump = true);
        let sprint = intent(|intent| {
            intent.sprint = true;
            intent.forward = 1.0;
        });
        let sprint_backwards = intent(|intent| {
            intent.sprint = true;
            intent.forward = -1.0;
        });
        assert_eq!(requested(crouched, &crouch), Some(Stance::Standing));
        assert_eq!(requested(crouched, &prone), Some(Stance::Prone));
        assert_eq!(requested(crouched, &jump), Some(Stance::Standing));
        assert_eq!(requested(crouched, &sprint), Some(Stance::Standing));
        assert_eq!(requested(crouched, &sprint_backwards), None);
        let standing = StanceState::settled(Stance::Standing);
        assert_eq!(requested(standing, &crouch), Some(Stance::Crouched));
        assert_eq!(requested(standing, &jump), None);
    }
}
