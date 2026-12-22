//! The measures of the probes of indirect light on the test ground's pair
//! of rooms, beside the measure of stability and in its report: how much
//! light the dark room gets at the foot of the wall the two rooms share,
//! against its middle and against the lit room, seen from the rooms and
//! from afar, under the sun of the view and a low one; and how fast the
//! light of the lit room follows its shutter.

use std::fmt::Write as _;
use std::time::Instant;

use coriolis_core::data::{InvalidValue, require, require_positive};
use coriolis_core::math::{Vec3, ViewAngles};
use coriolis_render::{FrameFigures, ProbeSample};
use coriolis_samples::{FloorPoint, TestGround};
use coriolis_sim::clock::{HOURS_PER_DAY, WorldTime};
use serde::Deserialize;

use super::ReferenceError;
use super::drawing::Drawer;
use super::stability::LUMA_WEIGHTS;
use super::views::ReferenceView;
use crate::app::Smoothing;

/// The shutter held open.
const OPEN: f32 = 0.0;

/// The shutter held closed.
const CLOSED: f32 = 1.0;

/// The names of the points the leak is measured at, in the order of
/// [`leak_points`].
const LEAK_POINT_NAMES: [&str; 4] = ["dark foot", "dark middle", "lit foot", "lit middle"];

/// Milliseconds in a second.
const MILLISECONDS_PER_SECOND: f64 = 1000.0;

/// The settings of the measures, a block of `data/stability.ron`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProbeMeasureRecord {
    /// The reference view of the pair of rooms the measures start from.
    pub(super) view: String,
    /// The hour of a low sun the leak is measured at too, besides the
    /// view's own.
    low_sun_hour: f64,
    /// How far north of the view's place the leak is measured from too, in
    /// metres: where coarser grids of probes hold the rooms.
    distances: Vec<f32>,
    /// Seconds the light follows the shutter, closed before it opens and
    /// open before it closes, and after each move.
    following_seconds: f64,
    /// The share of a change of light the time of reaction is measured to.
    reaction_share: f64,
}

impl ProbeMeasureRecord {
    /// Checks the values, each against what it may be.
    pub(super) fn validate(&self) -> Result<(), InvalidValue> {
        require(
            (0.0..HOURS_PER_DAY).contains(&self.low_sun_hour),
            "low_sun_hour",
            "be an hour from 0 to 24, the end excluded",
        )?;
        for distance in &self.distances {
            require_positive(*distance, "distances")?;
        }
        require(
            self.following_seconds.is_finite() && self.following_seconds > 0.0,
            "following_seconds",
            "be greater than zero",
        )?;
        require(
            self.reaction_share > 0.0 && self.reaction_share < 1.0,
            "reaction_share",
            "be a share above 0 and below 1",
        )
    }
}

/// The light of the probes at the points of the leak, measured once.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct LeakFigures {
    /// The hour of the world.
    hour: f64,
    /// How far north of the view's place the camera stood, in metres.
    distance: f32,
    /// The brightness of the light the probes give a white floor at each
    /// point, in nits, in the order of [`LEAK_POINT_NAMES`]; none where
    /// the frame did not measure it.
    brightness: Vec<Option<f64>>,
}

/// How the light of the middle of the lit room followed one move of the
/// shutter.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct ReactionFigures {
    /// Its brightness before the move, in nits.
    before: f64,
    /// Its brightness at the end of the measure, in nits.
    after: f64,
    /// Seconds from the move to the frame whose light first went the
    /// share of the way; none when it never did.
    seconds: Option<f64>,
    /// The mean time of a frame over the measure, in milliseconds.
    frame_milliseconds: f64,
    /// The mean time of the probes on the graphics card over the measure,
    /// in milliseconds; none when the card has no timestamps.
    probe_milliseconds: Option<f64>,
}

