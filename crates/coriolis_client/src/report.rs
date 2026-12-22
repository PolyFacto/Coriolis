//! The report of a replayed flight: what the renderer took to draw it, as a
//! text file that two runs, or two renderers, are compared with.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use coriolis_core::ENGINE_BUILD;
use coriolis_render::{
    CullingFigures, DETAIL_LEVEL_COUNT, DeviceInfo, IndirectLightFigures, LightFigures,
    LightGridFigures, LightShadowFigures, PassTimes, SurfaceSize,
};
use coriolis_samples::SampleScene;
use coriolis_sim::clock::WorldTime;

use crate::debug_panel::{clock_text, hours_and_minutes};
use crate::flight::MeasuredFrame;
use crate::sky::FIXED_AFTERNOON;

/// Where reports are written, relative to the directory the client is
/// started in. Git ignores it: a report that is to be kept as a reference
/// is copied under docs/reports/.
const REPORT_DIRECTORY: &str = "reports";

/// What follows the name of the flight in the name of the report of a
/// flight replayed at another hour than the reference images, before the
/// hour and minute.
const AT_HOUR: &str = "_at_";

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

    /// The count as a report words it.
    fn text(self) -> String {
        format!("mean {:.0}, peak {}", self.mean, self.peak)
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
    /// Most instances the scene held.
    pub(crate) objects: u64,
    /// Most clusters those instances had.
    pub(crate) clusters: u64,
    /// Most triangles those clusters had.
    pub(crate) triangles: u64,
    /// What the graphics card left out and drew per frame; nothing when
    /// no frame was counted.
    pub(crate) culling: Option<CullingCounts>,
    /// Draw calls per frame.
    pub(crate) draw_calls: Count,
    /// The point and spot lights per frame.
    pub(crate) lights: LightCounts,
    /// The mean time the graphics card took over the passes it timed;
    /// nothing when it timed none.
    pub(crate) pass_times: Option<PassTimes>,
}

/// What the graphics card left out and drew, over the frames of a flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CullingCounts {
    /// Instances at least partly in view and not hidden behind something.
    pub(crate) objects_left: Count,
    /// Clusters left out because out of view.
    pub(crate) clusters_out_of_view: Count,
    /// Clusters left out because seen from behind.
    pub(crate) clusters_facing_away: Count,
    /// Clusters left out because hidden behind something else.
    pub(crate) clusters_hidden: Count,
    /// Clusters drawn.
    pub(crate) clusters_drawn: Count,
    /// Triangles of the clusters drawn.
    pub(crate) triangles_drawn: Count,
    /// Instances left after culling, at each level of detail they were
    /// drawn at, the full one first.
    pub(crate) objects_at_level: [Count; DETAIL_LEVEL_COUNT],
    /// Instances left after culling that faded between two levels.
    pub(crate) objects_fading: Count,
    /// Instances in view left out because they looked too small.
    pub(crate) objects_vanished: Count,
}

/// The point and spot lights of the frames of a flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LightCounts {
    /// Immobile lights in the scene.
    pub(crate) immobile: Count,
    /// Moving lights.
    pub(crate) moving: Count,
    /// Lights in view each frame drew.
    pub(crate) visible: Count,
    /// Lights in view left out of a frame that held no more.
    pub(crate) left_out: Count,
    /// What the graphics card counted of the light grid; nothing when it
    /// counted no frame.
    pub(crate) grid: Option<LightGridCounts>,
    /// Which lights cast a shadow, and what their shadow maps took.
    pub(crate) shadows: LightShadowCounts,
    /// Lights that bounced through the probes of indirect light.
    pub(crate) bouncing: Count,
    /// Lights around the camera that did not, a frame holding no more.
    pub(crate) bouncing_left_out: Count,
    /// Lights left out of full cells of the probes, one per light and cell;
    /// nothing when the graphics card counted no frame.
    pub(crate) bouncing_left_out_of_cells: Option<Count>,
}

