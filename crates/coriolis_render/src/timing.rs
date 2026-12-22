//! How long the graphics card takes over the passes whose cost is followed
//! from one change to the next: the shadows of the sun and the moon, those
//! of point and spot lights, sky occlusion, the probes of indirect light,
//! the light grid, the lighting pass, the building of the top-level
//! acceleration structure and the temporal anti-aliasing.
//!
//! A frame that counts what it draws also notes the time at the start and
//! at the end of each of these passes, by timestamps the graphics card
//! writes into a query pool of the frame's slot once everything recorded
//! before them is done. They are read back once the frame is drawn, as the
//! counts of culling are. A pass then lasts from the end of what came
//! before it to the end of its own work.

use std::sync::Arc;

use ash::vk;

use crate::error::RenderError;
use crate::gpu::{Gpu, TimestampClock};

/// Nanoseconds in a millisecond.
const NANOSECONDS_PER_MILLISECOND: f64 = 1_000_000.0;

/// Number of bits of a timestamp read back.
const TIMESTAMP_BITS: u32 = u64::BITS;

/// A moment of a frame whose time the graphics card notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    /// Before the top-level acceleration structure is built.
    TopLevelStart,
    /// Once it is built.
    TopLevelEnd,
    /// Before the shadow maps are drawn.
    ShadowsStart,
    /// Once the fine cascades are drawn, before the far one.
    FarCascadeStart,
    /// Once every shadow map of the sun or the moon the frame draws is
    /// drawn.
    ShadowsEnd,
    /// Before the shadow maps of point and spot lights are drawn.
    LightShadowsStart,
    /// Once they are drawn.
    LightShadowsEnd,
    /// Before the rays of sky occlusion are traced.
    SkyOcclusionStart,
    /// Once sky occlusion is brought to the picture.
    SkyOcclusionEnd,
    /// Before the light grid is filled.
    LightGridStart,
    /// Once it is filled.
    LightGridEnd,
    /// Before the temporal anti-aliasing mixes the frame with its history.
    TemporalAaStart,
    /// Once the picture is sharpened.
    TemporalAaEnd,
    /// Before the probes of indirect light are updated.
    ProbesStart,
    /// Once they are updated.
    ProbesEnd,
    /// Before the lighting pass.
    LightingStart,
    /// Once it is drawn.
    LightingEnd,
}

/// Number of marks of a frame, as Vulkan counts queries.
const MARK_QUERIES: u32 = 17;

/// Number of marks of a frame.
pub(crate) const MARK_COUNT: usize = MARK_QUERIES as usize;

impl Mark {
    /// Its place in the query pool of a frame.
    fn query(self) -> u32 {
        match self {
            Self::TopLevelStart => 0,
            Self::TopLevelEnd => 1,
            Self::ShadowsStart => 2,
            Self::FarCascadeStart => 3,
            Self::ShadowsEnd => 4,
            Self::SkyOcclusionStart => 5,
            Self::SkyOcclusionEnd => 6,
            Self::LightGridStart => 7,
            Self::LightGridEnd => 8,
            Self::LightShadowsStart => 9,
            Self::LightShadowsEnd => 10,
            Self::TemporalAaStart => 11,
            Self::TemporalAaEnd => 12,
            Self::ProbesStart => 13,
            Self::ProbesEnd => 14,
            Self::LightingStart => 15,
            Self::LightingEnd => 16,
        }
    }
}

/// What the graphics card took over the passes of one frame, or their mean
/// over several frames, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PassTimes {
    /// Drawing the shadow maps of the sun and the moon: every cascade the
    /// frame drew into, the far one included.
    pub shadows: f64,
    /// Of which the part of the far cascade the frame drew.
    pub far_cascade: f64,
    /// Tracing the rays of sky occlusion, blurring them and bringing them to
    /// the size of the picture.
    pub sky_occlusion: f64,
    /// Building or refitting the top-level acceleration structure; about
    /// nothing in a frame that keeps the one it had.
    pub top_level: f64,
    /// Filling the light grid with the point and spot lights of each of its
    /// cells; about nothing in a frame without them.
    pub light_grid: f64,
    /// Drawing the shadow maps of point and spot lights: those drawn whole,
    /// the kept maps drawn again, and the copies with what moves drawn
    /// over; about nothing in a frame that draws none.
    pub light_shadows: f64,
    /// Mixing the frame with its history and sharpening it; nothing in a
    /// frame drawn without the temporal anti-aliasing.
    pub temporal_aa: f64,
    /// Updating the probes of indirect light: tracing their rays and
    /// mixing them in; about nothing while they are off.
    pub probes: f64,
    /// The lighting pass, which reads the probes among the rest.
    pub lighting: f64,
}

