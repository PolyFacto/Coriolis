//! The report of a replayed flight: what the renderer took to draw it, as a
//! text file that two runs, or two renderers, are compared with.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use coriolis_core::ENGINE_BUILD;
use coriolis_render::{DeviceInfo, SurfaceSize};
use coriolis_samples::SampleScene;

use crate::flight::MeasuredFrame;

/// Where reports are written, relative to the directory the client is
/// started in. Git ignores it: a report that is to be kept as a reference
/// is copied under docs/reports/.
const REPORT_DIRECTORY: &str = "reports";

/// What ends the name of a report, after the name of its flight.
const REPORT_EXTENSION: &str = "txt";

/// Share of the frames, the slowest ones, left out of the second worst
/// frame time: a hitch of the machine then does not hide the renderer's own
/// worst.
const SLOWEST_SHARE_LEFT_OUT: f32 = 0.01;

/// Milliseconds in a second.
const MILLISECONDS_PER_SECOND: f64 = 1000.0;

/// Bytes in a mebibyte.
const BYTES_PER_MEBIBYTE: f64 = 1_048_576.0;

/// A count over the frames of a flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Count {
    /// Its mean.
    pub(crate) mean: f64,
    /// Its highest value.
    pub(crate) peak: u64,
}

impl Count {
    fn of(values: impl Iterator<Item = u64> + Clone) -> Self {
        let count = values.clone().count();
        let total: u64 = values.clone().sum();
        Self {
            mean: as_f64(total) / as_f64(u64::try_from(count.max(1)).unwrap_or(u64::MAX)),
            peak: values.max().unwrap_or(0),
        }
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "counts of triangles and bytes over a flight stay far below what an f64 holds exactly"
)]
fn as_f64(value: u64) -> f64 {
    value as f64
}

/// The figures of a flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Figures {
    /// Number of frames measured.
    pub(crate) frame_count: usize,
    /// Mean frame time.
    pub(crate) mean_time: Duration,
    /// Longest frame time.
    pub(crate) worst_time: Duration,
    /// Longest frame time once the slowest 1 % of the frames are left out.
    pub(crate) worst_time_without_slowest: Duration,
    /// Most graphics memory the renderer held, in bytes.
    pub(crate) peak_memory: u64,
    /// Triangles sent to be drawn per frame.
    pub(crate) triangles: Count,
    /// Draw calls per frame.
    pub(crate) draw_calls: Count,
}

impl Figures {
    /// Works the figures out from the measured frames of a flight; nothing
    /// when no frame was measured.
    pub(crate) fn of(frames: &[MeasuredFrame]) -> Option<Self> {
        let frame_count = u32::try_from(frames.len())
            .ok()
            .filter(|count| *count > 0)?;
        let mut times: Vec<Duration> = frames.iter().map(|frame| frame.time).collect();
        times.sort_unstable();
        Some(Self {
            frame_count: frames.len(),
            mean_time: times.iter().sum::<Duration>() / frame_count,
            worst_time: *times.last()?,
            worst_time_without_slowest: *times.get(times.len() - 1 - left_out(times.len()))?,
            peak_memory: frames.iter().map(|frame| frame.memory).max()?,
            triangles: Count::of(frames.iter().map(|frame| frame.figures.triangles)),
            draw_calls: Count::of(frames.iter().map(|frame| frame.figures.draw_calls)),
        })
    }
}

/// Number of frames, the slowest ones, left out of `frame_count` frames
/// when the slowest share is left out: fewer than all of them.
fn left_out(frame_count: usize) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a share of a number of frames, which is small and never negative"
    )]
    let share = (frame_count as f32 * SLOWEST_SHARE_LEFT_OUT).ceil() as usize;
    share.min(frame_count.saturating_sub(1))
}

/// Where and on what a flight was replayed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Setting {
    /// The file of the flight.
    pub(crate) flight: PathBuf,
    /// The scene it goes through.
    pub(crate) scene: SampleScene,
    /// The graphics card and its driver.
    pub(crate) device: DeviceInfo,
    /// Size of the drawn image, in pixels.
    pub(crate) resolution: SurfaceSize,
}

fn milliseconds(time: Duration) -> f64 {
    time.as_secs_f64() * MILLISECONDS_PER_SECOND
}

/// The text of a report.
pub(crate) fn report_text(setting: &Setting, figures: &Figures) -> String {
    let mut text = String::new();
    let SurfaceSize { width, height } = setting.resolution;
    // Writing to a string cannot fail.
    let _ = write!(
        text,
        "Coriolis flight report\n\
         \n\
         Flight: {flight} ({frames} frames)\n\
         Scene: {scene}\n\
         Engine build: {ENGINE_BUILD}\n\
         Renderer: one draw call per object, nothing culled (phase 1)\n\
         Graphics card: {card}\n\
         Driver: {driver}\n\
         Resolution: {width} x {height}\n\
         Presentation: not waiting for the display\n\
         \n\
         Frame time, mean: {mean:.3} ms\n\
         Frame time, worst: {worst:.3} ms\n\
         Frame time, worst without the slowest 1 %: {worst_without:.3} ms\n\
         Video memory, peak: {memory:.1} MiB\n\
         Triangles drawn: mean {triangles_mean:.0}, peak {triangles_peak}\n\
         Clusters drawn: none, this renderer does not cut meshes into clusters\n\
         Draw calls: mean {calls_mean:.0}, peak {calls_peak}\n",
        flight = setting.flight.display(),
        frames = figures.frame_count,
        scene = setting.scene,
        card = setting.device.name,
        driver = setting.device.driver,
        mean = milliseconds(figures.mean_time),
        worst = milliseconds(figures.worst_time),
        worst_without = milliseconds(figures.worst_time_without_slowest),
        memory = as_f64(figures.peak_memory) / BYTES_PER_MEBIBYTE,
        triangles_mean = figures.triangles.mean,
        triangles_peak = figures.triangles.peak,
        calls_mean = figures.draw_calls.mean,
        calls_peak = figures.draw_calls.peak,
    );
    text
}