/// The shadows of the point and spot lights of the frames of a flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LightShadowCounts {
    /// Priority lights in view.
    pub(crate) priority_in_view: Count,
    /// Of which those that cast a shadow.
    pub(crate) priority_shadowed: Count,
    /// Other lights in view that cast a shadow.
    pub(crate) others_in_view: Count,
    /// Of which those that cast it, the nearest.
    pub(crate) others_shadowed: Count,
    /// Of which those left without, beyond their reserve.
    pub(crate) others_unshadowed: Count,
    /// Immobile lights whose kept shadow a frame read as it was.
    pub(crate) kept_reused: Count,
    /// Immobile lights whose kept shadow a frame drew again.
    pub(crate) kept_redrawn: Count,
}

/// What the graphics card counted of the light grid, over the frames of a
/// flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LightGridCounts {
    /// The most lights that touched one cell.
    pub(crate) most_in_cell: Count,
    /// Lights left out of cells that had no room for them.
    pub(crate) left_out_of_cells: Count,
}

impl LightCounts {
    /// Works the counts out from the frames of a flight.
    fn of(frames: &[MeasuredFrame]) -> Self {
        let count = |read: fn(LightFigures) -> u64| {
            Count::of(frames.iter().map(move |frame| read(frame.figures.lights)))
        };
        let counted = || frames.iter().filter_map(|frame| frame.figures.lights.grid);
        let grid_count = |read: fn(LightGridFigures) -> u64| Count::of(counted().map(read));
        let bouncing = |read: fn(&IndirectLightFigures) -> u64| {
            Count::of(
                frames
                    .iter()
                    .map(move |frame| read(&frame.figures.indirect_light)),
            )
        };
        let left_out_of_cells = || {
            frames
                .iter()
                .filter_map(|frame| frame.figures.indirect_light.lamps_left_out_of_cells)
        };
        Self {
            immobile: count(|lights| lights.immobile),
            moving: count(|lights| lights.moving),
            visible: count(|lights| lights.visible),
            left_out: count(|lights| lights.left_out),
            grid: counted().next().map(|_| LightGridCounts {
                most_in_cell: grid_count(|grid| grid.most_in_cell),
                left_out_of_cells: grid_count(|grid| grid.left_out_of_cells),
            }),
            shadows: LightShadowCounts::of(frames),
            bouncing: bouncing(|probes| probes.lamps),
            bouncing_left_out: bouncing(|probes| probes.lamps_left_out),
            bouncing_left_out_of_cells: left_out_of_cells()
                .next()
                .map(|_| Count::of(left_out_of_cells())),
        }
    }
}

impl LightShadowCounts {
    /// Works the counts out from the frames of a flight.
    fn of(frames: &[MeasuredFrame]) -> Self {
        let count = |read: fn(LightShadowFigures) -> u64| {
            Count::of(
                frames
                    .iter()
                    .map(move |frame| read(frame.figures.lights.shadows)),
            )
        };
        Self {
            priority_in_view: count(|shadows| shadows.priority_in_view),
            priority_shadowed: count(|shadows| shadows.priority_shadowed),
            others_in_view: count(|shadows| shadows.others_in_view),
            others_shadowed: count(|shadows| shadows.others_shadowed),
            others_unshadowed: count(|shadows| shadows.others_unshadowed),
            kept_reused: count(|shadows| shadows.kept_reused),
            kept_redrawn: count(|shadows| shadows.kept_redrawn),
        }
    }
}

