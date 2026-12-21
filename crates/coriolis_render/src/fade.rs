//! The cross-fade between two levels of detail, as Unreal's Dithered LOD
//! Transition: when an object changes level, both levels are drawn for a
//! while, the level it leaves losing pixels through a fixed pattern while
//! the level it goes to appears in the holes. The two never cover the same
//! pixel and together cover every pixel, so the object is never seen
//! through. The pattern changes from frame to frame of the cycle of the
//! temporal anti-aliasing, so that over the cycle each pixel shows each
//! level for its share of the fade and the anti-aliasing smooths the grain
//! into a blend; with the anti-aliasing off it stands still and shows as a
//! grain while the fade lasts.
//!
//! The graphics card applies these rules in its shaders, object by object,
//! each frame. They are written here too, in the same terms, so that they
//! are tested without a graphics card. A change to one side is a change to
//! the other.

use crate::interface::{DITHER_SIDE, LEVEL_LEAVING_SHIFT, LEVEL_STATE_WORDS, LEVEL_UNKNOWN};
use crate::temporal::{TEMPORAL_CYCLE, temporal_rank};

/// Number of pixels of the square of the pattern.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a square of four pixels by four has sixteen"
)]
const DITHER_CELL_COUNT: u16 = (DITHER_SIDE * DITHER_SIDE) as u16;

/// The same, as a length.
const DITHER_CELLS: usize = DITHER_CELL_COUNT as usize;

const _: () = assert!(
    TEMPORAL_CYCLE == DITHER_CELL_COUNT as u32,
    "over the cycle of the temporal anti-aliasing, each pixel takes each place of the pattern once"
);

/// The order in which the pixels of a square of the pattern change, row by
/// row: an ordered (Bayer) dither, in which a pixel is far from those that
/// change just before and just after it. The order of a pixel mixed by an
/// exclusive or with the rank of a frame is the order of another pixel of
/// the square, the same for all, so that each frame still draws an ordered
/// dither.
const DITHER_ORDER: [u8; DITHER_CELLS] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];

/// What a frame reads of an instance whose levels are not known yet: in a
/// new scene, every level is chosen on the threshold alone and nothing
/// fades.
pub(crate) const UNKNOWN_STATE: [u32; LEVEL_STATE_WORDS as usize] =
    [LEVEL_UNKNOWN | LEVEL_UNKNOWN << LEVEL_LEAVING_SHIFT, 0];

/// A change of level being shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fade {
    /// The level the instance leaves.
    pub leaving: usize,
    /// When the fade started, in seconds.
    pub started: f32,
}

/// What an instance showed in a frame, kept for the next one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelState {
    /// The level it shows, or goes to while it fades.
    pub shown: usize,
    /// The fade it is in, if any.
    pub fade: Option<Fade>,
}

/// How a run of clusters of one level of an instance is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Coverage {
    /// On every pixel it covers.
    Whole,
    /// It is the level the instance fades to: on the pixels whose place in
    /// the pattern comes before this share, from 0 to 1.
    Arriving(f32),
    /// It is the level the instance fades from: on the other pixels.
    Leaving(f32),
}

impl LevelState {
    /// What an instance shows after a frame that chose `chosen` at `now`,
    /// in seconds, when it showed `previous`, if known. A change of level
    /// starts a fade of `fade_time` seconds when the instance `fades`; at
    /// zero, or when it does not, the level changes at once.
    #[must_use]
    pub fn next(
        previous: Option<Self>,
        chosen: usize,
        now: f32,
        fade_time: f32,
        fades: bool,
    ) -> Self {
        let Some(previous) = previous else {
            return Self {
                shown: chosen,
                fade: None,
            };
        };
        if chosen != previous.shown {
            return Self {
                shown: chosen,
                fade: (fades && fade_time > 0.0).then_some(Fade {
                    leaving: previous.shown,
                    started: now,
                }),
            };
        }
        Self {
            shown: chosen,
            fade: previous.fade.filter(|fade| now - fade.started < fade_time),
        }
    }

    /// The level the instance fades from at `now` and the share of the
    /// pixels already given to the level it goes to, when it is fading.
    #[must_use]
    pub fn fading(&self, now: f32, fade_time: f32) -> Option<(usize, f32)> {
        let fade = self.fade?;
        if fade_time <= 0.0 {
            return None;
        }
        let share = (now - fade.started) / fade_time;
        (share < 1.0).then_some((fade.leaving, share.max(0.0)))
    }

