//! Camera flights: the path of what is seen through a scene, on foot
//! through the eyes of the character or from the free camera, recorded
//! sample by sample, written to a data file and replayed one sample per
//! frame.
//!
//! A replay goes through the same views frame after frame whatever the
//! speed of the machine: that is what makes two reports of the same flight
//! comparable.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use coriolis_core::data::{DataError, InvalidValue, Record, load_record, require};
use coriolis_core::math::{Vec3, ViewAngles};
use coriolis_render::{DebugView, FrameFigures};
use coriolis_samples::SampleScene;
use serde::Deserialize;
use thiserror::Error;

/// Where recorded flights are written, relative to the directory the client
/// is started in.
const FLIGHT_DIRECTORY: &str = "data/flights";

/// What ends the name of the file a recording is written to, after the name
/// of its scene. Git ignores these files: a recording becomes a supplied
/// flight once it is renamed.
const RECORDING_SUFFIX: &str = "_recorded.ron";

/// Number of frames drawn from the first view of a flight before measuring
/// starts, so that what the first frames of a program cost is left out.
pub(crate) const WARM_UP_FRAMES: usize = 120;

/// Coordinate beyond which a sample is not a place of a scene, in metres.
const FARTHEST_COORDINATE: f32 = 100_000.0;

/// A view of a flight as its file holds it: the position of the camera, X,
/// Y then Z in metres, then its yaw and its pitch in radians.
type StoredSample = (f32, f32, f32, f32, f32);

/// One view of a flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FlightSample {
    /// Where the camera is.
    pub(crate) position: Vec3,
    /// Where it looks.
    pub(crate) view: ViewAngles,
}

impl FlightSample {
    fn stored(self) -> StoredSample {
        let Vec3 { x, y, z } = self.position;
        (x, y, z, self.view.yaw(), self.view.pitch())
    }

    fn from_stored((x, y, z, yaw, pitch): StoredSample) -> Self {
        Self {
            position: Vec3::new(x, y, z),
            view: ViewAngles::new(yaw, pitch),
        }
    }
}

/// A flight as its data file holds it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct FlightRecord {
    /// Name of the scene the flight goes through.
    scene: String,
    /// Name of what the scene is drawn as when the flight is replayed:
    /// normal when the file does not say.
    #[serde(default)]
    view: Option<String>,
    /// The views, one per frame in which the simulation advanced when
    /// recorded, and one per frame when replayed.
    samples: Vec<StoredSample>,
}

impl Record for FlightRecord {
    fn validate(&self) -> Result<(), InvalidValue> {
        require(
            SampleScene::from_name(&self.scene).is_some(),
            "scene",
            &format!("be {}", SampleScene::names()),
        )?;
        require(
            self.view
                .as_deref()
                .is_none_or(|view| DebugView::from_name(view).is_some()),
            "view",
            &format!("be {}", DebugView::ALL.map(DebugView::name).join(" or ")),
        )?;
        require(
            !self.samples.is_empty(),
            "samples",
            "hold at least one view",
        )?;
        let is_a_view = |(x, y, z, yaw, pitch): &StoredSample| {
            [x, y, z]
                .into_iter()
                .all(|coordinate| coordinate.abs() <= FARTHEST_COORDINATE)
                && yaw.is_finite()
                && pitch.is_finite()
        };
        require(
            self.samples.iter().all(is_a_view),
            "samples",
            "hold places of the scene and angles",
        )
    }
}

/// Reason a flight could not be read or written.
#[derive(Debug, Error)]
pub(crate) enum FlightError {
    /// Its file cannot be read or does not hold a flight.
    #[error("the flight cannot be replayed: {0}")]
    Unreadable(#[from] DataError),
    /// Its file cannot be written.
    #[error("the flight could not be written to {}: {error}", path.display())]
    Unwritable {
        /// The file.
        path: PathBuf,
        /// What the operating system answered.
        error: io::Error,
    },
}

/// The path of a camera through a scene.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Flight {
    scene: SampleScene,
    view: DebugView,
    samples: Vec<FlightSample>,
}

