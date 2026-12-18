//! Numbers that look random and are the same for the same seed.
//!
//! This is for simulation and tools: where shots scatter, which packets a
//! simulated bad connection loses. It is not for secrets, which come from
//! the operating system.

/// What the generator adds to its state at each draw: the odd number
/// closest to 2 to the power 64 divided by the golden ratio, as the
/// `SplitMix64` generator uses.
const INCREMENT: u64 = 0x9E37_79B9_7F4A_7C15;
/// First multiplier of the `SplitMix64` output mixing.
const FIRST_MULTIPLIER: u64 = 0xBF58_476D_1CE4_E5B9;
/// Second multiplier of the `SplitMix64` output mixing.
const SECOND_MULTIPLIER: u64 = 0x94D0_49BB_1331_11EB;
/// The three shifts of the `SplitMix64` output mixing.
const SHIFTS: [u32; 3] = [30, 27, 31];
/// Number of values a draw between 0 and 1 can take.
const UNIT_STEPS: f32 = 65_536.0;

/// A generator of numbers that look random (`SplitMix64`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeededRandom {
    state: u64,
}

impl SeededRandom {
    /// A generator that gives the same numbers for the same seed.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Draws the next number.
    pub fn draw(&mut self) -> u64 {
        self.state = self.state.wrapping_add(INCREMENT);
        let mut mixed = self.state;
        mixed = (mixed ^ (mixed >> SHIFTS[0])).wrapping_mul(FIRST_MULTIPLIER);
        mixed = (mixed ^ (mixed >> SHIFTS[1])).wrapping_mul(SECOND_MULTIPLIER);
        mixed ^ (mixed >> SHIFTS[2])
    }

    /// Draws the next number, from 0 included to 1 excluded.
    pub fn unit(&mut self) -> f32 {
        let [.., high, highest] = self.draw().to_le_bytes();
        f32::from(u16::from_le_bytes([high, highest])) / UNIT_STEPS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_gives_the_same_numbers_and_another_seed_others() {
        let draws = |seed| {
            let mut random = SeededRandom::new(seed);
            [random.draw(), random.draw(), random.draw()]
        };
        assert_eq!(draws(7), draws(7));
        assert_ne!(draws(7), draws(8));
    }

    #[test]
    fn unit_numbers_stay_below_one_and_cover_their_range() {
        let mut random = SeededRandom::new(1);
        let draws: Vec<f32> = (0..10_000).map(|_| random.unit()).collect();
        assert!(draws.iter().all(|draw| (0.0..1.0).contains(draw)));
        assert!(draws.iter().any(|draw| *draw < 0.01));
        assert!(draws.iter().any(|draw| *draw > 0.99));
    }
}
