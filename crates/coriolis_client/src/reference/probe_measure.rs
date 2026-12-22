//! The measures of the probes of indirect light on the test ground's pair
//! of rooms, beside the measure of stability and in its report: how much
//! light the dark room gets at the foot of the wall the two rooms share,
//! against its middle and against the lit room, seen from the rooms and
//! from afar, under the sun of the view and a low one, then at night with a
//! lamp lit in the lit room; how fast the light of the lit room follows its
//! shutter; and how far the light a mobile lamp bounces in the dark room
//! trails behind the lamp, switched, moved at once and carried across the
//! room at a walk.

use std::fmt::Write as _;
use std::time::Instant;

use coriolis_core::content::{LightColour, LightSettings, LightShape, Mobility, PlacedLight};
use coriolis_core::data::{InvalidValue, require, require_positive};
use coriolis_core::math::{Mat4, Vec3, ViewAngles};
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

/// The colour of the lamp the measures carry, in kelvins: a house bulb.
const LAMP_TEMPERATURE: f32 = 2_700.0;

/// How far the lamp reaches, in metres: across both rooms.
const LAMP_REACH: f32 = 20.0;

/// How far from the walls across the dark room the lamp turns back, in
/// metres: a lamp in the hand of someone walking up to them.
const LAMP_WALL_DISTANCE: f32 = 0.5;

/// Between two delays tried when the light is matched to where the lamp
/// was, in seconds.
const DELAY_STEP: f64 = 0.01;

/// How many times the lamp crosses the room before the light it bounces is
/// matched to its path: there and back once, until it repeats.
const CROSSINGS_LEFT_OUT: f64 = 2.0;

/// The least change of light that is measured, in nits: below it, what the
/// probes read is their own noise, far under what a lamp bounces.
const LEAST_CHANGE: f64 = 0.01;

/// Milliseconds in a second.
const MILLISECONDS_PER_SECOND: f64 = 1000.0;

/// The lamp the measures carry, a block of `data/stability.ron`: it is on no
/// map.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct LampRecord {
    /// The hour of the night it is lit at.
    hour: f64,
    /// Its light, in lumens.
    lumens: f32,
    /// Its height above the floor, in metres.
    height: f32,
    /// How fast it is carried across the dark room, in metres per second.
    speed: f32,
    /// How many times it crosses the room, there and back counting two.
    crossings: u32,
    /// At how many places of its way the light of a lamp that stays is
    /// measured, to match the light of the carried one to.
    stations: u32,
}

impl LampRecord {
    fn validate(&self) -> Result<(), InvalidValue> {
        require(
            (0.0..HOURS_PER_DAY).contains(&self.hour),
            "lamp.hour",
            "be an hour from 0 to 24, the end excluded",
        )?;
        require_positive(self.lumens, "lamp.lumens")?;
        require_positive(self.height, "lamp.height")?;
        require_positive(self.speed, "lamp.speed")?;
        require(
            f64::from(self.crossings) > CROSSINGS_LEFT_OUT,
            "lamp.crossings",
            &format!("be more than the {CROSSINGS_LEFT_OUT} left out"),
        )?;
        require(self.stations >= 2, "lamp.stations", "be 2 or more")
    }

    /// The lamp shining at `position`.
    fn at(&self, position: Vec3) -> PlacedLight {
        LightSettings {
            name: None,
            shape: LightShape::Point,
            position: position.into(),
            rotation: (0.0, 0.0, 0.0),
            lumens: self.lumens,
            colour: LightColour::Temperature(LAMP_TEMPERATURE),
            attenuation_radius: LAMP_REACH,
            casts_shadow: true,
            mobility: Mobility::Mobile,
            priority: false,
            switch: None,
            glow: None,
            on: true,
        }
        .placed(Mat4::IDENTITY)
    }

    /// The lamp `share` of its way across the dark room, from beside its
    /// far wall at 0 to beside the wall the rooms share, above the point
    /// that is measured, at 1.
    fn on_its_way(&self, share: f32) -> PlacedLight {
        let (far, near) = lamp_way();
        self.at(far.lerp(near, share) + Vec3::Z * self.height)
    }

