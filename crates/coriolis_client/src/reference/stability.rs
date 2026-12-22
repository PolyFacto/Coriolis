//! The measure of stability: how much the picture of some reference views
//! changes from one frame to the next under a still camera, and how grainy
//! flat surfaces are while the camera moves slowly, with the temporal
//! anti-aliasing on and off. It fails nothing: its figures compare a
//! branch before and after a change. Its report and some of its pictures
//! are written under `reports/stability/`.

use std::fmt::Write as _;
use std::path::Path;

use coriolis_core::data::{InvalidValue, Record, load_record, require};
use coriolis_core::image::Image;
use coriolis_core::math::{Vec3, ViewAngles};
use coriolis_render::TEMPORAL_CYCLE;
use serde::Deserialize;

use super::drawing::{Drawer, visit_views};
use super::probe_measure::{ProbeFigures, ProbeMeasureRecord};
use super::record::today;
use super::views::{ReferenceView, ReferenceViews};
use super::{ReferenceError, fresh_folder, write_file, write_png};
use crate::app::Smoothing;

/// The file of the measure's settings, relative to the directory the
/// client is started in.
pub(crate) const STABILITY_FILE: &str = "data/stability.ron";

/// Where the report and its pictures are written. Git ignores it; each run
/// empties it first.
const STABILITY_FOLDER: &str = "reports/stability";

/// The name of the report in its folder.
const REPORT_FILE: &str = "report.txt";

/// The weights of red, green and blue in the brightness of a pixel, as
/// Rec. 709 gives them.
pub(super) const LUMA_WEIGHTS: [f64; 3] = [0.2126, 0.7152, 0.0722];

/// Bytes of one pixel of a picture: red, green, blue and alpha.
const PIXEL_BYTES: usize = 4;

/// The colour channels of a pixel, alpha left out.
const COLOUR_CHANNELS: usize = 3;

/// A share written as a percentage.
const PERCENT: f64 = 100.0;

/// Both states of the temporal anti-aliasing, in the order they are
/// measured and shown.
const SMOOTHINGS: [Smoothing; 2] = [Smoothing::On, Smoothing::Off];

/// A slow move of the camera as the file writes it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveRecord {
    /// The reference view it starts from, settled as the reference images
    /// draw it.
    view: String,
    /// How far the camera travels from the view's place over the move, in
    /// metres: X east, Y north, Z up.
    travel: (f32, f32, f32),
    /// How far it turns over the move, in radians: above 0 towards the
    /// west.
    turn: f32,
    /// How many frames the move lasts.
    frames: u32,
}

/// The values of `data/stability.ron`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct StabilityRecord {
    /// How many frames are measured after a still view has settled.
    still_frames: u32,
    /// How much a channel of a pixel, from 0 to 255, must change from one
    /// frame to the next for the pixel to count as changed; each level is
    /// counted apart.
    change_levels: Vec<u8>,
    /// The side of the square, in pixels, over which the picture is
    /// blurred to tell its grain.
    grain_window: u32,
    /// How far from its blur, in levels of 255, a pixel's brightness may
    /// be before it counts as an edge rather than grain.
    edge_levels: u8,
    /// The reference views measured under a still camera.
    still_views: Vec<String>,
    /// The slow moves of the camera.
    moves: Vec<MoveRecord>,
    /// The measures of the probes of indirect light.
    probes: ProbeMeasureRecord,
}

impl Record for StabilityRecord {
    fn validate(&self) -> Result<(), InvalidValue> {
        require(
            self.still_frames > 0 && self.still_frames.is_multiple_of(TEMPORAL_CYCLE),
            "still_frames",
            &format!(
                "be a multiple of the cycle of the temporal anti-aliasing, {TEMPORAL_CYCLE}, so \
                 that the last frame is drawn at the point of the cycle of the settled one"
            ),
        )?;
        require(
            !self.change_levels.is_empty(),
            "change_levels",
            "list at least one level",
        )?;
        require(
            self.grain_window >= 3 && self.grain_window % 2 == 1,
            "grain_window",
            "be an odd number of pixels, 3 or more, so that the square has a middle",
        )?;
        require(self.edge_levels > 0, "edge_levels", "be greater than zero")?;
        require(
            !self.still_views.is_empty() || !self.moves.is_empty(),
            "still_views",
            "name a view, or moves be given",
        )?;
        self.probes.validate()?;
        for travel in &self.moves {
            let (x, y, z) = travel.travel;
            require(
                [x, y, z, travel.turn].iter().all(|value| value.is_finite()),
                "moves",
                &format!("travel and turn by numbers, from the view {}", travel.view),
            )?;
            require(
                travel.frames >= 2,
                "moves",
                &format!("last at least 2 frames, from the view {}", travel.view),
            )?;
        }
        Ok(())
    }
}