impl CullingCounts {
    /// Works the counts out from the frames the graphics card counted;
    /// nothing when it counted none.
    fn of(frames: &[MeasuredFrame]) -> Option<Self> {
        let counted = || frames.iter().filter_map(|frame| frame.figures.culling);
        counted().next()?;
        let count = |read: fn(CullingFigures) -> u64| Count::of(counted().map(read));
        Some(Self {
            objects_left: count(|culling| culling.objects_left),
            clusters_out_of_view: count(|culling| culling.clusters_out_of_view),
            clusters_facing_away: count(|culling| culling.clusters_facing_away),
            clusters_hidden: count(|culling| culling.clusters_hidden),
            clusters_drawn: count(|culling| culling.clusters_drawn),
            triangles_drawn: count(|culling| culling.triangles_drawn),
            objects_at_level: std::array::from_fn(|level| {
                Count::of(counted().map(|culling| culling.objects_at_level[level]))
            }),
            objects_fading: count(|culling| culling.objects_fading),
            objects_vanished: count(|culling| culling.objects_vanished),
        })
    }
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
            objects: frames.iter().map(|frame| frame.figures.objects).max()?,
            clusters: frames.iter().map(|frame| frame.figures.clusters).max()?,
            triangles: frames.iter().map(|frame| frame.figures.triangles).max()?,
            culling: CullingCounts::of(frames),
            draw_calls: Count::of(frames.iter().map(|frame| frame.figures.draw_calls)),
            lights: LightCounts::of(frames),
            pass_times: PassTimes::mean(frames.iter().filter_map(|frame| frame.figures.pass_times)),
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
    /// How the renderer draws, in a few words.
    pub(crate) renderer: &'static str,
    /// The graphics card and its driver.
    pub(crate) device: DeviceInfo,
    /// Size of the drawn image, in pixels.
    pub(crate) resolution: SurfaceSize,
    /// The moment of the world it was replayed at.
    pub(crate) time: WorldTime,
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
         Renderer: {renderer}\n\
         Graphics card: {card}\n\
         Driver: {driver}\n\
         Resolution: {width} x {height}\n\
         World time: {time} (local solar time)\n\
         Presentation: not waiting for the display\n\
         \n\
         Frame time, mean: {mean:.3} ms\n\
         Frame time, worst: {worst:.3} ms\n\
         Frame time, worst without the slowest 1 %: {worst_without:.3} ms\n\
         Video memory, peak: {memory:.1} MiB\n\
         Objects in the scene: {objects}\n\
         Clusters in the scene: {clusters}\n\
         Triangles in the scene: {triangles}\n\
         {culling}\
         Draw calls: {draw_calls}\n\
         {lights}\
         {passes}",
        flight = setting.flight.display(),
        time = clock_text(setting.time),
        renderer = setting.renderer,
        objects = figures.objects,
        clusters = figures.clusters,
        triangles = figures.triangles,
        culling = culling_text(figures.culling.as_ref()),
        draw_calls = figures.draw_calls.text(),
        lights = lights_text(&figures.lights),
        passes = passes_text(figures.pass_times.as_ref()),
        frames = figures.frame_count,
        scene = setting.scene,
        card = setting.device.name,
        driver = setting.device.driver,
        mean = milliseconds(figures.mean_time),
        worst = milliseconds(figures.worst_time),
        worst_without = milliseconds(figures.worst_time_without_slowest),
        memory = as_f64(figures.peak_memory) / BYTES_PER_MEBIBYTE,
    );
    text
}

/// The lines of a report that say what the graphics card left out and drew.
fn culling_text(culling: Option<&CullingCounts>) -> String {
    let Some(culling) = culling else {
        return "Culling: not counted\n".to_owned();
    };
    // Levels no object was drawn at, beyond the last one used, are left
    // out; the full level always shows.
    let used = culling
        .objects_at_level
        .iter()
        .rposition(|count| count.peak > 0)
        .map_or(1, |last| last + 1);
    let mut levels = String::new();
    for (level, count) in culling.objects_at_level[..used].iter().enumerate() {
        let _ = writeln!(
            levels,
            "Objects drawn at level of detail {level}: {}",
            count.text()
        );
    }
    format!(
        "Objects left after culling: {}\n\
         Clusters culled, out of view: {}\n\
         Clusters culled, facing away: {}\n\
         Clusters culled, hidden: {}\n\
         Clusters drawn: {}\n\
         Triangles drawn: {}\n\
         {levels}\
         Objects fading between two levels: {}\n\
         Objects left out as too small: {}\n\
         (Counted by the graphics card and read back a few frames late: the first view of\n\
         the flight stands in for its last few.)\n",
        culling.objects_left.text(),
        culling.clusters_out_of_view.text(),
        culling.clusters_facing_away.text(),
        culling.clusters_hidden.text(),
        culling.clusters_drawn.text(),
        culling.triangles_drawn.text(),
        culling.objects_fading.text(),
        culling.objects_vanished.text(),
    )
}

