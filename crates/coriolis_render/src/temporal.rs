//! What the temporal anti-aliasing shares with the rest of the renderer:
//! its settings, and the cycle of frames over which what changes from one
//! frame to the next (the shift of the camera, the dither of fades, the
//! turn of the shadow filter, the rays of sky occlusion, the march of
//! contact shadows) comes back to where it started.

/// Number of frames after which what changes from frame to frame comes
/// back to where it started: the length of the sequence of shifts of the
/// camera, and the number of patterns the noises go through.
pub const TEMPORAL_CYCLE: u32 = 16;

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
}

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
}