/// The mean and the worst of a series of figures.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Spread {
    mean: f64,
    worst: f64,
}

impl Spread {
    /// The spread of `figures`, 0 for none.
    fn of(figures: &[f64]) -> Self {
        let worst = figures.iter().copied().fold(0.0, f64::max);
        let mean = if figures.is_empty() {
            0.0
        } else {
            figures.iter().sum::<f64>() / to_f64(figures.len())
        };
        Self { mean, worst }
    }
}

/// `count` as a float. Counts of pixels and frames stay far below the
/// integers a float holds exactly.
#[expect(
    clippy::cast_precision_loss,
    reason = "counts of pixels and frames stay far below 2^52"
)]
fn to_f64(count: usize) -> f64 {
    count as f64
}

/// The share of pixels of which a colour channel differs by more than
/// `level` between `before` and `after`, two pictures of one size.
fn changed_share(before: &Image, after: &Image, level: u8) -> f64 {
    let pixels = before.pixels().chunks_exact(PIXEL_BYTES);
    let total = pixels.len();
    let changed = pixels
        .zip(after.pixels().chunks_exact(PIXEL_BYTES))
        .filter(|(first, second)| {
            first[..COLOUR_CHANNELS]
                .iter()
                .zip(&second[..COLOUR_CHANNELS])
                .any(|(a, b)| a.abs_diff(*b) > level)
        })
        .count();
    if total == 0 {
        0.0
    } else {
        to_f64(changed) / to_f64(total)
    }
}

/// Where a picture flickers: for each pixel, how many times it changed
/// from one frame to the next.
struct Flicker {
    width: u32,
    height: u32,
    changes: Vec<u32>,
    frames: u32,
}

impl Flicker {
    /// Nothing counted yet over pictures the size of `image`.
    fn new(image: &Image) -> Self {
        Self {
            width: image.width(),
            height: image.height(),
            changes: vec![0; image.pixels().len() / PIXEL_BYTES],
            frames: 0,
        }
    }

    /// Counts the pixels of which a colour channel changed by more than
    /// `level` from `before` to `after`.
    fn count(&mut self, before: &Image, after: &Image, level: u8) {
        let pairs = before
            .pixels()
            .chunks_exact(PIXEL_BYTES)
            .zip(after.pixels().chunks_exact(PIXEL_BYTES));
        for ((first, second), changes) in pairs.zip(&mut self.changes) {
            if first[..COLOUR_CHANNELS]
                .iter()
                .zip(&second[..COLOUR_CHANNELS])
                .any(|(a, b)| a.abs_diff(*b) > level)
            {
                *changes += 1;
            }
        }
        self.frames += 1;
    }

    /// A picture of where it flickered: black where a pixel never changed,
    /// white where it changed at every frame.
    fn picture(&self) -> Image {
        let frames = self.frames.max(1);
        let width = usize::try_from(self.width).unwrap_or(0);
        Image::from_fn(self.width, self.height, |x, y| {
            let place = usize::try_from(y).unwrap_or(0) * width + usize::try_from(x).unwrap_or(0);
            let changes = self.changes.get(place).copied().unwrap_or(0);
            let level = u8::try_from(changes * u32::from(u8::MAX) / frames).unwrap_or(u8::MAX);
            [level, level, level, u8::MAX]
        })
    }
}

/// The brightness of each pixel of `image`, from 0 to 255, row by row.
fn brightness(image: &Image) -> Vec<f64> {
    image
        .pixels()
        .chunks_exact(PIXEL_BYTES)
        .map(|pixel| {
            pixel[..COLOUR_CHANNELS]
                .iter()
                .zip(LUMA_WEIGHTS)
                .map(|(channel, weight)| f64::from(*channel) * weight)
                .sum()
        })
        .collect()
}

