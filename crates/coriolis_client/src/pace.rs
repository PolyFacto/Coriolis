//! Pacing the client's steps so that its intents reach the server just in
//! time.
//!
//! The server uses one intent per step. One that arrives late leaves the
//! server without any: the held keys act once more and the client's
//! prediction is then wrong. One that arrives early waits, and the server
//! and the other players see everything this player does later.
//!
//! The server tells in every snapshot how many intents were waiting when it
//! took one. The client keeps the worst of the last seconds and speeds its
//! own steps up or down by a few percent until that worst moment still
//! leaves a small reserve.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use coriolis_core::counter::is_later;
use coriolis_net::IntentAck;

/// Time over which the worst moment is looked for.
const MEMORY: Duration = Duration::from_secs(3);

/// Most sent intents remembered while waiting for the server to say what it
/// did with them.
const MAX_REMEMBERED_INTENTS: usize = 1024;

/// Share by which the pace changes for each step of intents missing from
/// the reserve, or in excess: one missing step is made up in about half a
/// second.
const PACE_CHANGE_PER_STEP: f32 = 1.0 / 30.0;

/// Number of intents waiting on the server when one arrives exactly when it
/// is needed.
const JUST_IN_TIME: f32 = 1.0;

/// Decides how fast the client runs its simulation steps.
#[derive(Debug, Clone, Default)]
pub(crate) struct Pacer {
    /// How many steps earlier intents now leave than if the pace had never
    /// changed.
    lead: f32,
    /// The intents sent whose fate is not known yet, oldest first, each
    /// with the lead it left with.
    sent: VecDeque<(u32, f32)>,
    /// When the server reported, and how many intents would have been
    /// waiting had the pace never changed.
    reports: VecDeque<(Instant, f32)>,
}

impl Pacer {
    /// Records that an intent was sent by a step that ran `pace` times as
    /// fast as the nominal rate.
    pub(crate) fn note_sent(&mut self, number: u32, pace: f32) {
        self.lead += 1.0 - pace.recip();
        if self.sent.len() >= MAX_REMEMBERED_INTENTS {
            self.sent.pop_front();
        }
        self.sent.push_back((number, self.lead));
    }

    /// Takes into account what the server did with the intents during one
    /// of its steps.
    pub(crate) fn note_report(&mut self, ack: IntentAck, now: Instant) {
        let Some(applied) = ack.applied else {
            return;
        };
        while self
            .sent
            .front()
            .is_some_and(|(number, _)| is_later(applied, *number))
        {
            self.sent.pop_front();
        }
        let lead_then = self.sent.front().map_or(self.lead, |(_, lead)| *lead);
        self.reports
            .push_back((now, f32::from(ack.waiting) - lead_then));
        while self
            .reports
            .front()
            .is_some_and(|(when, _)| now.saturating_duration_since(*when) > MEMORY)
        {
            self.reports.pop_front();
        }
    }

    /// How many times as fast as the nominal rate the client should run its
    /// steps, to keep `margin` intents in reserve at the worst moment
    /// without changing its pace by more than the share `range`.
    pub(crate) fn pace(&self, margin: f32, range: f32) -> f32 {
        let worst = self
            .reports
            .iter()
            .map(|(_, waiting)| *waiting)
            .min_by(f32::total_cmp);
        let Some(worst) = worst else {
            return 1.0;
        };
        let missing = JUST_IN_TIME + margin - (worst + self.lead);
        1.0 + (missing * PACE_CHANGE_PER_STEP).clamp(-range, range)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARGIN: f32 = 2.0;
    const RANGE: f32 = 0.05;
    const STEP: Duration = Duration::from_nanos(1_000_000_000 / 60);
    const TOLERANCE: f32 = 1e-3;

    fn report(applied: u32, waiting: u8) -> IntentAck {
        IntentAck {
            applied: Some(applied),
            waiting,
        }
    }

    /// A client and a server that takes one intent per step, with a fixed
    /// number of steps between sending an intent and the server taking it.
    struct Link {
        pacer: Pacer,
        now: Instant,
        sent: u32,
        /// Intents sent, as a number of steps, fractions included.
        produced: f32,
        applied: u32,
    }

    impl Link {
        fn new() -> Self {
            Self {
                pacer: Pacer::default(),
                now: Instant::now(),
                sent: 0,
                produced: 0.0,
                applied: 0,
            }
        }

        /// Runs one server step; the client produces intents at its pace.
        /// Returns how many intents were waiting.
        fn step(&mut self) -> u8 {
            let pace = self.pacer.pace(MARGIN, RANGE);
            self.produced += pace;
            while f32::from(u16::try_from(self.sent).unwrap()) + 1.0 <= self.produced {
                self.sent += 1;
                self.pacer.note_sent(self.sent, pace);
            }
            self.now += STEP;
            let waiting = u8::try_from(self.sent - self.applied).unwrap();
            if waiting > 0 {
                self.applied += 1;
            }
            self.pacer
                .note_report(report(self.applied, waiting), self.now);
            waiting
        }
    }

    #[test]
    fn the_pace_is_nominal_before_the_server_reports() {
        let mut pacer = Pacer::default();
        assert!((pacer.pace(MARGIN, RANGE) - 1.0).abs() < TOLERANCE);
        pacer.note_report(IntentAck::default(), Instant::now());
        assert!((pacer.pace(MARGIN, RANGE) - 1.0).abs() < TOLERANCE);
    }

    #[test]
    fn a_client_whose_intents_arrive_too_late_speeds_up_within_its_range() {
        let mut pacer = Pacer::default();
        pacer.note_sent(1, 1.0);
        pacer.note_report(report(1, 0), Instant::now());
        assert!((pacer.pace(MARGIN, RANGE) - (1.0 + RANGE)).abs() < TOLERANCE);
    }

    #[test]
    fn a_client_whose_intents_wait_slows_down_within_its_range() {
        let mut pacer = Pacer::default();
        pacer.note_sent(1, 1.0);
        pacer.note_report(report(1, 9), Instant::now());
        assert!((pacer.pace(MARGIN, RANGE) - (1.0 - RANGE)).abs() < TOLERANCE);
    }

    #[test]
    fn the_reserve_is_built_then_held_without_overshooting() {
        let mut link = Link::new();
        let mut most = 0;
        for _ in 0..600 {
            most = most.max(link.step());
        }
        // One intent just in time, and the margin.
        assert_eq!(link.step(), 3);
        assert_eq!(most, 3);
        assert!((link.pacer.pace(MARGIN, RANGE) - 1.0).abs() < 0.01);
    }

    #[test]
    fn an_excess_is_drained_once_the_worst_moment_is_forgotten() {
        let mut link = Link::new();
        for _ in 0..600 {
            link.step();
        }
        // The connection got faster at once: more intents wait.
        for _ in 0..5 {
            link.sent += 1;
            link.produced += 1.0;
            link.pacer.note_sent(link.sent, 1.0);
        }
        assert_eq!(link.step(), 8);
        for _ in 0..900 {
            link.step();
        }
        assert_eq!(link.step(), 3);
    }
}