impl PassTimes {
    /// The times between the marks of a frame: `ticks`, one timestamp per
    /// mark in the order of their places, counted by `clock`.
    #[must_use]
    pub(crate) fn between(ticks: &[u64; MARK_COUNT], clock: TimestampClock) -> Self {
        let valid_bits = clock.valid_bits.min(TIMESTAMP_BITS);
        let mask = if valid_bits == TIMESTAMP_BITS {
            u64::MAX
        } else {
            (1_u64 << valid_bits) - 1
        };
        let span = |from: Mark, to: Mark| {
            let start = ticks[from.query() as usize];
            let end = ticks[to.query() as usize];
            // The counter may wrap past its valid bits between two marks.
            let elapsed = end.wrapping_sub(start) & mask;
            as_f64(elapsed) * f64::from(clock.nanoseconds_per_tick) / NANOSECONDS_PER_MILLISECOND
        };
        Self {
            shadows: span(Mark::ShadowsStart, Mark::ShadowsEnd),
            far_cascade: span(Mark::FarCascadeStart, Mark::ShadowsEnd),
            sky_occlusion: span(Mark::SkyOcclusionStart, Mark::SkyOcclusionEnd),
            top_level: span(Mark::TopLevelStart, Mark::TopLevelEnd),
            light_grid: span(Mark::LightGridStart, Mark::LightGridEnd),
            light_shadows: span(Mark::LightShadowsStart, Mark::LightShadowsEnd),
            temporal_aa: span(Mark::TemporalAaStart, Mark::TemporalAaEnd),
            probes: span(Mark::ProbesStart, Mark::ProbesEnd),
            lighting: span(Mark::LightingStart, Mark::LightingEnd),
        }
    }

    /// The mean of `times`; none when there are none.
    #[must_use]
    pub fn mean(times: impl IntoIterator<Item = Self>) -> Option<Self> {
        let mut count = 0_u32;
        let mut sum = Self::default();
        for time in times {
            count += 1;
            sum.shadows += time.shadows;
            sum.far_cascade += time.far_cascade;
            sum.sky_occlusion += time.sky_occlusion;
            sum.top_level += time.top_level;
            sum.light_grid += time.light_grid;
            sum.light_shadows += time.light_shadows;
            sum.temporal_aa += time.temporal_aa;
            sum.probes += time.probes;
            sum.lighting += time.lighting;
        }
        (count > 0).then(|| {
            let count = f64::from(count);
            Self {
                shadows: sum.shadows / count,
                far_cascade: sum.far_cascade / count,
                sky_occlusion: sum.sky_occlusion / count,
                top_level: sum.top_level / count,
                light_grid: sum.light_grid / count,
                light_shadows: sum.light_shadows / count,
                temporal_aa: sum.temporal_aa / count,
                probes: sum.probes / count,
                lighting: sum.lighting / count,
            }
        })
    }
}

/// A number of ticks as a float.
fn as_f64(ticks: u64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "the ticks between two marks of a frame are far below 2^52"
    )]
    let ticks = ticks as f64;
    ticks
}

/// The timestamps of the frames of one slot.
pub(crate) struct PassTimer {
    gpu: Arc<Gpu>,
    /// One query per mark; null when the graphics card has no timestamps.
    pool: vk::QueryPool,
}

impl PassTimer {
    /// The timestamps of a slot, on a graphics card that may have none.
    pub(crate) fn new(gpu: &Arc<Gpu>) -> Result<Self, RenderError> {
        let mut timer = Self {
            gpu: Arc::clone(gpu),
            pool: vk::QueryPool::null(),
        };
        if gpu.timestamp_clock.is_some() {
            let create_info = vk::QueryPoolCreateInfo::default()
                .query_type(vk::QueryType::TIMESTAMP)
                .query_count(MARK_QUERIES);
            // SAFETY: the device is alive and its queue writes timestamps.
            timer.pool = unsafe { gpu.device.create_query_pool(&create_info, None)? };
        }
        Ok(timer)
    }