    /// How the run of level `run_level` of a mesh of `mesh_level_count`
    /// levels is drawn at `now`: not at all when it is of none of the
    /// levels the instance shows. A part with fewer levels than its model
    /// stays on its last: when both levels of a fade are that one, it is
    /// drawn whole.
    #[must_use]
    pub fn coverage(
        &self,
        run_level: usize,
        mesh_level_count: usize,
        now: f32,
        fade_time: f32,
    ) -> Option<Coverage> {
        let last = mesh_level_count.saturating_sub(1);
        let is_arriving = run_level == self.shown.min(last);
        let Some((leaving, share)) = self.fading(now, fade_time) else {
            return is_arriving.then_some(Coverage::Whole);
        };
        match (is_arriving, run_level == leaving.min(last)) {
            (true, true) => Some(Coverage::Whole),
            (true, false) => Some(Coverage::Arriving(share)),
            (false, true) => Some(Coverage::Leaving(share)),
            (false, false) => None,
        }
    }
}

/// The place of a pixel of the screen in the pattern in frame
/// `temporal_index` of the cycle of the temporal anti-aliasing, between 0
/// and 1: its order mixed by an exclusive or with the rank of the frame
/// ([`temporal_rank`]). Over the cycle a pixel takes every place once, and
/// in the first frame, the only one drawn while the anti-aliasing is off,
/// its order alone.
#[must_use]
pub fn dither_threshold(x: u32, y: u32, temporal_index: u32) -> f32 {
    let cell = (y % DITHER_SIDE) * DITHER_SIDE + x % DITHER_SIDE;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a rank of the cycle, which has as many frames as the pattern has places"
    )]
    let rank = temporal_rank(temporal_index) as u8;
    let place = DITHER_ORDER[cell as usize] ^ rank;
    (f32::from(place) + 0.5) / f32::from(DITHER_CELL_COUNT)
}

