//! On-screen debug panel: frame statistics and a reminder of the controls.
//!
//! The panel is a development tool, so its text is in English in the code
//! rather than in translation files.

use std::collections::VecDeque;
use std::time::Duration;

use coriolis_core::math::Vec3;

/// Number of recent frames the statistics cover.
const SAMPLE_COUNT: usize = 120;

/// Where the panel first appears, in points from the top-left corner.
const INITIAL_POSITION: [f32; 2] = [12.0, 12.0];

/// Milliseconds in a second, to display durations.
const MILLISECONDS_PER_SECOND: f32 = 1000.0;

/// Durations of the most recent frames.
#[derive(Debug, Default)]
pub(crate) struct FrameStats {
    recent: VecDeque<Duration>,
}

impl FrameStats {
    /// Adds the duration of the frame that just ended.
    pub(crate) fn record(&mut self, frame_time: Duration) {
        if self.recent.len() == SAMPLE_COUNT {
            self.recent.pop_front();
        }
        self.recent.push_back(frame_time);
    }

    /// Mean duration of the recent frames; `None` before the first frame.
    pub(crate) fn average(&self) -> Option<Duration> {
        let count = u32::try_from(self.recent.len())
            .ok()
            .filter(|count| *count > 0)?;
        Some(self.recent.iter().sum::<Duration>() / count)
    }

    /// Longest of the recent frames; `None` before the first frame.
    pub(crate) fn worst(&self) -> Option<Duration> {
        self.recent.iter().max().copied()
    }

    /// Frames drawn per second over the recent frames.
    pub(crate) fn frames_per_second(&self) -> Option<f32> {
        self.average()
            .filter(|average| !average.is_zero())
            .map(|average| average.as_secs_f32().recip())
    }
}

/// What the panel displays besides the frame statistics.
pub(crate) struct PanelInfo {
    /// Simulation steps run each second.
    pub(crate) steps_per_second: u32,
    /// Where the camera is.
    pub(crate) camera_position: Vec3,
    /// Size of the drawn image, in pixels.
    pub(crate) resolution: (u32, u32),
}

fn milliseconds(duration: Duration) -> f32 {
    duration.as_secs_f32() * MILLISECONDS_PER_SECOND
}

/// Draws the debug panel.
pub(crate) fn show(ui: &egui::Ui, stats: &FrameStats, info: &PanelInfo) {
    egui::Window::new("Debug")
        .default_pos(INITIAL_POSITION)
        .resizable(false)
        .show(ui.ctx(), |ui| {
            if let (Some(rate), Some(average), Some(worst)) =
                (stats.frames_per_second(), stats.average(), stats.worst())
            {
                ui.label(format!("{rate:.0} frames per second"));
                ui.label(format!(
                    "Frame time: {:.2} ms (worst {:.2} ms)",
                    milliseconds(average),
                    milliseconds(worst)
                ));
            }
            ui.label(format!(
                "Simulation: {} steps per second",
                info.steps_per_second
            ));
            ui.label(format!(
                "Resolution: {} x {}",
                info.resolution.0, info.resolution.1
            ));
            let position = info.camera_position;
            ui.label(format!(
                "Camera: X {:.1} m, Y {:.1} m, Z {:.1} m",
                position.x, position.y, position.z
            ));
            ui.separator();
            ui.label("Hold the right mouse button to look around");
            ui.label("W A S D (Z Q S D on AZERTY): fly");
            ui.label("Space / left Ctrl: up / down");
            ui.label("Left Shift: fly faster");
            ui.label("Escape: quit");
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f32 = 1e-3;

    #[test]
    fn there_is_nothing_to_report_before_the_first_frame() {
        let stats = FrameStats::default();
        assert!(stats.average().is_none());
        assert!(stats.worst().is_none());
        assert!(stats.frames_per_second().is_none());
    }

    #[test]
    fn statistics_cover_the_recorded_frames() {
        let mut stats = FrameStats::default();
        stats.record(Duration::from_millis(10));
        stats.record(Duration::from_millis(30));
        assert_eq!(stats.average(), Some(Duration::from_millis(20)));
        assert_eq!(stats.worst(), Some(Duration::from_millis(30)));
        assert!((stats.frames_per_second().unwrap() - 50.0).abs() < TOLERANCE);
    }

    #[test]
    fn old_frames_are_forgotten() {
        let mut stats = FrameStats::default();
        stats.record(Duration::from_secs(1));
        for _ in 0..SAMPLE_COUNT {
            stats.record(Duration::from_millis(10));
        }
        assert_eq!(stats.worst(), Some(Duration::from_millis(10)));
    }

    #[test]
    fn durations_are_displayed_in_milliseconds() {
        assert!((milliseconds(Duration::from_millis(16)) - 16.0).abs() < TOLERANCE);
    }
}