/// The mean of `values`, a picture `width` wide, over the square of side
/// `window` around each pixel, cut by the edges of the picture.
fn box_blur(values: &[f64], width: usize, window: usize) -> Vec<f64> {
    if width == 0 {
        return Vec::new();
    }
    let height = values.len() / width;
    // Sums of every rectangle from the top left corner, one row and one
    // column wider than the picture.
    let stride = width + 1;
    let mut sums = vec![0.0; stride * (height + 1)];
    for y in 0..height {
        let mut row = 0.0;
        for x in 0..width {
            row += values[y * width + x];
            sums[(y + 1) * stride + x + 1] = sums[y * stride + x + 1] + row;
        }
    }
    let half = window / 2;
    let mut blurred = Vec::with_capacity(values.len());
    for y in 0..height {
        let (top, bottom) = (y.saturating_sub(half), (y + half + 1).min(height));
        for x in 0..width {
            let (left, right) = (x.saturating_sub(half), (x + half + 1).min(width));
            let sum = sums[bottom * stride + right]
                - sums[top * stride + right]
                - sums[bottom * stride + left]
                + sums[top * stride + left];
            blurred.push(sum / to_f64((bottom - top) * (right - left)));
        }
    }
    blurred
}

/// How grainy the flat surfaces of `image` are: the mean distance, in
/// levels of 255, of each pixel's brightness from its blur over a square
/// of side `window`, over the pixels within `edge_levels` of it, those
/// beyond being edges.
fn grain(image: &Image, window: usize, edge_levels: u8) -> f64 {
    let values = brightness(image);
    let width = usize::try_from(image.width()).unwrap_or(0);
    let deviations: Vec<f64> = values
        .iter()
        .zip(box_blur(&values, width, window))
        .map(|(value, blurred)| (value - blurred).abs())
        .filter(|deviation| *deviation <= f64::from(edge_levels))
        .collect();
    Spread::of(&deviations).mean
}

/// What a still view came to, with the anti-aliasing in one state.
struct StillFigures {
    smoothing: Smoothing,
    /// For each level of change, how many pixels changed by more from one
    /// frame to the next.
    changes: Vec<Spread>,
    /// For each level of change, how many pixels changed by more from the
    /// settled picture to the last: a picture still settling. With a
    /// number of frames that is a multiple of the cycle of the temporal
    /// anti-aliasing, both are drawn at the same point of the cycle.
    drift: Vec<f64>,
    /// The grain of its settled picture.
    grain: f64,
}

/// What a move came to, with the anti-aliasing in one state.
struct MoveFigures {
    smoothing: Smoothing,
    frames: u32,
    /// The grain of each of its frames.
    grain: Spread,
}

/// What was measured of one view.
#[derive(Default)]
struct ViewFigures {
    still: Vec<StillFigures>,
    moves: Vec<MoveFigures>,
    probes: Option<ProbeFigures>,
}

/// The settings of the measure, with the views they name.
struct Measure<'a> {
    record: StabilityRecord,
    views: &'a ReferenceViews,
    folder: &'a Path,
}