/// What the measures found.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct ProbeFigures {
    /// The leak, at each hour and from each distance.
    leaks: Vec<LeakFigures>,
    /// The shutter opening.
    opening: ReactionFigures,
    /// The shutter closing.
    closing: ReactionFigures,
}

/// The points of the floors of the pair of rooms the leak is measured at,
/// in the order of [`LEAK_POINT_NAMES`].
fn leak_points() -> Vec<ProbeSample> {
    let rooms = TestGround::generate().leak_rooms();
    [
        rooms.dark_wall_foot,
        rooms.dark_centre,
        rooms.lit_wall_foot,
        rooms.lit_centre,
    ]
    .iter()
    .map(sample)
    .collect()
}

/// The point of the middle of the lit room's floor, whose light follows the
/// shutter.
fn reaction_point() -> ProbeSample {
    sample(&TestGround::generate().leak_rooms().lit_centre)
}

/// `point` as a point the probes are measured at.
fn sample(point: &FloorPoint) -> ProbeSample {
    ProbeSample {
        position: point.position,
        normal: point.normal,
    }
}

/// The brightness of `light`, red, green and blue in nits.
fn brightness(light: Vec3) -> f64 {
    LUMA_WEIGHTS
        .iter()
        .zip(light.to_array())
        .map(|(weight, channel)| weight * f64::from(channel))
        .sum()
}

/// The brightness of each point `figures` measured, in their order.
fn measured(figures: &FrameFigures) -> Vec<f64> {
    let probes = &figures.indirect_light;
    probes.readings[..probes.reading_count.min(probes.readings.len())]
        .iter()
        .map(|reading| brightness(reading.light))
        .collect()
}

/// Seconds from a change to the first of `series`, seconds since the
/// change and brightness, that went `share` of the way from `before` to
/// `after`; none when none did, or when nothing changed.
fn reaction_seconds(series: &[(f64, f64)], (before, after): (f64, f64), share: f64) -> Option<f64> {
    let change = after - before;
    if change == 0.0 {
        return None;
    }
    series
        .iter()
        .find(|(_, value)| (value - before) / change >= share)
        .map(|(seconds, _)| *seconds)
}

/// `view` at `hour` of its day.
fn at_hour(view: &ReferenceView, hour: f64) -> ReferenceView {
    ReferenceView {
        time: WorldTime { hour, ..view.time },
        ..view.clone()
    }
}

/// What the frames of a stretch of [`follow`] measured.
struct Followed {
    /// Seconds since the start and brightness of each frame that measured
    /// the point, in nits.
    series: Vec<(f64, f64)>,
    /// The mean time of a frame, in milliseconds.
    frame_milliseconds: f64,
    /// The mean time of the probes on the graphics card, in milliseconds;
    /// none when the card has no timestamps.
    probe_milliseconds: Option<f64>,
}

/// Draws frames of `view` from its place for `seconds` of the clock, and
/// gives what they measured.
fn follow(
    drawer: &mut Drawer,
    view: &ReferenceView,
    seconds: f64,
) -> Result<Followed, ReferenceError> {
    let started = Instant::now();
    let mut series = Vec::new();
    let mut frames = 0_u32;
    let mut probe_times = Vec::new();
    while started.elapsed().as_secs_f64() < seconds {
        let figures = drawer.frame(view, (view.position, view.angles), Smoothing::On)?;
        frames += 1;
        if let Some(times) = figures.pass_times {
            probe_times.push(times.probes);
        }
        if let Some(value) = measured(&figures).first() {
            series.push((started.elapsed().as_secs_f64(), *value));
        }
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "frames of a measure stay far below 2^52"
    )]
    let probe_milliseconds = (!probe_times.is_empty())
        .then(|| probe_times.iter().sum::<f64>() / probe_times.len() as f64);
    Ok(Followed {
        series,
        frame_milliseconds: started.elapsed().as_secs_f64() * MILLISECONDS_PER_SECOND
            / f64::from(frames.max(1)),
        probe_milliseconds,
    })
}