    /// The lamp in the middle of the lit room.
    fn in_the_lit_room(&self) -> PlacedLight {
        self.at(TestGround::generate().leak_rooms().lit_centre.position + Vec3::Z * self.height)
    }

    /// Seconds the lamp takes to cross the room.
    fn crossing_seconds(&self) -> f64 {
        let (far, near) = lamp_way();
        f64::from(far.distance(near)) / f64::from(self.speed)
    }

    /// Where the lamp is `seconds` after it set off, as a share of its way:
    /// to and fro at a steady pace.
    fn share_at(&self, seconds: f64) -> f64 {
        let turn = (seconds.max(0.0) / self.crossing_seconds()).rem_euclid(2.0);
        1.0 - (1.0 - turn).abs()
    }
}

/// The two ends of the way of the lamp across the dark room, on its floor.
fn lamp_way() -> (Vec3, Vec3) {
    let rooms = TestGround::generate().leak_rooms();
    let centre = rooms.dark_centre.position;
    (
        Vec3::new(rooms.dark_room.max().x - LAMP_WALL_DISTANCE, centre.y, 0.0),
        Vec3::new(rooms.dark_room.min().x + LAMP_WALL_DISTANCE, centre.y, 0.0),
    )
}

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
    /// The lamp of the measures at night.
    lamp: LampRecord,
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
        )?;
        self.lamp.validate()
    }
}

/// The light of the probes at the points of the leak, measured once.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct LeakFigures {
    /// The hour of the world.
    hour: f64,
    /// How far north of the view's place the camera stood, in metres.
    distance: f32,
    /// Whether a lamp shone in the middle of the lit room.
    lamp: bool,
    /// The brightness of the light the probes give a white floor at each
    /// point, in nits, in the order of [`LEAK_POINT_NAMES`]; none where
    /// the frame did not measure it.
    brightness: Vec<Option<f64>>,
}

/// How the light of a point followed one change.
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

/// How the light a lamp bounces followed it, carried across the dark room.
#[derive(Debug, Clone, Copy, PartialEq)]
struct TrailFigures {
    /// Seconds the light is behind the lamp: the delay at which it best
    /// matches the light of a lamp that stays where the carried one was;
    /// none when the light does not change along the way.
    seconds: Option<f64>,
    /// How much of the change of light of a lamp that stays at each place
    /// the carried lamp shows, 1 for all of it.
    swing: Option<f64>,
}

/// What the measures found.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ProbeFigures {
    /// The leak, at each hour and from each distance, then at night
    /// without and with the lamp.
    leaks: Vec<LeakFigures>,
    /// The light of the lit room as the shutter moves, each move named.
    shutter: Vec<(&'static str, ReactionFigures)>,
    /// The light of the dark room as the lamp is switched and moved.
    lamp: Vec<(&'static str, ReactionFigures)>,
    /// The light of the dark room as the lamp is carried across it.
    trail: TrailFigures,
}

/// What a measure changes between two frames.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Change {
    /// The shutter held this share closed.
    Shutter(f32),
    /// The lamp held at this share of its way, or out.
    Lamp(Option<f32>),
}

/// The moves of the shutter measured, from closed.
const SHUTTER_CHANGES: [(&str, Change); 2] = [
    ("shutter opens", Change::Shutter(OPEN)),
    ("shutter closes", Change::Shutter(CLOSED)),
];

/// The changes of the lamp measured, from out: lit above the point, moved
/// at once to the far end of the room, moved back, put out.
const LAMP_CHANGES: [(&str, Change); 4] = [
    ("lamp lights", Change::Lamp(Some(1.0))),
    ("lamp jumps away", Change::Lamp(Some(0.0))),
    ("lamp jumps back", Change::Lamp(Some(1.0))),
    ("lamp goes out", Change::Lamp(None)),
];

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