impl Measure<'_> {
    fn window(&self) -> usize {
        usize::try_from(self.record.grain_window).unwrap_or(usize::MAX)
    }

    /// Draws `view` settled, then frames from the same place, and counts
    /// what changes from one frame to the next.
    fn still(
        &self,
        drawer: &mut Drawer,
        view: &ReferenceView,
        smoothing: Smoothing,
    ) -> Result<StillFigures, ReferenceError> {
        drawer.settle(view, smoothing)?;
        let settled = drawer.picture()?;
        write_png(
            &self
                .folder
                .join(format!("{}.{}.png", view.name, smoothing_name(smoothing))),
            &settled,
        )?;
        let levels = &self.record.change_levels;
        let mut shares = vec![Vec::new(); levels.len()];
        let mut flicker = Flicker::new(&settled);
        let mut previous = settled.clone();
        for _ in 0..self.record.still_frames {
            drawer.frame(view, (view.position, view.angles), smoothing)?;
            let next = drawer.picture()?;
            for (level, figures) in levels.iter().zip(&mut shares) {
                figures.push(changed_share(&previous, &next, *level));
            }
            if let Some(level) = levels.first() {
                flicker.count(&previous, &next, *level);
            }
            previous = next;
        }
        if smoothing == Smoothing::On {
            write_png(
                &self.folder.join(format!("{}.flicker.png", view.name)),
                &flicker.picture(),
            )?;
        }
        Ok(StillFigures {
            smoothing,
            changes: shares.iter().map(|figures| Spread::of(figures)).collect(),
            drift: levels
                .iter()
                .map(|level| changed_share(&settled, &previous, *level))
                .collect(),
            grain: grain(&settled, self.window(), self.record.edge_levels),
        })
    }

    /// Draws `view` settled, then moves the camera slowly along `travel`,
    /// and measures the grain of each frame.
    fn moving(
        &self,
        drawer: &mut Drawer,
        view: &ReferenceView,
        (travel, smoothing): (&MoveRecord, Smoothing),
    ) -> Result<MoveFigures, ReferenceError> {
        drawer.settle(view, smoothing)?;
        let (x, y, z) = travel.travel;
        let path = Vec3::new(x, y, z);
        let mut grains = Vec::new();
        let middle = travel.frames / 2;
        for frame in 1..=travel.frames {
            #[expect(
                clippy::cast_precision_loss,
                reason = "frames of a move stay far below 2^24"
            )]
            let along = frame as f32 / travel.frames as f32;
            let angles =
                ViewAngles::new(view.angles.yaw() + travel.turn * along, view.angles.pitch());
            drawer.frame(view, (view.position + path * along, angles), smoothing)?;
            let picture = drawer.picture()?;
            if frame == middle && smoothing == Smoothing::On {
                write_png(
                    &self.folder.join(format!("{}.moving.png", view.name)),
                    &picture,
                )?;
            }
            grains.push(grain(&picture, self.window(), self.record.edge_levels));
        }
        Ok(MoveFigures {
            smoothing,
            frames: travel.frames,
            grain: Spread::of(&grains),
        })
    }

    /// Measures what the settings ask of `view`.
    fn view(
        &self,
        drawer: &mut Drawer,
        view: &ReferenceView,
    ) -> Result<ViewFigures, ReferenceError> {
        let mut figures = ViewFigures::default();
        if self.record.still_views.contains(&view.name) {
            for smoothing in SMOOTHINGS {
                figures.still.push(self.still(drawer, view, smoothing)?);
            }
        }
        for travel in self
            .record
            .moves
            .iter()
            .filter(|travel| travel.view == view.name)
        {
            for smoothing in SMOOTHINGS {
                figures
                    .moves
                    .push(self.moving(drawer, view, (travel, smoothing))?);
            }
        }
        if self.record.probes.view == view.name {
            figures.probes = Some(self.record.probes.measure(drawer, view)?);
        }
        Ok(figures)
    }

    /// The views the settings name, in the order of the file of the views,
    /// or the first name that is not a view.
    fn named_views(&self) -> Result<Vec<&ReferenceView>, ReferenceError> {
        let names: Vec<String> = self
            .record
            .still_views
            .iter()
            .chain(self.record.moves.iter().map(|travel| &travel.view))
            .chain(std::iter::once(&self.record.probes.view))
            .cloned()
            .collect();
        if let Some(unknown) = names
            .iter()
            .find(|name| self.views.views.iter().all(|view| view.name != **name))
        {
            return Err(ReferenceError::UnmeasuredView {
                name: unknown.clone(),
                known: self.views.names(),
            });
        }
        Ok(self
            .views
            .views
            .iter()
            .filter(|view| names.contains(&view.name))
            .collect())
    }
}

/// How a state of the anti-aliasing is written in the report.
fn smoothing_name(smoothing: Smoothing) -> &'static str {
    match smoothing {
        Smoothing::On => "on",
        Smoothing::Off => "off",
    }
}

/// A share as a percentage with three decimals.
fn percent(share: f64) -> String {
    format!("{:.3} %", share * PERCENT)
}