/// Where the report of a flight is written: under the directory of the
/// reports, named after the file of the flight.
pub(crate) fn report_path(flight: &Path) -> PathBuf {
    let name = flight
        .file_stem()
        .map_or_else(|| Path::new("flight").to_owned(), PathBuf::from);
    Path::new(REPORT_DIRECTORY)
        .join(name)
        .with_extension(REPORT_EXTENSION)
}

/// Writes a report where the reports of its flight go, replacing the
/// previous one, and says where.
pub(crate) fn write_report(setting: &Setting, figures: &Figures) -> Result<PathBuf, io::Error> {
    let path = report_path(&setting.flight);
    fs::create_dir_all(REPORT_DIRECTORY)?;
    fs::write(&path, report_text(setting, figures))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use coriolis_render::FrameFigures;

    use super::*;

    /// Two hundred frames: number n lasts n tenths of a millisecond, draws
    /// n triangles a thousand times over in n draw calls, and holds n
    /// mebibytes. They are measured out of order.
    fn frames() -> Vec<MeasuredFrame> {
        (1..=200_u32)
            .map(|number| (number * 77) % 200 + 1)
            .map(|number| MeasuredFrame {
                time: Duration::from_micros(100) * number,
                figures: FrameFigures {
                    draw_calls: u64::from(number),
                    triangles: u64::from(number) * 1000,
                },
                memory: u64::from(number) * 1_048_576,
            })
            .collect()
    }

    #[test]
    fn the_figures_are_worked_out_from_the_measured_frames() {
        let figures = Figures::of(&frames()).unwrap();
        assert_eq!(figures.frame_count, 200);
        // The mean of 0.1 ms to 20 ms.
        assert_eq!(figures.mean_time, Duration::from_micros(10_050));
        assert_eq!(figures.worst_time, Duration::from_millis(20));
        // The two slowest of two hundred frames are left out.
        assert_eq!(
            figures.worst_time_without_slowest,
            Duration::from_micros(19_800)
        );
        assert_eq!(figures.peak_memory, 200 * 1_048_576);
        assert_eq!(figures.triangles.peak, 200_000);
        assert!((figures.triangles.mean - 100_500.0).abs() < 1e-6);
        assert_eq!(figures.draw_calls.peak, 200);
        assert!((figures.draw_calls.mean - 100.5).abs() < 1e-9);
    }

    #[test]
    fn a_few_frames_still_have_figures_and_none_have_none() {
        assert_eq!(Figures::of(&[]), None);
        let one = Figures::of(&frames()[..1]).unwrap();
        assert_eq!(one.worst_time, one.mean_time);
        assert_eq!(one.worst_time_without_slowest, one.mean_time);
        assert_eq!((left_out(1), left_out(2), left_out(100)), (0, 1, 1));
        assert_eq!((left_out(101), left_out(1000)), (2, 10));
    }

    #[test]
    fn the_text_of_a_report_holds_every_field() {
        let setting = Setting {
            flight: PathBuf::from("data/flights/district.ron"),
            scene: SampleScene::District,
            device: DeviceInfo {
                name: "Some Card 4070".to_owned(),
                driver: "Some Driver 566.14".to_owned(),
            },
            resolution: SurfaceSize {
                width: 1920,
                height: 1080,
            },
        };
        let text = report_text(&setting, &Figures::of(&frames()).unwrap());
        for line in [
            "Flight: data/flights/district.ron (200 frames)",
            "Scene: district",
            &format!("Engine build: {ENGINE_BUILD}"),
            "Graphics card: Some Card 4070",
            "Driver: Some Driver 566.14",
            "Resolution: 1920 x 1080",
            "Presentation: not waiting for the display",
            "Frame time, mean: 10.050 ms",
            "Frame time, worst: 20.000 ms",
            "Frame time, worst without the slowest 1 %: 19.800 ms",
            "Video memory, peak: 200.0 MiB",
            "Triangles drawn: mean 100500, peak 200000",
            "Clusters drawn: none",
            "Draw calls: mean 100, peak 200",
        ] {
            assert!(
                text.lines().any(|found| found.starts_with(line)),
                "{line} is not in\n{text}"
            );
        }
        assert_eq!(
            report_path(&setting.flight),
            Path::new("reports").join("district.txt")
        );
    }
}