/// The lines of a report that say how many point and spot lights the
/// frames had and what became of them.
fn lights_text(lights: &LightCounts) -> String {
    let grid = lights.grid.map_or_else(
        || "Light grid: not counted\n".to_owned(),
        |grid| {
            format!(
                "Most lights touching one cell of the light grid: {}\n\
                 Lights left out of full cells of the light grid: {}\n",
                grid.most_in_cell.text(),
                grid.left_out_of_cells.text(),
            )
        },
    );
    let bouncing_cells = lights
        .bouncing_left_out_of_cells
        .map_or_else(String::new, |count| {
            format!(
                "Lights left out of full cells of the probes: {}\n",
                count.text()
            )
        });
    let shadows = &lights.shadows;
    format!(
        "Point and spot lights in the scene, immobile: {}\n\
         Point and spot lights in the scene, moving: {}\n\
         Point and spot lights in view: {}\n\
         Point and spot lights in view left out of a full frame: {}\n\
         {grid}\
         Priority lights in view: {}\n\
         Priority lights in view with a shadow: {}\n\
         Other lights in view that cast a shadow: {}\n\
         Other lights in view with a shadow: {}\n\
         Other lights in view left without a shadow: {}\n\
         Kept shadows of immobile lights reused: {}\n\
         Kept shadows of immobile lights drawn again: {}\n\
         Lights that bounce through the probes: {}\n\
         Lights that do not bounce, left out of a full frame: {}\n\
         {bouncing_cells}",
        lights.immobile.text(),
        lights.moving.text(),
        lights.visible.text(),
        lights.left_out.text(),
        shadows.priority_in_view.text(),
        shadows.priority_shadowed.text(),
        shadows.others_in_view.text(),
        shadows.others_shadowed.text(),
        shadows.others_unshadowed.text(),
        shadows.kept_reused.text(),
        shadows.kept_redrawn.text(),
        lights.bouncing.text(),
        lights.bouncing_left_out.text(),
    )
}

/// The lines of a report that say what the graphics card took over the
/// passes it timed.
fn passes_text(times: Option<&PassTimes>) -> String {
    let Some(times) = times else {
        return "Time of the passes on the graphics card: not measured\n".to_owned();
    };
    format!(
        "Shadows of the sun and the moon on the graphics card, mean: {:.3} ms \
         (of which the far cascade {:.3} ms)\n\
         Shadows of point and spot lights on the graphics card, mean: {:.3} ms\n\
         Sky occlusion on the graphics card, mean: {:.3} ms\n\
         Probes of indirect light on the graphics card, mean: {:.3} ms\n\
         Top-level acceleration structure on the graphics card, mean: {:.3} ms\n\
         Light grid on the graphics card, mean: {:.3} ms\n\
         Lighting pass on the graphics card, mean: {:.3} ms\n\
         Temporal anti-aliasing on the graphics card, mean: {:.3} ms\n",
        times.shadows,
        times.far_cascade,
        times.light_shadows,
        times.sky_occlusion,
        times.probes,
        times.top_level,
        times.light_grid,
        times.lighting,
        times.temporal_aa,
    )
}

/// Where the report of a flight replayed at `time` is written: under the
/// directory of the reports, named after the file of the flight, and the
/// hour when it is not that of the reference images.
pub(crate) fn report_path(flight: &Path, time: WorldTime) -> PathBuf {
    let mut name = flight
        .file_stem()
        .map_or_else(|| "flight".into(), ToOwned::to_owned);
    // A flight replayed at another hour than the reference images keeps
    // the report of the afternoon.
    if time != FIXED_AFTERNOON {
        let (hours, minutes) = hours_and_minutes(time.hour);
        name.push(format!("{AT_HOUR}{hours:02}{minutes:02}"));
    }
    Path::new(REPORT_DIRECTORY)
        .join(name)
        .with_extension(REPORT_EXTENSION)
}