impl Flight {
    /// Reads a flight from its data file.
    pub(crate) fn load(path: &Path) -> Result<Self, FlightError> {
        Ok(Self::from_record(load_record(path)?))
    }

    fn from_record(record: FlightRecord) -> Self {
        Self {
            // A record that passed validation names a scene.
            scene: SampleScene::from_name(&record.scene).unwrap_or_default(),
            // A record that passed validation names a view or none.
            view: record
                .view
                .as_deref()
                .and_then(DebugView::from_name)
                .unwrap_or_default(),
            samples: record
                .samples
                .into_iter()
                .map(FlightSample::from_stored)
                .collect(),
        }
    }

    /// The scene the flight goes through.
    pub(crate) fn scene(&self) -> SampleScene {
        self.scene
    }

    /// What the scene is drawn as when the flight is replayed. A recorded
    /// flight is replayed as the scene is; a file written by hand can ask
    /// for another view, to capture it.
    pub(crate) fn view(&self) -> DebugView {
        self.view
    }

    /// The flight as the text of its data file.
    fn text(&self) -> String {
        let mut text = format!(
            "// A camera flight through the {scene} scene, replayed with\n\
             // --replay <this file>. One view per line and per replayed frame:\n\
             // (X, Y, Z, yaw, pitch), in metres and radians.\n\
             (\n    scene: \"{scene}\",\n    samples: [\n",
            scene = self.scene
        );
        for sample in &self.samples {
            // Writing to a string cannot fail.
            let _ = writeln!(text, "        {:?},", sample.stored());
        }
        text.push_str("    ],\n)\n");
        text
    }

    /// Writes the flight where recordings of its scene go, replacing the
    /// previous one, and says where.
    pub(crate) fn write(&self) -> Result<PathBuf, FlightError> {
        let path = Path::new(FLIGHT_DIRECTORY).join(format!("{}{RECORDING_SUFFIX}", self.scene));
        let written =
            fs::create_dir_all(FLIGHT_DIRECTORY).and_then(|()| fs::write(&path, self.text()));
        match written {
            Ok(()) => Ok(path),
            Err(error) => Err(FlightError::Unwritable { path, error }),
        }
    }
}

/// A flight being recorded.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FlightRecorder {
    scene: SampleScene,
    samples: Vec<FlightSample>,
}

impl FlightRecorder {
    /// Starts recording a flight through `scene`.
    pub(crate) fn new(scene: SampleScene) -> Self {
        Self {
            scene,
            samples: Vec::new(),
        }
    }

    /// A frame was drawn from this view after `steps` simulation steps.
    /// It joins the flight when the simulation advanced: views are then
    /// recorded at the rate of the simulation however fast frames are
    /// drawn, and a replay moves at the pace of the recording.
    pub(crate) fn record_frame(&mut self, steps: u32, sample: FlightSample) {
        if steps > 0 {
            self.samples.push(sample);
        }
    }

    /// Number of views recorded so far.
    pub(crate) fn len(&self) -> usize {
        self.samples.len()
    }

    /// The flight recorded; nothing when no step ran meanwhile.
    pub(crate) fn finish(self) -> Option<Flight> {
        (!self.samples.is_empty()).then_some(Flight {
            scene: self.scene,
            view: DebugView::Normal,
            samples: self.samples,
        })
    }
}

/// What one measured frame of a replay took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MeasuredFrame {
    /// Time from the start of the frame to the start of the next.
    pub(crate) time: Duration,
    /// What the renderer said drawing took when it was drawn. What the
    /// graphics card counted comes back a few frames late: that part is of
    /// a frame drawn shortly before.
    pub(crate) figures: FrameFigures,
    /// Graphics memory the renderer held once it was drawn, in bytes.
    pub(crate) memory: u64,
}

/// What a replay asks of the frame that starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ReplayStep {
    /// Draw this view.
    Draw(FlightSample),
    /// Every view was drawn and measured.
    Finished,
}