impl ProbeMeasureRecord {
    /// Runs the measures from `view`, the view of the pair of rooms, and
    /// leaves `drawer` drawing as the reference images do.
    pub(super) fn measure(
        &self,
        drawer: &mut Drawer,
        view: &ReferenceView,
    ) -> Result<ProbeFigures, ReferenceError> {
        let figures = self.leaks(drawer, view).and_then(|leaks| {
            let (opening, closing) = self.reactions(drawer, view)?;
            Ok(ProbeFigures {
                leaks,
                opening,
                closing,
            })
        });
        drawer.follow_light_in_time(false);
        drawer.measure_probes_at(Vec::new());
        figures
    }

    /// The leak at each hour and from each distance, the probes settled as
    /// the reference images draw them and the shutter open.
    fn leaks(
        &self,
        drawer: &mut Drawer,
        view: &ReferenceView,
    ) -> Result<Vec<LeakFigures>, ReferenceError> {
        drawer.follow_light_in_time(false);
        drawer.measure_probes_at(leak_points());
        let north = Vec3::Y;
        let mut leaks = Vec::new();
        for hour in [view.time.hour, self.low_sun_hour] {
            let lit = at_hour(view, hour);
            for distance in std::iter::once(0.0).chain(self.distances.iter().copied()) {
                drawer.start(&lit);
                drawer.hold_shutter(OPEN);
                let place: (Vec3, ViewAngles) = (lit.position + north * distance, lit.angles);
                let figures = drawer.settle_from(&lit, place, Smoothing::On)?;
                let values = measured(&figures);
                leaks.push(LeakFigures {
                    hour,
                    distance,
                    brightness: (0..LEAK_POINT_NAMES.len())
                        .map(|point| values.get(point).copied())
                        .collect(),
                });
            }
        }
        Ok(leaks)
    }

    /// How the light of the lit room follows the shutter as it opens, then
    /// as it closes, the probes following changes as in game.
    fn reactions(
        &self,
        drawer: &mut Drawer,
        view: &ReferenceView,
    ) -> Result<(ReactionFigures, ReactionFigures), ReferenceError> {
        drawer.follow_light_in_time(true);
        drawer.measure_probes_at(vec![reaction_point()]);
        drawer.start(view);
        drawer.hold_shutter(CLOSED);
        let closed = follow(drawer, view, self.following_seconds)?;
        let mut before = closed.series.last().map_or(0.0, |(_, value)| *value);
        let mut reactions = [ReactionFigures::default(); 2];
        for (reaction, share) in reactions.iter_mut().zip([OPEN, CLOSED]) {
            drawer.hold_shutter(share);
            let followed = follow(drawer, view, self.following_seconds)?;
            let after = followed.series.last().map_or(before, |(_, value)| *value);
            *reaction = ReactionFigures {
                before,
                after,
                seconds: reaction_seconds(&followed.series, (before, after), self.reaction_share),
                frame_milliseconds: followed.frame_milliseconds,
                probe_milliseconds: followed.probe_milliseconds,
            };
            before = after;
        }
        let [opening, closing] = reactions;
        Ok((opening, closing))
    }