impl Coverage {
    /// Whether the pixel at `x`, `y` of the screen is drawn in frame
    /// `temporal_index` of the cycle of the temporal anti-aliasing.
    #[must_use]
    pub fn covers(self, x: u32, y: u32, temporal_index: u32) -> bool {
        match self {
            Self::Whole => true,
            Self::Arriving(share) => dither_threshold(x, y, temporal_index) < share,
            Self::Leaving(share) => dither_threshold(x, y, temporal_index) >= share,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The time of a fade, in seconds.
    const FADE_TIME: f32 = 0.25;

    fn state(shown: usize) -> LevelState {
        LevelState { shown, fade: None }
    }

    #[test]
    fn a_fade_lasts_its_time_and_ends_on_the_new_level() {
        let start = LevelState::next(None, 2, 0.0, FADE_TIME, true);
        assert_eq!(start, state(2));
        let changed = LevelState::next(Some(start), 3, 10.0, FADE_TIME, true);
        assert_eq!(changed.shown, 3);
        assert_eq!(changed.fading(10.0, FADE_TIME), Some((2, 0.0)));
        // Halfway, half of the pixels belong to the new level.
        let halfway = LevelState::next(Some(changed), 3, 10.125, FADE_TIME, true);
        let (leaving, share) = halfway.fading(10.125, FADE_TIME).unwrap();
        assert_eq!(leaving, 2);
        assert!((share - 0.5).abs() < 1e-3);
        // Once its time is over, only the new level is left.
        let over = LevelState::next(Some(halfway), 3, 10.26, FADE_TIME, true);
        assert_eq!(over, state(3));
        assert_eq!(over.coverage(3, 8, 10.26, FADE_TIME), Some(Coverage::Whole));
        assert_eq!(over.coverage(2, 8, 10.26, FADE_TIME), None);
    }

    #[test]
    fn without_a_fade_the_level_changes_at_once() {
        for (fades, fade_time) in [(false, FADE_TIME), (true, 0.0)] {
            let changed = LevelState::next(Some(state(1)), 2, 5.0, fade_time, fades);
            assert_eq!(changed, state(2));
            assert_eq!(changed.coverage(1, 8, 5.0, fade_time), None);
            assert_eq!(
                changed.coverage(2, 8, 5.0, fade_time),
                Some(Coverage::Whole)
            );
        }
    }

    #[test]
    fn both_levels_are_drawn_while_an_instance_fades() {
        let fading = LevelState::next(Some(state(1)), 2, 0.0, FADE_TIME, true);
        let now = 0.1;
        let share = 0.1 / FADE_TIME;
        assert_eq!(
            fading.coverage(2, 8, now, FADE_TIME),
            Some(Coverage::Arriving(share))
        );
        assert_eq!(
            fading.coverage(1, 8, now, FADE_TIME),
            Some(Coverage::Leaving(share))
        );
        assert_eq!(fading.coverage(0, 8, now, FADE_TIME), None);
        // A part that stays on its second level shows it whole.
        assert_eq!(fading.coverage(1, 2, now, FADE_TIME), Some(Coverage::Whole));
        assert_eq!(fading.coverage(0, 2, now, FADE_TIME), None);
    }

    #[test]
    fn a_change_during_a_fade_starts_another_from_the_level_it_went_to() {
        let first = LevelState::next(Some(state(1)), 2, 0.0, FADE_TIME, true);
        let second = LevelState::next(Some(first), 3, 0.1, FADE_TIME, true);
        assert_eq!(second.fading(0.1, FADE_TIME), Some((2, 0.0)));
    }

    #[test]
    fn the_two_patterns_never_cover_the_same_pixel_and_together_cover_every_pixel() {
        for index in 0..TEMPORAL_CYCLE {
            for step in 0..=20_u16 {
                let share = f32::from(step) / 20.0;
                let (arriving, leaving) = (Coverage::Arriving(share), Coverage::Leaving(share));
                let mut covered = 0_u16;
                for y in 0..2 * DITHER_SIDE {
                    for x in 0..2 * DITHER_SIDE {
                        assert_ne!(
                            arriving.covers(x, y, index),
                            leaving.covers(x, y, index),
                            "{x} {y} {index}"
                        );
                        covered += u16::from(arriving.covers(x, y, index));
                    }
                }
                // The new level takes the pixels as the fade goes on.
                let cells = f32::from(4 * DITHER_CELL_COUNT);
                let taken = f32::from(covered) / cells;
                let step = 1.0 / f32::from(DITHER_CELL_COUNT);
                assert!(
                    (taken - share).abs() <= step + 1e-6,
                    "{share} {taken} {index}"
                );
            }
            // At the start the old level is whole, at the end the new one.
            let all = |coverage: Coverage| {
                (0..DITHER_SIDE).all(|y| (0..DITHER_SIDE).all(|x| coverage.covers(x, y, index)))
            };
            assert!(all(Coverage::Leaving(0.0)));
            assert!(all(Coverage::Arriving(1.0)));
        }
    }

    #[test]
    fn the_first_frame_draws_the_pattern_of_the_order_alone() {
        for y in 0..2 * DITHER_SIDE {
            for x in 0..2 * DITHER_SIDE {
                let cell = (y % DITHER_SIDE) * DITHER_SIDE + x % DITHER_SIDE;
                let order = f32::from(DITHER_ORDER[cell as usize]);
                let plain = (order + 0.5) / f32::from(DITHER_CELL_COUNT);
                assert_eq!(
                    dither_threshold(x, y, 0).to_bits(),
                    plain.to_bits(),
                    "{x} {y}"
                );
            }
        }
    }

    #[test]
    fn over_the_cycle_each_pixel_takes_every_place_once() {
        for y in 0..DITHER_SIDE {
            for x in 0..DITHER_SIDE {
                let mut places: Vec<u16> = (0..TEMPORAL_CYCLE)
                    .map(|index| {
                        let threshold = dither_threshold(x, y, index);
                        #[expect(
                            clippy::cast_possible_truncation,
                            clippy::cast_sign_loss,
                            reason = "a place of the pattern, below sixteen"
                        )]
                        let place = (threshold * f32::from(DITHER_CELL_COUNT)) as u16;
                        place
                    })
                    .collect();
                places.sort_unstable();
                assert!(places.iter().copied().eq(0..DITHER_CELL_COUNT), "{x} {y}");
            }
        }
        // So over the cycle each pixel shows the level a fade goes to for
        // the share of the fade, whatever that share.
        for step in 0..=8_u16 {
            let share = f32::from(step) / 8.0;
            let shown = (0..TEMPORAL_CYCLE)
                .filter(|index| Coverage::Arriving(share).covers(1, 2, *index))
                .count();
            #[expect(clippy::cast_precision_loss, reason = "a few frames")]
            let shown_share = shown as f32 / f32::from(DITHER_CELL_COUNT);
            assert!((shown_share - share).abs() < 1e-6, "{share} {shown_share}");
        }
    }

    #[test]
    fn every_frame_draws_an_ordered_dither() {
        // Mixing the orders with a rank exchanges the pixels of the square,
        // the same exchange for every pixel: the pattern of each frame is
        // the ordered dither of the first, its pixels moved.
        for index in 0..TEMPORAL_CYCLE {
            let rank = temporal_rank(index);
            let moved = (0..DITHER_CELL_COUNT).find(|moved| {
                (0..DITHER_SIDE).all(|y| {
                    (0..DITHER_SIDE).all(|x| {
                        let (moved_x, moved_y) = (
                            x ^ (u32::from(*moved) % DITHER_SIDE),
                            y ^ (u32::from(*moved) / DITHER_SIDE),
                        );
                        dither_threshold(x, y, index).to_bits()
                            == dither_threshold(moved_x, moved_y, 0).to_bits()
                    })
                })
            });
            assert!(moved.is_some(), "frame {index}, rank {rank}");
        }
    }

    #[test]
    fn every_place_of_the_pattern_is_used_once() {
        let mut order = DITHER_ORDER;
        order.sort_unstable();
        assert!(
            order
                .iter()
                .enumerate()
                .all(|(place, order)| usize::from(*order) == place)
        );
    }
}