/// The text of the report.
fn report_text(
    record: &StabilityRecord,
    figures: &[(String, ViewFigures)],
    (card, driver, day): (&str, &str, &str),
) -> String {
    let mut text = String::new();
    // Writing to a String cannot fail.
    let _ = writeln!(
        text,
        "Stability of the picture, {day}, drawn by {card}, driver {driver}"
    );
    let _ = writeln!(
        text,
        "\nStill camera: {} frames after the warm-up of the reference images. For each level, \
         the share of pixels whose colour changes by more from one frame to the next, mean and \
         worst; then from the settled picture to the last (drift, a picture still settling); \
         then the grain of the settled picture (mean distance of brightness from its blur over \
         {} pixels, in levels of 255, edges beyond {} levels left out).",
        record.still_frames, record.grain_window, record.edge_levels
    );
    let mut heading = format!("{:<20} {:<4}", "view", "aa");
    for level in &record.change_levels {
        let _ = write!(
            heading,
            " {:>12} {:>12}",
            format!(">{level} mean"),
            format!(">{level} worst")
        );
    }
    for level in &record.change_levels {
        let _ = write!(heading, " {:>12}", format!(">{level} drift"));
    }
    let _ = writeln!(text, "{heading} {:>8}", "grain");
    for (name, view) in figures {
        for still in &view.still {
            let mut line = format!("{name:<20} {:<4}", smoothing_name(still.smoothing));
            for change in &still.changes {
                let _ = write!(
                    line,
                    " {:>12} {:>12}",
                    percent(change.mean),
                    percent(change.worst)
                );
            }
            for drift in &still.drift {
                let _ = write!(line, " {:>12}", percent(*drift));
            }
            let _ = writeln!(text, "{line} {:>8.3}", still.grain);
        }
    }
    let _ = writeln!(
        text,
        "\nMoving camera: from a settled view, a slow move; the grain of each frame, mean and worst."
    );
    let _ = writeln!(
        text,
        "{:<20} {:<4} {:>7} {:>12} {:>12}",
        "view", "aa", "frames", "grain mean", "grain worst"
    );
    for (name, view) in figures {
        for moved in &view.moves {
            let _ = writeln!(
                text,
                "{name:<20} {:<4} {:>7} {:>12.3} {:>12.3}",
                smoothing_name(moved.smoothing),
                moved.frames,
                moved.grain.mean,
                moved.grain.worst
            );
        }
    }
    for probes in figures.iter().filter_map(|(_, view)| view.probes.as_ref()) {
        text.push_str(&record.probes.report_text(probes));
    }
    text
}