    /// The text of the measures, for the report of stability.
    pub(super) fn report_text(&self, figures: &ProbeFigures) -> String {
        let mut text = String::new();
        // Writing to a String cannot fail.
        let _ = writeln!(
            text,
            "\nIndirect light, from the view {}: the brightness of the light the probes give a \
             white floor, in nits, at the foot of the common wall and in the middle of each room \
             of the pair, the shutter open, the probes settled as the reference images draw them; \
             the camera at the view's place, then north of it.",
            self.view
        );
        let mut heading = format!("{:>6} {:>9}", "hour", "distance");
        for name in LEAK_POINT_NAMES {
            let _ = write!(heading, " {name:>12}");
        }
        let _ = writeln!(
            text,
            "{heading} {:>14} {:>14}",
            "dark foot/mid", "dark/lit foot"
        );
        for leak in &figures.leaks {
            let mut line = format!("{:>6.2} {:>7.0} m", leak.hour, leak.distance);
            for value in &leak.brightness {
                match value {
                    Some(value) => {
                        let _ = write!(line, " {value:>12.4}");
                    }
                    None => {
                        let _ = write!(line, " {:>12}", "-");
                    }
                }
            }
            let ratio =
                |of: usize, to: usize| match (leak.brightness.get(of), leak.brightness.get(to)) {
                    (Some(Some(of)), Some(Some(to))) if *to > 0.0 => format!("{:.3}", of / to),
                    _ => "-".to_owned(),
                };
            let _ = writeln!(line, " {:>14} {:>14}", ratio(0, 1), ratio(0, 2));
            text.push_str(&line);
        }
        let _ = writeln!(
            text,
            "\nReaction of the light of the middle of the lit room to its shutter, the probes \
             following changes as in game: the time it takes to go {:.0} % of the way to its new \
             value, read back a couple of frames late; brightness before and after in nits; \
             mean time of a frame and of the probes on the graphics card while it follows.",
            self.reaction_share * 100.0
        );
        let _ = writeln!(
            text,
            "{:<8} {:>10} {:>10} {:>10} {:>10} {:>10}",
            "shutter", "seconds", "before", "after", "frame ms", "probes ms"
        );
        for (name, reaction) in [("opens", figures.opening), ("closes", figures.closing)] {
            let seconds = reaction
                .seconds
                .map_or_else(|| "-".to_owned(), |seconds| format!("{seconds:.3}"));
            let probes = reaction
                .probe_milliseconds
                .map_or_else(|| "-".to_owned(), |time| format!("{time:.3}"));
            let _ = writeln!(
                text,
                "{name:<8} {seconds:>10} {:>10.4} {:>10.4} {:>10.3} {probes:>10}",
                reaction.before, reaction.after, reaction.frame_milliseconds
            );
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reaction_is_the_first_frame_past_the_share_of_the_way() {
        let series = [(0.1, 1.0), (0.5, 5.0), (0.9, 9.5), (1.3, 10.0)];
        assert_eq!(reaction_seconds(&series, (0.0, 10.0), 0.9), Some(0.9));
        // Darkening works the same way down.
        let down = [(0.2, 8.0), (0.6, 2.0), (1.0, 0.5)];
        assert_eq!(reaction_seconds(&down, (10.0, 0.0), 0.9), Some(1.0));
        assert_eq!(reaction_seconds(&down, (10.0, 10.0), 0.9), None);
        assert_eq!(reaction_seconds(&[(0.1, 1.0)], (0.0, 10.0), 0.9), None);
    }

    #[test]
    fn brightness_weighs_the_channels_as_rec_709() {
        assert!((brightness(Vec3::ONE) - 1.0).abs() < 1e-6);
        assert!((brightness(Vec3::Y) - LUMA_WEIGHTS[1]).abs() < 1e-6);
    }

    #[test]
    fn the_leak_is_measured_on_the_floors_of_both_rooms() {
        let rooms = TestGround::generate().leak_rooms();
        let inside = |room: coriolis_core::math::Aabb, point: &ProbeSample| {
            point.position.cmpge(room.min()).all() && point.position.cmple(room.max()).all()
        };
        let points = leak_points();
        assert_eq!(points.len(), LEAK_POINT_NAMES.len());
        for point in &points[..2] {
            assert!(inside(rooms.dark_room, point), "{point:?}");
        }
        for point in &points[2..] {
            assert!(inside(rooms.lit_room, point), "{point:?}");
        }
        assert!(points.iter().all(|point| point.normal == Vec3::Z));
        assert_eq!(reaction_point().position, rooms.lit_centre.position);
    }
}