/// Writes a report where the reports of its flight go, replacing the
/// previous one, and says where.
pub(crate) fn write_report(setting: &Setting, figures: &Figures) -> Result<PathBuf, io::Error> {
    let path = report_path(&setting.flight, setting.time);
    fs::create_dir_all(REPORT_DIRECTORY)?;
    fs::write(&path, report_text(setting, figures))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use coriolis_render::FrameFigures;

    use super::*;

    /// Two hundred frames: number n lasts n tenths of a millisecond, draws
    /// n triangles a thousand times over in n draw calls, out of a scene of
    /// a million, and holds n mebibytes. They are measured out of order.
    fn frames() -> Vec<MeasuredFrame> {
        (1..=200_u32)
            .map(|number| (number * 77) % 200 + 1)
            .map(|number| MeasuredFrame {
                time: Duration::from_micros(100) * number,
                figures: FrameFigures {
                    draw_calls: u64::from(number),
                    objects: 5000,
                    clusters: 20_000,
                    triangles: 1_000_000,
                    culling: Some(CullingFigures {
                        objects_left: u64::from(number) * 2,
                        clusters_out_of_view: 20_000 - u64::from(number) * 18,
                        clusters_facing_away: u64::from(number) * 5,
                        clusters_hidden: u64::from(number) * 3,
                        clusters_drawn: u64::from(number) * 10,
                        triangles_drawn: u64::from(number) * 1000,
                        objects_at_level: [u64::from(number), u64::from(number), 0, 0, 0, 0, 0, 0],
                        objects_fading: u64::from(number % 3),
                        objects_vanished: 7,
                    }),
                    aimed_instance: None,
                    exposure: None,
                    pass_times: Some(PassTimes {
                        shadows: f64::from(number) * 0.01,
                        far_cascade: f64::from(number) * 0.002,
                        sky_occlusion: 0.3,
                        top_level: if number % 2 == 0 { 0.2 } else { 0.0 },
                        light_grid: 0.04,
                        light_shadows: 0.25,
                        temporal_aa: 0.12,
                        probes: 0.5,
                        lighting: 0.08,
                    }),
                    lights: LightFigures {
                        immobile: 12,
                        moving: u64::from(number % 2),
                        visible: 6,
                        left_out: 0,
                        grid: Some(LightGridFigures {
                            most_in_cell: u64::from(number % 5),
                            left_out_of_cells: 0,
                        }),
                        shadows: LightShadowFigures {
                            priority_in_view: 1,
                            priority_shadowed: 1,
                            others_in_view: 5,
                            others_shadowed: 4,
                            others_unshadowed: 1,
                            kept_reused: 3 + u64::from(number % 2),
                            kept_redrawn: 1 - u64::from(number % 2),
                        },
                    },
                    indirect_light: IndirectLightFigures {
                        lamps: 12,
                        lamps_left_out_of_cells: Some(u64::from(number % 2)),
                        ..IndirectLightFigures::default()
                    },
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
        assert_eq!(
            (figures.objects, figures.clusters, figures.triangles),
            (5000, 20_000, 1_000_000)
        );
        let culling = figures.culling.unwrap();
        assert_eq!(culling.triangles_drawn.peak, 200_000);
        assert!((culling.triangles_drawn.mean - 100_500.0).abs() < 1e-6);
        assert_eq!(culling.objects_left.peak, 400);
        assert_eq!(culling.objects_at_level[1].peak, 200);
        assert_eq!(culling.objects_at_level[2].peak, 0);
        assert_eq!(culling.objects_fading.peak, 2);
        assert_eq!(culling.objects_vanished.peak, 7);
        assert_eq!(culling.clusters_drawn.peak, 2000);
        assert_eq!(culling.clusters_facing_away.peak, 1000);
        assert_eq!(culling.clusters_hidden.peak, 600);
        assert_eq!(culling.clusters_out_of_view.peak, 20_000 - 18);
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
    fn frames_the_graphics_card_did_not_count_are_left_out_of_its_counts() {
        let mut frames = frames();
        // The first frames of a flight come back without counts.
        for frame in &mut frames[..2] {
            frame.figures.culling = None;
        }
        let counted: u64 = frames[2..]
            .iter()
            .map(|frame| frame.figures.draw_calls * 10)
            .sum();
        let culling = Figures::of(&frames).unwrap().culling.unwrap();
        assert!((culling.clusters_drawn.mean - as_f64(counted) / 198.0).abs() < 1e-9);

        for frame in &mut frames {
            frame.figures.culling = None;
            frame.figures.pass_times = None;
            frame.figures.lights.grid = None;
        }
        let figures = Figures::of(&frames).unwrap();
        assert_eq!(figures.culling, None);
        assert_eq!(figures.pass_times, None);
        assert_eq!(figures.lights.grid, None);
        let text = report_text(&setting(), &figures);
        assert!(text.contains("Culling: not counted"));
        assert!(text.contains("Light grid: not counted"));
        assert!(text.contains("Time of the passes on the graphics card: not measured"));
    }

    fn setting() -> Setting {
        Setting {
            flight: PathBuf::from("data/flights/district.ron"),
            scene: SampleScene::District,
            renderer: "some way of drawing",
            device: DeviceInfo {
                name: "Some Card 4070".to_owned(),
                driver: "Some Driver 566.14".to_owned(),
            },
            resolution: SurfaceSize {
                width: 1920,
                height: 1080,
            },
            time: FIXED_AFTERNOON,
        }
    }

    #[test]
    fn the_text_of_a_report_holds_every_field() {
        let setting = setting();
        let text = report_text(&setting, &Figures::of(&frames()).unwrap());
        for line in [
            "Flight: data/flights/district.ron (200 frames)",
            "Scene: district",
            &format!("Engine build: {ENGINE_BUILD}"),
            "Renderer: some way of drawing",
            "Graphics card: Some Card 4070",
            "Driver: Some Driver 566.14",
            "Resolution: 1920 x 1080",
            "Presentation: not waiting for the display",
            "Frame time, mean: 10.050 ms",
            "Frame time, worst: 20.000 ms",
            "Frame time, worst without the slowest 1 %: 19.800 ms",
            "Video memory, peak: 200.0 MiB",
            "Objects in the scene: 5000",
            "Clusters in the scene: 20000",
            "Triangles in the scene: 1000000",
            "Objects left after culling: mean 201, peak 400",
            "Clusters culled, out of view: mean 18191, peak 19982",
            "Clusters culled, facing away: mean 502, peak 1000",
            "Clusters culled, hidden: mean 302, peak 600",
            "Clusters drawn: mean 1005, peak 2000",
            "Triangles drawn: mean 100500, peak 200000",
            "Objects fading between two levels: mean 1, peak 2",
            "Objects left out as too small: mean 7, peak 7",
            "Draw calls: mean 100, peak 200",
            "Shadows of the sun and the moon on the graphics card, mean: 1.005 ms \
             (of which the far cascade 0.201 ms)",
            "Sky occlusion on the graphics card, mean: 0.300 ms",
            "Probes of indirect light on the graphics card, mean: 0.500 ms",
            "Lighting pass on the graphics card, mean: 0.080 ms",
            "Top-level acceleration structure on the graphics card, mean: 0.100 ms",
            "Light grid on the graphics card, mean: 0.040 ms",
            "Shadows of point and spot lights on the graphics card, mean: 0.250 ms",
            "Temporal anti-aliasing on the graphics card, mean: 0.120 ms",
            "Point and spot lights in the scene, immobile: mean 12, peak 12",
            "Point and spot lights in the scene, moving: mean 0, peak 1",
            "Point and spot lights in view: mean 6, peak 6",
            "Point and spot lights in view left out of a full frame: mean 0, peak 0",
            "Most lights touching one cell of the light grid: mean 2, peak 4",
            "Lights left out of full cells of the light grid: mean 0, peak 0",
            "Priority lights in view: mean 1, peak 1",
            "Priority lights in view with a shadow: mean 1, peak 1",
            "Other lights in view that cast a shadow: mean 5, peak 5",
            "Other lights in view with a shadow: mean 4, peak 4",
            "Other lights in view left without a shadow: mean 1, peak 1",
            "Kept shadows of immobile lights reused: mean 4, peak 4",
            "Kept shadows of immobile lights drawn again: mean 0, peak 1",
            "Lights that bounce through the probes: mean 12, peak 12",
            "Lights that do not bounce, left out of a full frame: mean 0, peak 0",
            "Lights left out of full cells of the probes: mean 0, peak 1",
        ] {
            assert!(
                text.lines().any(|found| found.starts_with(line)),
                "{line} is not in\n{text}"
            );
        }
        assert_eq!(
            report_path(&setting.flight, setting.time),
            Path::new("reports").join("district.txt")
        );
        let night = WorldTime {
            hour: 22.5,
            ..FIXED_AFTERNOON
        };
        assert_eq!(
            report_path(&setting.flight, night),
            Path::new("reports").join("district_at_2230.txt")
        );
        assert!(
            report_text(
                &Setting {
                    time: night,
                    ..setting
                },
                &Figures::of(&frames()).unwrap()
            )
            .contains("World time: 2026-08-21 22:30 (local solar time)")
        );
    }
}