    /// Records the reset of the marks of a frame that times its passes,
    /// outside a rendering scope, before any of them.
    pub(crate) fn record_reset(&self, commands: vk::CommandBuffer) {
        if self.pool == vk::QueryPool::null() {
            return;
        }
        // SAFETY: the command buffer is recording outside a rendering scope
        // and the pool, of this device, holds every mark.
        unsafe {
            self.gpu
                .device
                .cmd_reset_query_pool(commands, self.pool, 0, MARK_QUERIES);
        }
    }

    /// Records the timestamp of `mark`, once everything recorded before it
    /// is done. Every mark is written once in a frame that times its
    /// passes, after `record_reset`.
    pub(crate) fn record_mark(&self, commands: vk::CommandBuffer, mark: Mark) {
        if self.pool == vk::QueryPool::null() {
            return;
        }
        // SAFETY: the command buffer is recording and the query was reset
        // earlier in it.
        unsafe {
            self.gpu.device.cmd_write_timestamp(
                commands,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                self.pool,
                mark.query(),
            );
        }
    }

    /// What the passes of the slot's last frame took, when it timed them
    /// and the graphics card has timestamps. The GPU must be done with that
    /// frame.
    pub(crate) fn read(&self) -> Result<Option<PassTimes>, RenderError> {
        let Some(clock) = self.gpu.timestamp_clock else {
            return Ok(None);
        };
        let mut ticks = [0_u64; MARK_COUNT];
        // SAFETY: the pool belongs to this device and holds a query per
        // mark; the frame that wrote them is done.
        let read = unsafe {
            self.gpu.device.get_query_pool_results(
                self.pool,
                0,
                &mut ticks,
                vk::QueryResultFlags::TYPE_64,
            )
        };
        match read {
            Ok(()) => Ok(Some(PassTimes::between(&ticks, clock))),
            Err(vk::Result::NOT_READY) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

impl Drop for PassTimer {
    fn drop(&mut self) {
        // SAFETY: the pool belongs to this device, destroying a null pool is
        // allowed, and the renderer waits for the device to be idle before
        // dropping resources.
        unsafe { self.gpu.device.destroy_query_pool(self.pool, None) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOCK: TimestampClock = TimestampClock {
        nanoseconds_per_tick: 2.0,
        valid_bits: 64,
    };

    fn marks(times: &[(Mark, u64); MARK_COUNT]) -> [u64; MARK_COUNT] {
        let mut ticks = [0; MARK_COUNT];
        for &(mark, tick) in times {
            ticks[mark.query() as usize] = tick;
        }
        ticks
    }

    #[test]
    fn every_mark_has_a_place_of_its_own() {
        let mut places: Vec<u32> = [
            Mark::TopLevelStart,
            Mark::TopLevelEnd,
            Mark::ShadowsStart,
            Mark::FarCascadeStart,
            Mark::ShadowsEnd,
            Mark::SkyOcclusionStart,
            Mark::SkyOcclusionEnd,
            Mark::LightGridStart,
            Mark::LightGridEnd,
            Mark::LightShadowsStart,
            Mark::LightShadowsEnd,
            Mark::TemporalAaStart,
            Mark::TemporalAaEnd,
            Mark::ProbesStart,
            Mark::ProbesEnd,
            Mark::LightingStart,
            Mark::LightingEnd,
        ]
        .map(Mark::query)
        .to_vec();
        places.sort_unstable();
        places.dedup();
        assert_eq!(places, (0..MARK_QUERIES).collect::<Vec<u32>>());
    }

    #[test]
    fn the_times_of_the_passes_are_the_ticks_between_their_marks() {
        let ticks = marks(&[
            (Mark::TopLevelStart, 1_000),
            (Mark::TopLevelEnd, 51_000),
            (Mark::ShadowsStart, 100_000),
            (Mark::FarCascadeStart, 400_000),
            (Mark::ShadowsEnd, 600_000),
            (Mark::SkyOcclusionStart, 700_000),
            (Mark::SkyOcclusionEnd, 850_000),
            (Mark::LightGridStart, 900_000),
            (Mark::LightGridEnd, 925_000),
            (Mark::LightShadowsStart, 600_000),
            (Mark::LightShadowsEnd, 690_000),
            (Mark::TemporalAaStart, 950_000),
            (Mark::TemporalAaEnd, 1_010_000),
            (Mark::ProbesStart, 60_000),
            (Mark::ProbesEnd, 310_000),
            (Mark::LightingStart, 860_000),
            (Mark::LightingEnd, 890_000),
        ]);
        let times = PassTimes::between(&ticks, CLOCK);
        assert!((times.probes - 0.5).abs() < 1e-12);
        assert!((times.lighting - 0.06).abs() < 1e-12);
        assert!((times.temporal_aa - 0.12).abs() < 1e-12);
        assert!((times.light_shadows - 0.18).abs() < 1e-12);
        assert!((times.light_grid - 0.05).abs() < 1e-12);
        // Two nanoseconds a tick.
        assert!((times.top_level - 0.1).abs() < 1e-12);
        assert!((times.shadows - 1.0).abs() < 1e-12);
        assert!((times.far_cascade - 0.4).abs() < 1e-12);
        assert!((times.sky_occlusion - 0.3).abs() < 1e-12);
    }

    #[test]
    fn a_counter_that_wraps_between_two_marks_still_gives_the_time() {
        let clock = TimestampClock {
            nanoseconds_per_tick: 1.0,
            valid_bits: 36,
        };
        let last = (1_u64 << 36) - 1;
        let ticks = marks(&[
            (Mark::TopLevelStart, last - 999),
            (Mark::TopLevelEnd, 1_000),
            (Mark::ShadowsStart, 0),
            (Mark::FarCascadeStart, 0),
            (Mark::ShadowsEnd, 0),
            (Mark::SkyOcclusionStart, 0),
            (Mark::SkyOcclusionEnd, 0),
            (Mark::LightGridStart, 0),
            (Mark::LightGridEnd, 0),
            (Mark::LightShadowsStart, 0),
            (Mark::LightShadowsEnd, 0),
            (Mark::TemporalAaStart, 0),
            (Mark::TemporalAaEnd, 0),
            (Mark::ProbesStart, 0),
            (Mark::ProbesEnd, 0),
            (Mark::LightingStart, 0),
            (Mark::LightingEnd, 0),
        ]);
        let times = PassTimes::between(&ticks, clock);
        assert!((times.top_level - 0.002).abs() < 1e-12);
        assert!(times.shadows.abs() < 1e-12);
    }

    #[test]
    fn the_mean_of_the_times_of_several_frames() {
        let one = PassTimes {
            shadows: 1.0,
            far_cascade: 0.2,
            sky_occlusion: 0.3,
            top_level: 0.0,
            light_grid: 0.02,
            light_shadows: 0.6,
            temporal_aa: 0.1,
            probes: 0.4,
            lighting: 0.2,
        };
        let other = PassTimes {
            shadows: 2.0,
            far_cascade: 0.4,
            sky_occlusion: 0.5,
            top_level: 0.1,
            light_grid: 0.04,
            light_shadows: 0.8,
            temporal_aa: 0.3,
            probes: 0.6,
            lighting: 0.4,
        };
        let mean = PassTimes::mean([one, other]).unwrap();
        assert!((mean.shadows - 1.5).abs() < 1e-12);
        assert!((mean.far_cascade - 0.3).abs() < 1e-12);
        assert!((mean.sky_occlusion - 0.4).abs() < 1e-12);
        assert!((mean.top_level - 0.05).abs() < 1e-12);
        assert!((mean.light_grid - 0.03).abs() < 1e-12);
        assert!((mean.light_shadows - 0.7).abs() < 1e-12);
        assert!((mean.temporal_aa - 0.2).abs() < 1e-12);
        assert!((mean.probes - 0.5).abs() < 1e-12);
        assert!((mean.lighting - 0.3).abs() < 1e-12);
        assert_eq!(PassTimes::mean([]), None);
    }
}
