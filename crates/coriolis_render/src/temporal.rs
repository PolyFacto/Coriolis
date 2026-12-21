//! What the temporal anti-aliasing shares with the rest of the renderer:
//! its settings, and the cycle of frames over which what changes from one
//! frame to the next (the shift of the camera, the dither of fades, the
//! turn of the shadow filter, the rays of sky occlusion, the march of
//! contact shadows) comes back to where it started.

/// Number of frames after which what changes from frame to frame comes
/// back to where it started: the length of the sequence of shifts of the
/// camera, and the number of patterns the noises go through.
pub const TEMPORAL_CYCLE: u32 = 16;

const _: () = assert!(
    TEMPORAL_CYCLE.is_power_of_two() && TEMPORAL_CYCLE > 1,
    "the ranks of the frames reverse the bits that count them"
);

/// Number of bits that count the frames of [`TEMPORAL_CYCLE`].
const TEMPORAL_CYCLE_BITS: u32 = TEMPORAL_CYCLE.trailing_zeros();

/// The rank of frame `index` of [`TEMPORAL_CYCLE`], from 0 to the cycle
/// less one: the bits of its index in reverse order (a van der Corput
/// sequence), as `temporal_rank` of `shaders/sampling.slang`. Over the
/// cycle every rank comes once, the first frame has rank 0, any run of a
/// power of two of frames in a row spreads its ranks evenly, and two frames
/// in a row are a quarter of the ranks apart or more: what changes with the
/// rank covers its range quickly, which the temporal anti-aliasing smooths
/// best.
#[must_use]
pub fn temporal_rank(index: u32) -> u32 {
    (index % TEMPORAL_CYCLE).reverse_bits() >> (u32::BITS - TEMPORAL_CYCLE_BITS)
}

/// The share from 0 to 1 that frame `index` of [`TEMPORAL_CYCLE`]
/// moves a noise by: its rank over the cycle, as `temporal_share` of
/// `shaders/sampling.slang`. Over the cycle a value moved by it and wrapped
/// to 0..1 takes every sixteenth of its range once.
#[must_use]
pub fn temporal_share(index: u32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "ranks of a short cycle, which a float holds exactly"
    )]
    let (rank, cycle) = (temporal_rank(index) as f32, TEMPORAL_CYCLE as f32);
    rank / cycle
}

/// How each frame is mixed with the ones before it, as the server's
/// lighting values give it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TemporalAaSettings {
    /// Share of each new frame in the picture, the rest being the frames
    /// before it: above 0, at most 1, which keeps no history.
    pub current_frame_weight: f32,
    /// How much the picture is sharpened after it is mixed, from 0 to 1.
    pub sharpening: f32,
    /// How far the history may stray from the colours around a pixel in
    /// the new frame, in standard deviations of those colours.
    pub history_spread: f32,
    /// How far the history of a pixel that stands still may stray from the
    /// colours around it, in standard deviations of that pixel from frame
    /// to frame, when that is wider: what flickers by nature settles.
    pub still_history_spread: f32,
    /// Share of each new frame in the picture where a pixel has stood
    /// still for [`STILL_RAMP_FRAMES`]: from [`Self::current_frame_weight`]
    /// down to this as it stands still, back at once when it moves or its
    /// history is thrown out or held to the colours around it.
    pub still_frame_weight: f32,
}

/// Number of frames over which the share of each new frame in a pixel that
/// stands still comes down from the share of a moving one to its own: a
/// cycle of [`TEMPORAL_CYCLE`], so that the history has gathered every shift
/// of the camera before it settles.
#[expect(
    clippy::cast_precision_loss,
    reason = "a short cycle, which a float holds exactly"
)]
pub const STILL_RAMP_FRAMES: f32 = TEMPORAL_CYCLE as f32;

/// Which frame of [`TEMPORAL_CYCLE`] comes after `index`.
#[must_use]
pub fn next_temporal_index(index: u32) -> u32 {
    (index + 1) % TEMPORAL_CYCLE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cycle_comes_back_to_its_start() {
        let mut index = 0;
        for expected in 1..TEMPORAL_CYCLE {
            index = next_temporal_index(index);
            assert_eq!(index, expected);
        }
        assert_eq!(next_temporal_index(index), 0);
    }

    #[test]
    fn every_rank_comes_once_and_the_first_frame_has_rank_zero() {
        assert_eq!(temporal_rank(0), 0);
        assert!(temporal_share(0).to_bits() == 0.0_f32.to_bits());
        let mut ranks: Vec<u32> = (0..TEMPORAL_CYCLE).map(temporal_rank).collect();
        ranks.sort_unstable();
        assert!(ranks.iter().copied().eq(0..TEMPORAL_CYCLE));
        for index in 0..TEMPORAL_CYCLE {
            let share = temporal_share(index);
            assert!((0.0..1.0).contains(&share), "{index} {share}");
        }
    }

    #[test]
    fn any_run_of_frames_spreads_its_ranks_evenly() {
        // A run of a power of two of frames in a row, wherever it starts in
        // the cycle, takes one rank from each of as many equal parts of the
        // ranks.
        let mut run = 2;
        while run <= TEMPORAL_CYCLE {
            let part = TEMPORAL_CYCLE / run;
            for start in 0..TEMPORAL_CYCLE {
                let mut parts: Vec<u32> = (start..start + run)
                    .map(|index| temporal_rank(index % TEMPORAL_CYCLE) / part)
                    .collect();
                parts.sort_unstable();
                assert!(parts.iter().copied().eq(0..run), "{run} from {start}");
            }
            run *= 2;
        }
        // Two frames in a row are half the ranks apart.
        for index in 0..TEMPORAL_CYCLE {
            let (rank, next) = (
                temporal_rank(index),
                temporal_rank(next_temporal_index(index)),
            );
            assert!(rank.abs_diff(next) >= TEMPORAL_CYCLE / 4, "{index}");
        }
    }
}