/// A flight being replayed: one view per frame, after warm-up frames that
/// show the first view and are not measured.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Replay {
    flight: Flight,
    warm_up_left: usize,
    /// Where the next view to draw is in the flight.
    next: usize,
    /// Whether the frame being drawn is measured.
    is_measuring: bool,
    /// What the latest measured frame drew, until its duration is known.
    drawn: Option<(FrameFigures, u64)>,
    measured: Vec<MeasuredFrame>,
}

impl Replay {
    /// Prepares to replay `flight`.
    pub(crate) fn new(flight: Flight) -> Self {
        Self {
            measured: Vec::with_capacity(flight.samples.len()),
            flight,
            warm_up_left: WARM_UP_FRAMES,
            next: 0,
            is_measuring: false,
            drawn: None,
        }
    }

    /// The flight replayed.
    pub(crate) fn flight(&self) -> &Flight {
        &self.flight
    }

    /// A frame starts, `previous_frame` after the one before it started:
    /// says which view it draws.
    pub(crate) fn advance(&mut self, previous_frame: Duration) -> ReplayStep {
        if let Some((figures, memory)) = self.drawn.take() {
            self.measured.push(MeasuredFrame {
                time: previous_frame,
                figures,
                memory,
            });
        }
        self.is_measuring = self.warm_up_left == 0;
        let index = if self.is_measuring {
            self.next += 1;
            self.next - 1
        } else {
            self.warm_up_left -= 1;
            0
        };
        self.flight
            .samples
            .get(index)
            .map_or(ReplayStep::Finished, |sample| ReplayStep::Draw(*sample))
    }

    /// The frame that started last was drawn: this is what it took.
    pub(crate) fn note_drawn(&mut self, figures: FrameFigures, memory: u64) {
        if self.is_measuring {
            self.drawn = Some((figures, memory));
        }
    }

