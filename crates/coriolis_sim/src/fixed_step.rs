//! Fixed-rate stepping of the simulation, independent of the frame rate.

use std::num::NonZeroU32;
use std::time::Duration;

/// Simulation rate used unless a program asks for another one.
pub const DEFAULT_STEPS_PER_SECOND: NonZeroU32 = NonZeroU32::new(60).unwrap();

/// Most steps run to catch up after a single frame. Time beyond that is
/// dropped, so a long stall slows the simulation down instead of freezing the
/// program while it replays the backlog.
const MAX_STEPS_PER_FRAME: u32 = 8;

/// Turns the irregular time between frames into whole simulation steps.
#[derive(Debug, Clone)]
pub struct FixedStepClock {
    step: Duration,
    pending: Duration,
}

/// What a frame has to do to keep the simulation on time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameAdvance {
    /// Number of simulation steps to run before drawing.
    pub steps: u32,
    /// How far the frame lies between the previous step (0) and the latest
    /// one (1); drawing blends the two states by this amount.
    pub interpolation: f32,
}

impl FixedStepClock {
    /// Creates a clock that asks for `steps_per_second` steps each second.
    #[must_use]
    pub fn new(steps_per_second: NonZeroU32) -> Self {
        Self {
            step: Duration::from_secs(1) / steps_per_second.get(),
            pending: Duration::ZERO,
        }
    }

    /// Simulated time covered by one step.
    #[must_use]
    pub fn step(&self) -> Duration {
        self.step
    }

    /// Accounts for the time elapsed since the previous frame.
    pub fn advance(&mut self, elapsed: Duration) -> FrameAdvance {
        let backlog_limit = self.step * MAX_STEPS_PER_FRAME;
        self.pending = self.pending.saturating_add(elapsed).min(backlog_limit);

        let mut steps = 0;
        while self.pending >= self.step {
            self.pending -= self.step;
            steps += 1;
        }
        FrameAdvance {
            steps,
            interpolation: self.pending.div_duration_f32(self.step),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f32 = 1e-3;
    const TEN_PER_SECOND: NonZeroU32 = NonZeroU32::new(10).unwrap();
    const STEP: Duration = Duration::from_millis(100);

    fn clock() -> FixedStepClock {
        FixedStepClock::new(TEN_PER_SECOND)
    }

    #[test]
    fn step_matches_the_requested_rate() {
        assert_eq!(clock().step(), STEP);
        let default_clock = FixedStepClock::new(DEFAULT_STEPS_PER_SECOND);
        assert_eq!(
            default_clock.step(),
            Duration::from_secs(1) / DEFAULT_STEPS_PER_SECOND.get()
        );
    }

    #[test]
    fn a_short_frame_runs_no_step_and_reports_progress() {
        let advance = clock().advance(STEP / 4);
        assert_eq!(advance.steps, 0);
        assert!((advance.interpolation - 0.25).abs() < TOLERANCE);
    }

    #[test]
    fn leftover_time_carries_over_to_the_next_frame() {
        let mut clock = clock();
        assert_eq!(clock.advance(STEP * 3 / 4).steps, 0);
        let advance = clock.advance(STEP * 3 / 4);
        assert_eq!(advance.steps, 1);
        assert!((advance.interpolation - 0.5).abs() < TOLERANCE);
    }

    #[test]
    fn a_long_frame_runs_several_steps() {
        let advance = clock().advance(STEP * 3);
        assert_eq!(advance.steps, 3);
        assert!(advance.interpolation.abs() < TOLERANCE);
    }

    #[test]
    fn step_count_matches_elapsed_time_whatever_the_frame_rate() {
        const FRAMES: u32 = 1000;
        let mut clock = clock();
        let frame = STEP * 10 / FRAMES;
        let steps: u32 = (0..FRAMES).map(|_| clock.advance(frame).steps).sum();
        assert_eq!(steps, 10);
    }

    #[test]
    fn a_stall_is_cut_short_instead_of_replayed() {
        let mut clock = clock();
        let advance = clock.advance(Duration::from_mins(1));
        assert_eq!(advance.steps, MAX_STEPS_PER_FRAME);
        assert_eq!(clock.advance(Duration::ZERO).steps, 0);
    }
}