/// The point of the dark room's floor whose light follows the lamp: at the
/// foot of the wall the rooms share, under one end of its way. What is
/// measured there is the light of the probes, which leaves out what the
/// lamp gives directly.
fn lamp_point() -> ProbeSample {
    sample(&TestGround::generate().leak_rooms().dark_wall_foot)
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
/// `after`; none when none did, or when it changed less than is measured.
fn reaction_seconds(series: &[(f64, f64)], (before, after): (f64, f64), share: f64) -> Option<f64> {
    let change = after - before;
    if change.abs() < LEAST_CHANGE {
        return None;
    }
    series
        .iter()
        .find(|(_, value)| (value - before) / change >= share)
        .map(|(seconds, _)| *seconds)
}

/// A share of the way of the lamp in the precision the world is placed in.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a share from 0 to 1, to a tenth of a millionth"
)]
fn narrowed(share: f64) -> f32 {
    share as f32
}

/// The value `share` along `curve`, values evenly spaced from 0 to 1, in a
/// straight line between two of them.
fn along(curve: &[f64], share: f64) -> f64 {
    let Some(last) = curve.len().checked_sub(1) else {
        return 0.0;
    };
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a place among a few dozen values, held within them"
    )]
    let (from, rest) = {
        let place = share.clamp(0.0, 1.0) * last as f64;
        let from = (place as usize).min(last);
        (from, place - from as f64)
    };
    let to = (from + 1).min(last);
    curve[from] + (curve[to] - curve[from]) * rest
}

/// How alike two series of the same length vary, from -1 to 1 (Pearson's
/// correlation), and how much the first varies against the second; none
/// when either does not vary.
fn likeness(pairs: &[(f64, f64)]) -> Option<(f64, f64)> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "frames of a measure stay far below 2^52"
    )]
    let count = pairs.len() as f64;
    let sum = |of: &dyn Fn(&(f64, f64)) -> f64| pairs.iter().map(of).sum::<f64>();
    let (mean, other_mean) = (sum(&|pair| pair.0) / count, sum(&|pair| pair.1) / count);
    let spread = sum(&|pair| (pair.0 - mean).powi(2));
    let other_spread = sum(&|pair| (pair.1 - other_mean).powi(2));
    let together = sum(&|pair| (pair.0 - mean) * (pair.1 - other_mean));
    (spread > 0.0 && other_spread > 0.0).then(|| {
        (
            together / (spread * other_spread).sqrt(),
            (spread / other_spread).sqrt(),
        )
    })
}

