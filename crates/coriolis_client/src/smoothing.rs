//! Hiding a sudden change of place behind a short glide.

use std::time::Instant;

use coriolis_core::math::Vec3;

/// How a picture catches up when what it shows turns out to be elsewhere.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Glide {
    /// Time the picture takes to reach the right place, in seconds.
    pub(crate) time: f32,
    /// Distance, in metres, beyond which the picture does not glide and is
    /// put right at once.
    pub(crate) snap_distance: f32,
}

/// How far a picture is drawn from where its subject really is, fading to
/// nothing.
///
/// When a character is found to be elsewhere than where it was drawn, its
/// real place changes at once and the difference is kept here: the picture
/// stays where it was, then glides to the right place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FadingOffset {
    /// The offset at `since`.
    offset: Vec3,
    since: Instant,
}

impl FadingOffset {
    /// A picture drawn where its subject is.
    pub(crate) fn none(now: Instant) -> Self {
        Self {
            offset: Vec3::ZERO,
            since: now,
        }
    }

    /// The offset left at `now`, when it takes `time` seconds to fade.
    pub(crate) fn at(&self, now: Instant, time: f32) -> Vec3 {
        let elapsed = now.saturating_duration_since(self.since).as_secs_f32();
        self.offset * (1.0 - elapsed / time).clamp(0.0, 1.0)
    }

    /// Takes into account that the subject was just moved: `jump` leads
    /// from where it now is to where it was. The picture does not move at
    /// that moment, unless it would then be drawn too far from its subject.
    pub(crate) fn absorb(&mut self, jump: Vec3, glide: Glide, now: Instant) {
        let offset = self.at(now, glide.time) + jump;
        self.offset = if offset.length() > glide.snap_distance {
            Vec3::ZERO
        } else {
            offset
        };
        self.since = now;
    }

    /// Puts the picture where its subject is, at once.
    pub(crate) fn clear(&mut self, now: Instant) {
        *self = Self::none(now);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const GLIDE: Glide = Glide {
        time: 0.1,
        snap_distance: 2.0,
    };
    const TOLERANCE: f32 = 1e-4;

    #[test]
    fn the_picture_stays_where_it_was_then_glides_to_the_right_place() {
        let start = Instant::now();
        let mut offset = FadingOffset::none(start);
        assert_eq!(offset.at(start, GLIDE.time), Vec3::ZERO);
        offset.absorb(Vec3::new(0.4, 0.0, 0.0), GLIDE, start);
        let at = |milliseconds| {
            offset
                .at(start + Duration::from_millis(milliseconds), GLIDE.time)
                .x
        };
        assert!((at(0) - 0.4).abs() < TOLERANCE);
        assert!((at(50) - 0.2).abs() < TOLERANCE);
        assert!(at(100).abs() < TOLERANCE);
        assert!(at(500).abs() < TOLERANCE);
    }

    #[test]
    fn a_second_move_starts_from_where_the_picture_had_got_to() {
        let start = Instant::now();
        let mut offset = FadingOffset::none(start);
        offset.absorb(Vec3::new(0.4, 0.0, 0.0), GLIDE, start);
        let halfway = start + Duration::from_millis(50);
        offset.absorb(Vec3::new(0.0, 0.3, 0.0), GLIDE, halfway);
        let left = offset.at(halfway, GLIDE.time);
        assert!(left.abs_diff_eq(Vec3::new(0.2, 0.3, 0.0), TOLERANCE));
    }

    #[test]
    fn a_move_that_is_too_far_is_shown_at_once() {
        let start = Instant::now();
        let mut offset = FadingOffset::none(start);
        offset.absorb(Vec3::new(1.5, 0.0, 0.0), GLIDE, start);
        assert!(offset.at(start, GLIDE.time).length() > 1.0);
        offset.absorb(Vec3::new(1.0, 0.0, 0.0), GLIDE, start);
        assert_eq!(offset.at(start, GLIDE.time), Vec3::ZERO);
    }

    #[test]
    fn clearing_puts_the_picture_right_at_once() {
        let start = Instant::now();
        let mut offset = FadingOffset::none(start);
        offset.absorb(Vec3::ONE, GLIDE, start);
        offset.clear(start);
        assert_eq!(offset.at(start, GLIDE.time), Vec3::ZERO);
    }
}