    /// The measured frames so far, in the order of the flight.
    pub(crate) fn measured(&self) -> &[MeasuredFrame] {
        &self.measured
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::parse_record;

    use super::*;

    fn sample(number: u8) -> FlightSample {
        let along = f32::from(number);
        FlightSample {
            position: Vec3::new(along * 0.1, -142.5 + along / 3.0, 1.7),
            view: ViewAngles::new(along * 0.01 - 1.0, -0.2),
        }
    }

    fn flight(sample_count: u8) -> Flight {
        let mut recorder = FlightRecorder::new(SampleScene::District);
        for number in 0..sample_count {
            recorder.record_frame(1, sample(number));
        }
        assert_eq!(recorder.len(), usize::from(sample_count));
        recorder.finish().unwrap()
    }

    fn read(text: &str) -> Result<Flight, DataError> {
        parse_record(text).map(Flight::from_record)
    }

    #[test]
    fn a_recorded_flight_reads_back_to_the_same_views() {
        let recorded = flight(200);
        let text = recorded.text();
        assert_eq!(read(&text).unwrap(), recorded);
        assert_eq!(recorded.scene(), SampleScene::District);
        assert_eq!(recorded.view(), DebugView::Normal);
        assert_eq!(recorded.samples[7], sample(7));
        // One view per line.
        let view_lines = text.lines().filter(|line| line.ends_with("),"));
        assert_eq!(view_lines.count(), 200);
    }

    #[test]
    fn the_supplied_flight_of_the_district_is_a_flight_of_the_district() {
        /// No view goes under the ground, or farther from the middle of the
        /// district than the ground around it reaches.
        const GROUND_REACH: f32 = 170.0;
        let supplied = read(include_str!("../../../data/flights/district.ron")).unwrap();
        assert_eq!(supplied.scene(), SampleScene::District);
        assert!(supplied.samples.len() > 1000);
        for sample in &supplied.samples {
            let Vec3 { x, y, z } = sample.position;
            assert!(
                x.abs() < GROUND_REACH && y.abs() < GROUND_REACH && z > 1.0,
                "{sample:?}"
            );
        }
    }

    #[test]
    fn a_flight_file_can_ask_for_the_view_it_is_replayed_in() {
        let good = flight(3).text();
        for view in DebugView::ALL {
            let asked = good.replace(
                "samples:",
                &format!("view: Some(\"{}\"), samples:", view.name()),
            );
            assert_eq!(read(&asked).unwrap().view(), view);
        }
        let unknown = good.replace("samples:", "view: Some(\"wireframe\"), samples:");
        let Err(DataError::OutOfRange { field, .. }) = read(&unknown) else {
            panic!("{unknown} should be refused");
        };
        assert_eq!(field, "view");
    }

    #[test]
    fn a_recording_during_which_no_step_ran_is_no_flight() {
        let mut recorder = FlightRecorder::new(SampleScene::TestGround);
        recorder.record_frame(0, sample(0));
        assert_eq!(recorder.finish(), None);
    }

    #[test]
    fn a_view_is_recorded_for_each_frame_in_which_the_simulation_advanced() {
        // A screen faster than the simulation draws frames between two
        // steps, and a slow frame catches up several steps at once.
        let mut recorder = FlightRecorder::new(SampleScene::District);
        for (steps, number) in [(1, 0), (0, 1), (0, 2), (1, 3), (2, 4), (0, 5)] {
            recorder.record_frame(steps, sample(number));
        }
        let flight = recorder.finish().unwrap();
        assert_eq!(flight.samples, [sample(0), sample(3), sample(4)]);
    }

    #[test]
    fn a_damaged_file_is_an_error_that_says_what_is_wrong() {
        let good = flight(3).text();
        let cut = &good[..good.len() / 2];
        assert!(matches!(read(cut), Err(DataError::Syntax { .. })));
        for (damaged, field) in [
            (good.replace("district", "nowhere"), "scene"),
            (good.replace("-0.2)", "NaN)"), "samples"),
            (good.replace("1.7,", "1.7e9,"), "samples"),
            ("(scene: \"district\", samples: [])".to_owned(), "samples"),
        ] {
            assert_ne!(damaged, good);
            let Err(DataError::OutOfRange { field: found, .. }) = read(&damaged) else {
                panic!("{damaged} should be refused");
            };
            assert_eq!(found, field);
        }
        assert!(matches!(
            Flight::load(Path::new("data/flights/no_such_flight.ron")),
            Err(FlightError::Unreadable(DataError::Unreadable { .. }))
        ));
    }

    #[test]
    fn a_replay_draws_each_view_once_in_order_after_the_warm_up() {
        const FRAME: Duration = Duration::from_millis(4);
        let recorded = flight(50);
        let mut replay = Replay::new(recorded.clone());
        assert_eq!(replay.flight(), &recorded);
        let mut frame_count = 0_u32;
        let mut drawn = Vec::new();
        loop {
            // Each frame lasts as many times FRAME as its number, so that a
            // measure given to the wrong frame shows.
            let step = replay.advance(FRAME * frame_count);
            frame_count += 1;
            let ReplayStep::Draw(view) = step else {
                break;
            };
            drawn.push(view);
            replay.note_drawn(
                FrameFigures {
                    draw_calls: u64::from(frame_count),
                    triangles: 1000,
                    ..FrameFigures::default()
                },
                u64::from(frame_count) * 10,
            );
        }
        let (warm_up, flown) = drawn.split_at(WARM_UP_FRAMES);
        assert!(warm_up.iter().all(|view| *view == sample(0)));
        assert_eq!(flown, recorded.samples);

        // Only the views of the flight are measured, each with the time
        // until the next frame started.
        let measured = replay.measured();
        assert_eq!(measured.len(), 50);
        for (measure, frame) in measured.iter().zip(WARM_UP_FRAMES + 1..) {
            let frame = u32::try_from(frame).unwrap();
            assert_eq!(measure.time, FRAME * frame);
            assert_eq!(measure.figures.draw_calls, u64::from(frame));
            assert_eq!(measure.memory, u64::from(frame) * 10);
        }
        // A finished replay stays finished and measures nothing more.
        assert_eq!(replay.advance(FRAME), ReplayStep::Finished);
        assert_eq!(replay.measured().len(), 50);
    }
}