/// How far `series`, seconds and brightness, is behind `expected`, the
/// brightness it would have at each second without delay: the delay, up to
/// `longest`, at which the two vary most alike, whatever their size; none
/// when either changes less than is measured.
fn trail(series: &[(f64, f64)], expected: impl Fn(f64) -> f64, longest: f64) -> TrailFigures {
    let changes = |value: &dyn Fn(&(f64, f64)) -> f64| {
        let (least, most) = series.iter().map(value).fold(
            (f64::INFINITY, f64::NEG_INFINITY),
            |(least, most), value| (least.min(value), most.max(value)),
        );
        most - least >= LEAST_CHANGE
    };
    if !(changes(&|(_, value)| *value) && changes(&|(seconds, _)| expected(*seconds))) {
        return TrailFigures {
            seconds: None,
            swing: None,
        };
    }
    let mut best: Option<(f64, f64, f64)> = None;
    let mut delay = 0.0;
    while delay <= longest {
        let pairs: Vec<(f64, f64)> = series
            .iter()
            .map(|(seconds, value)| (*value, expected(seconds - delay)))
            .collect();
        if let Some((alike, swing)) = likeness(&pairs)
            && best.is_none_or(|(most, _, _)| alike > most)
        {
            best = Some((alike, delay, swing));
        }
        delay += DELAY_STEP;
    }
    TrailFigures {
        seconds: best.map(|(_, delay, _)| delay),
        swing: best.map(|(_, _, swing)| swing),
    }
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

/// Draws frames of `view` from its place for `seconds` of the clock, each
/// after `prepare` is told the seconds since the start, and gives what they
/// measured.
fn follow(
    drawer: &mut Drawer,
    view: &ReferenceView,
    seconds: f64,
    mut prepare: impl FnMut(&mut Drawer, f64),
) -> Result<Followed, ReferenceError> {
    let started = Instant::now();
    let mut series = Vec::new();
    let mut frames = 0_u32;
    let mut probe_times = Vec::new();
    while started.elapsed().as_secs_f64() < seconds {
        prepare(drawer, started.elapsed().as_secs_f64());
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
        let figures = self.run(drawer, view);
        drawer.hold_lamp(None);
        drawer.follow_light_in_time(false);
        drawer.measure_probes_at(Vec::new());
        figures
    }

    /// Runs the measures one after the other.
    fn run(
        &self,
        drawer: &mut Drawer,
        view: &ReferenceView,
    ) -> Result<ProbeFigures, ReferenceError> {
        let night = at_hour(view, self.lamp.hour);
        Ok(ProbeFigures {
            leaks: self.leaks(drawer, view)?,
            shutter: self.reactions(
                drawer,
                view,
                reaction_point(),
                Change::Shutter(CLOSED),
                &SHUTTER_CHANGES,
            )?,
            lamp: self.reactions(
                drawer,
                &night,
                lamp_point(),
                Change::Lamp(None),
                &LAMP_CHANGES,
            )?,
            trail: self.trail_of_the_lamp(drawer, &night)?,
        })
    }

    /// The leak at each hour and from each distance, then at night without
    /// and with the lamp in the lit room, the probes settled as the
    /// reference images draw them and the shutter open.
    fn leaks(
        &self,
        drawer: &mut Drawer,
        view: &ReferenceView,
    ) -> Result<Vec<LeakFigures>, ReferenceError> {
        drawer.follow_light_in_time(false);
        drawer.measure_probes_at(leak_points());
        let north = Vec3::Y;
        let mut leaks = Vec::new();
        for (hour, lamp) in [
            (view.time.hour, false),
            (self.low_sun_hour, false),
            (self.lamp.hour, false),
            (self.lamp.hour, true),
        ] {
            let lit = at_hour(view, hour);
            drawer.hold_lamp(lamp.then(|| self.lamp.in_the_lit_room()));
            for distance in std::iter::once(0.0).chain(self.distances.iter().copied()) {
                drawer.start(&lit);
                drawer.hold_shutter(OPEN);
                let place: (Vec3, ViewAngles) = (lit.position + north * distance, lit.angles);
                let figures = drawer.settle_from(&lit, place, Smoothing::On)?;
                let values = measured(&figures);
                leaks.push(LeakFigures {
                    hour,
                    distance,
                    lamp,
                    brightness: (0..LEAK_POINT_NAMES.len())
                        .map(|point| values.get(point).copied())
                        .collect(),
                });
            }
        }
        drawer.hold_lamp(None);
        Ok(leaks)
    }

    /// Makes `change` from the next frame on.
    fn apply(&self, drawer: &mut Drawer, change: Change) {
        match change {
            Change::Shutter(share) => drawer.hold_shutter(share),
            Change::Lamp(share) => {
                drawer.hold_lamp(share.map(|share| self.lamp.on_its_way(share)));
            }
        }
    }

    /// How the light of `point` follows each of `changes`, named, one after
    /// the other from `first`, the probes following changes as in game.
    fn reactions(
        &self,
        drawer: &mut Drawer,
        view: &ReferenceView,
        point: ProbeSample,
        first: Change,
        changes: &[(&'static str, Change)],
    ) -> Result<Vec<(&'static str, ReactionFigures)>, ReferenceError> {
        drawer.follow_light_in_time(true);
        drawer.measure_probes_at(vec![point]);
        drawer.start(view);
        self.apply(drawer, first);
        let held = follow(drawer, view, self.following_seconds, |_, _| {})?;
        let mut before = held.series.last().map_or(0.0, |(_, value)| *value);
        let mut reactions = Vec::with_capacity(changes.len());
        for (name, change) in changes {
            self.apply(drawer, *change);
            let followed = follow(drawer, view, self.following_seconds, |_, _| {})?;
            let after = followed.series.last().map_or(before, |(_, value)| *value);
            reactions.push((
                *name,
                ReactionFigures {
                    before,
                    after,
                    seconds: reaction_seconds(
                        &followed.series,
                        (before, after),
                        self.reaction_share,
                    ),
                    frame_milliseconds: followed.frame_milliseconds,
                    probe_milliseconds: followed.probe_milliseconds,
                },
            ));
            before = after;
        }
        Ok(reactions)
    }

    /// How far the light of the dark room trails behind the lamp carried
    /// across it: the light of a lamp that stays, the probes settled, is
    /// measured at places along the way first; the light of the carried
    /// one, the probes following changes as in game, is then matched to it.
    fn trail_of_the_lamp(
        &self,
        drawer: &mut Drawer,
        view: &ReferenceView,
    ) -> Result<TrailFigures, ReferenceError> {
        drawer.measure_probes_at(vec![lamp_point()]);
        drawer.follow_light_in_time(false);
        let mut settled = Vec::new();
        for station in 0..self.lamp.stations {
            let share = f64::from(station) / f64::from(self.lamp.stations - 1);
            self.apply(drawer, Change::Lamp(Some(narrowed(share))));
            let figures = drawer.settle_from(view, (view.position, view.angles), Smoothing::On)?;
            settled.push(measured(&figures).first().copied().unwrap_or(0.0));
        }
        drawer.follow_light_in_time(true);
        self.apply(drawer, Change::Lamp(Some(0.0)));
        drawer.start(view);
        follow(drawer, view, self.following_seconds, |_, _| {})?;
        let crossing = self.lamp.crossing_seconds();
        let followed = follow(
            drawer,
            view,
            crossing * f64::from(self.lamp.crossings),
            |drawer, seconds| {
                let share = narrowed(self.lamp.share_at(seconds));
                self.apply(drawer, Change::Lamp(Some(share)));
            },
        )?;
        let kept: Vec<(f64, f64)> = followed
            .series
            .into_iter()
            .filter(|(seconds, _)| *seconds >= crossing * CROSSINGS_LEFT_OUT)
            .collect();
        Ok(trail(
            &kept,
            |seconds| along(&settled, self.lamp.share_at(seconds)),
            crossing,
        ))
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
             the camera at the view's place, then north of it. At {:.2} at night, \
             without and with a lamp of {:.0} lm in the middle of the lit room.",
            self.view, self.lamp.hour, self.lamp.lumens
        );
        let mut heading = format!("{:>6} {:>4} {:>9}", "hour", "lamp", "distance");
        for name in LEAK_POINT_NAMES {
            let _ = write!(heading, " {name:>12}");
        }
        let _ = writeln!(
            text,
            "{heading} {:>14} {:>14}",
            "dark foot/mid", "dark/lit foot"
        );
        for leak in &figures.leaks {
            let lamp = if leak.lamp { "lit" } else { "-" };
            let mut line = format!("{:>6.2} {lamp:>4} {:>7.0} m", leak.hour, leak.distance);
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
            "\nReaction of the light the probes give the middle of the lit room to its shutter, and \
             the foot of the common wall in the dark room to a lamp of {:.0} lm at {:.2} at night, \
             lit above it, moved at once to the far end of the room and back, then put out, the \
             probes following changes as in game: the time the light takes to go {:.0} % of the \
             way to its new value, read back a couple of frames late; brightness before and after \
             in nits; mean time of a frame and of the probes on the graphics card while it \
             follows.",
            self.lamp.lumens,
            self.lamp.hour,
            self.reaction_share * 100.0
        );
        let _ = writeln!(
            text,
            "{:<16} {:>10} {:>10} {:>10} {:>10} {:>10}",
            "change", "seconds", "before", "after", "frame ms", "probes ms"
        );
        for (name, reaction) in figures.shutter.iter().chain(&figures.lamp) {
            let seconds = reaction
                .seconds
                .map_or_else(|| "-".to_owned(), |seconds| format!("{seconds:.3}"));
            let probes = reaction
                .probe_milliseconds
                .map_or_else(|| "-".to_owned(), |time| format!("{time:.3}"));
            let _ = writeln!(
                text,
                "{name:<16} {seconds:>10} {:>10.4} {:>10.4} {:>10.3} {probes:>10}",
                reaction.before, reaction.after, reaction.frame_milliseconds
            );
        }
        let _ = writeln!(
            text,
            "\nThe same lamp carried to and fro across the dark room at {:.1} m/s: how far the \
             light it bounces at the foot of the common wall is behind it, matched to the settled \
             light of a lamp that stays at each place, and the share of the change of that light \
             it shows.",
            self.lamp.speed
        );
        let _ = match figures.trail {
            TrailFigures {
                seconds: Some(seconds),
                swing: Some(swing),
            } => writeln!(
                text,
                "behind by {seconds:.2} s, {:.2} m; {:.0} % of the change",
                seconds * f64::from(self.lamp.speed),
                swing * 100.0
            ),
            _ => writeln!(text, "the light does not change along the way"),
        };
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
        assert_eq!(reaction_seconds(&down, (0.0, 1e-5), 0.9), None);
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

    fn lamp() -> LampRecord {
        LampRecord {
            hour: 22.0,
            lumens: 800.0,
            height: 1.5,
            speed: 1.4,
            crossings: 6,
            stations: 13,
        }
    }

    #[test]
    fn the_lamp_walks_to_and_fro_across_the_dark_room() {
        let lamp = lamp();
        let rooms = TestGround::generate().leak_rooms();
        let crossing = lamp.crossing_seconds();
        // 5 m at a walk.
        assert!((crossing - 5.0 / 1.4).abs() < 1e-3, "{crossing}");
        for (crossings, share) in [(0.0, 0.0), (0.5, 0.5), (1.0, 1.0), (1.5, 0.5), (3.0, 1.0)] {
            assert!((lamp.share_at(crossings * crossing) - share).abs() < 1e-9);
        }
        for share in [0.0, 0.5, 1.0] {
            let placed = lamp.on_its_way(share);
            assert!((placed.position.z - 1.5).abs() < 1e-6);
            assert!(placed.position.cmpgt(rooms.dark_room.min()).all());
            assert!(placed.position.cmplt(rooms.dark_room.max()).all());
        }
        // Its way ends above the point measured, near the common wall.
        let point = lamp_point().position;
        assert_eq!(point, rooms.dark_wall_foot.position);
        let near = lamp.on_its_way(1.0).position.truncate();
        let far = lamp.on_its_way(0.0).position.truncate();
        assert!(near.distance(point.truncate()) < 0.5);
        assert!(far.distance(point.truncate()) > 4.5);
        let in_lit = lamp.in_the_lit_room().position;
        assert!(
            in_lit.cmpgt(rooms.lit_room.min()).all() && in_lit.cmplt(rooms.lit_room.max()).all()
        );
    }

    #[test]
    fn the_trail_finds_the_delay_of_a_dimmed_and_late_light() {
        let lamp = lamp();
        let curve = [1.0, 2.0, 4.0, 9.0, 20.0];
        let expected = |seconds: f64| along(&curve, lamp.share_at(seconds));
        let crossing = lamp.crossing_seconds();
        let series: Vec<(f64, f64)> = (0..3_000_u32)
            .map(|frame| {
                let seconds = 2.0 * crossing + f64::from(frame) * 0.005;
                (seconds, 3.0 + 0.5 * expected(seconds - 0.8))
            })
            .collect();
        let found = trail(&series, expected, crossing);
        assert!((found.seconds.unwrap() - 0.8).abs() < 0.02, "{found:?}");
        assert!((found.swing.unwrap() - 0.5).abs() < 0.02, "{found:?}");
        // A light that does not change trails behind nothing.
        let flat: Vec<(f64, f64)> = series.iter().map(|(seconds, _)| (*seconds, 1.0)).collect();
        assert_eq!(trail(&flat, expected, crossing).seconds, None);
        assert_eq!(trail(&series, |_| 1.0, crossing).seconds, None);
        // Nor does the noise of probes no lamp lights.
        let noise = |seconds: f64| 1e-5 * expected(seconds);
        assert_eq!(trail(&series, noise, crossing).seconds, None);
    }

    #[test]
    fn a_value_along_a_curve_lies_between_its_neighbours() {
        let curve = [1.0, 3.0, 7.0];
        for (share, value) in [(0.0, 1.0), (0.25, 2.0), (0.5, 3.0), (0.75, 5.0), (1.0, 7.0)] {
            assert!((along(&curve, share) - value).abs() < 1e-9, "{share}");
        }
        assert!((along(&curve, 2.0) - 7.0).abs() < 1e-9);
        assert!(along(&[], 0.5).abs() < 1e-9);
    }
}