/// Measures the stability of the views of `views` that
/// `data/stability.ron` names and writes the report.
pub(crate) fn measure(views: &ReferenceViews) -> Result<(), ReferenceError> {
    let record: StabilityRecord =
        load_record(Path::new(STABILITY_FILE)).map_err(ReferenceError::Stability)?;
    let folder = Path::new(STABILITY_FOLDER);
    fresh_folder(folder)?;
    let measure = Measure {
        record,
        views,
        folder,
    };
    let chosen = measure.named_views()?;
    let drawn = visit_views(&chosen, views.held_points(), |drawer, view| {
        measure.view(drawer, view)
    })?;
    let text = report_text(
        &measure.record,
        &drawn.views,
        (&drawn.device.name, &drawn.device.driver, &today()),
    );
    let path = folder.join(REPORT_FILE);
    write_file(&path, &text)?;
    tracing::info!("\n{text}");
    let shown = std::path::absolute(&path).unwrap_or(path);
    tracing::info!("report: {}", shown.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::{DataError, parse_record};

    use super::*;

    const SHIPPED: &str = include_str!("../../../../data/stability.ron");

    const GREY: [u8; 4] = [100, 100, 100, 255];

    #[test]
    fn the_shipped_settings_measure_the_views_of_the_plan() {
        let record: StabilityRecord = parse_record(SHIPPED).unwrap();
        for name in [
            "low_sun_ground",
            "low_sun_stairs",
            "dawn",
            "room_by_day",
            "fence",
        ] {
            assert!(record.still_views.iter().any(|view| view == name), "{name}");
        }
        for name in ["room_by_day", "low_sun_ground"] {
            assert!(
                record.moves.iter().any(|travel| travel.view == name),
                "{name}"
            );
        }
        let views =
            ReferenceViews::parse(include_str!("../../../../data/reference_views.ron")).unwrap();
        let measure = Measure {
            record,
            views: &views,
            folder: Path::new(STABILITY_FOLDER),
        };
        assert!(measure.named_views().is_ok());
    }

    #[test]
    fn settings_out_of_range_are_refused_by_field() {
        let refused = |from: &str, to: &str| {
            let text = SHIPPED.replacen(from, to, 1);
            assert_ne!(text, SHIPPED, "{from}");
            match parse_record::<StabilityRecord>(&text) {
                Err(DataError::OutOfRange { field, .. }) => field,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(
            refused("still_frames: 64", "still_frames: 1"),
            "still_frames"
        );
        assert_eq!(
            refused("grain_window: 17", "grain_window: 16"),
            "grain_window"
        );
        assert_eq!(refused("edge_levels: 8", "edge_levels: 0"), "edge_levels");
        assert_eq!(refused("frames: 120", "frames: 1"), "moves");
        for (from, to, field) in [
            ("hour: 22.0", "hour: 24.0", "lamp.hour"),
            ("lumens: 800.0", "lumens: 0.0", "lamp.lumens"),
            ("height: 1.5", "height: -1.0", "lamp.height"),
            ("speed: 1.4", "speed: 0.0", "lamp.speed"),
            ("crossings: 6", "crossings: 2", "lamp.crossings"),
            ("stations: 13", "stations: 1", "lamp.stations"),
        ] {
            assert_eq!(refused(from, to), field);
        }
    }

    #[test]
    fn a_pixel_counts_as_changed_beyond_the_level_in_any_colour_channel() {
        let before = Image::plain(2, 2, GREY);
        let after = Image::from_fn(2, 2, |x, y| match (x, y) {
            (0, 0) => [103, 100, 100, 255],
            (1, 0) => [100, 100, 102, 255],
            // Alpha is not a colour.
            (0, 1) => [100, 100, 100, 0],
            _ => GREY,
        });
        assert!((changed_share(&before, &after, 2) - 0.25).abs() < 1e-12);
        assert!((changed_share(&before, &after, 1) - 0.5).abs() < 1e-12);
        assert!(changed_share(&before, &before, 0).abs() < 1e-12);
    }

    #[test]
    fn the_picture_of_flicker_is_white_where_a_pixel_changed_at_every_frame() {
        let still = Image::plain(2, 1, GREY);
        let changed = Image::from_fn(
            2,
            1,
            |x, _| if x == 0 { [120, 100, 100, 255] } else { GREY },
        );
        let mut flicker = Flicker::new(&still);
        flicker.count(&still, &changed, 2);
        flicker.count(&changed, &still, 2);
        let picture = flicker.picture();
        assert_eq!(&picture.pixels()[..4], &[255, 255, 255, 255]);
        assert_eq!(&picture.pixels()[4..], &[0, 0, 0, 255]);
    }

    #[test]
    fn a_spread_gives_the_mean_and_the_worst() {
        let spread = Spread::of(&[1.0, 3.0, 2.0]);
        assert!((spread.mean - 2.0).abs() < 1e-12);
        assert!((spread.worst - 3.0).abs() < 1e-12);
        assert_eq!(
            Spread::of(&[]),
            Spread {
                mean: 0.0,
                worst: 0.0
            }
        );
    }

    #[test]
    fn the_blur_averages_the_square_cut_by_the_edges() {
        let values = [0.0, 3.0, 6.0, 9.0];
        // One row: each pixel averages itself and its neighbours inside.
        let blurred = box_blur(&values, 4, 3);
        for (value, expected) in blurred.iter().zip([1.5, 3.0, 6.0, 7.5]) {
            assert!((value - expected).abs() < 1e-12, "{blurred:?}");
        }
        let plain = box_blur(&[5.0; 12], 4, 3);
        assert!(plain.iter().all(|value| (value - 5.0).abs() < 1e-12));
    }

    #[test]
    fn grain_is_found_on_a_flat_surface_and_edges_are_left_out() {
        let flat = Image::plain(32, 32, GREY);
        assert!(grain(&flat, 17, 8).abs() < 1e-12);
        // A checker of one level either side of grey: grain of one level.
        let grainy = Image::from_fn(32, 32, |x, y| {
            let level = if (x + y) % 2 == 0 { 101 } else { 99 };
            [level, level, level, 255]
        });
        let found = grain(&grainy, 17, 8);
        assert!((0.9..1.1).contains(&found), "{found}");
        // A sharp edge between black and white is not grain.
        let edge = Image::from_fn(
            32,
            32,
            |x, _| if x < 16 { [0, 0, 0, 255] } else { [255; 4] },
        );
        assert!(grain(&edge, 17, 8) < 0.5);
    }
}
