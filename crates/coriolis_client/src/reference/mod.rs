//! The reference images: fixed views of the sample scenes, drawn without
//! a window by the graphics card of the machine and compared pixel by
//! pixel with pictures the owner validated. A page shows every view that
//! changed; the views the owner validates again become the references.

mod compare;
mod drawing;
mod page;
mod record;
mod stability;
mod views;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use coriolis_core::data::DataError;
use coriolis_core::image::Image;
use coriolis_import::{PngEncodingError, decode_png, encode_png};
use coriolis_render::RenderError;
use coriolis_samples::SampleScene;
use thiserror::Error;

use self::compare::Comparison;
use self::drawing::{LOADING_PATIENCE, draw_views};
use self::page::{PAGE_FILE, PageContent, Picture, Tally, Verdict, page_text};
use self::record::{RECORD_FILE, RecordError, References, today};
use self::stability::STABILITY_FILE;
use self::views::{ReferenceView, ReferenceViews, Thresholds, VIEWS_FILE};
use crate::app::ClientError;
use crate::arguments::ReferenceOrder;

/// Where the references the owner validated are, relative to the directory
/// the client is started in.
const REFERENCE_FOLDER: &str = "docs/reference-images";

/// Where the page of a run and the pictures it shows are written. Git
/// ignores it; each run empties it first.
const PAGE_FOLDER: &str = "reports/reference-images";

/// Reason the reference images could not be drawn, compared or accepted.
#[derive(Debug, Error)]
pub(crate) enum ReferenceError {
    /// The file of the views cannot be used.
    #[error("{VIEWS_FILE} cannot be used: {0}")]
    Views(DataError),
    /// The record of who drew the references cannot be used.
    #[error(transparent)]
    Record(#[from] RecordError),
    /// A view to accept is not in the file of the views.
    #[error("{name} is not a view of {VIEWS_FILE}, whose views are {known}; nothing was replaced")]
    UnknownView {
        /// The name given.
        name: String,
        /// The names of the views.
        known: String,
    },
    /// The settings of the measure of stability cannot be used.
    #[error("{STABILITY_FILE} cannot be used: {0}")]
    Stability(DataError),
    /// A view to measure is not in the file of the views.
    #[error(
        "{name}, named in {STABILITY_FILE}, is not a view of {VIEWS_FILE}, whose views are {known}"
    )]
    UnmeasuredView {
        /// The name given.
        name: String,
        /// The names of the views.
        known: String,
    },
    /// No view was to be drawn.
    #[error("no view was given to draw")]
    NoView,
    /// A scene did not finish loading.
    #[error("{scene} did not finish loading within {} s", LOADING_PATIENCE.as_secs())]
    Loading {
        /// The scene.
        scene: SampleScene,
    },
    /// Drawing failed.
    #[error(transparent)]
    Render(#[from] RenderError),
    /// The game the views are drawn through failed.
    #[error(transparent)]
    Client(#[from] ClientError),
    /// A picture could not be turned into a PNG file.
    #[error("{} could not be written: {error}", path.display())]
    Png {
        /// The file.
        path: PathBuf,
        /// What the encoder said.
        error: PngEncodingError,
    },
    /// A file or a folder could not be written.
    #[error("{} could not be written: {error}", path.display())]
    Write {
        /// The file or the folder.
        path: PathBuf,
        /// What the operating system said.
        error: io::Error,
    },
}

/// The file of the reference of `view` in `folder`.
fn reference_file(folder: &Path, view: &str) -> PathBuf {
    folder.join(format!("{view}.png"))
}

/// What the reference of a view is, as found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stored {
    /// There is none yet.
    Missing,
    /// It cannot be read: why, with its file.
    Unreadable(String),
    /// It was read: its picture and the bytes of its file.
    Read(Image, Vec<u8>),
}

/// Reads the reference at `path`.
fn read_reference(path: &Path) -> Stored {
    let unreadable = |reason: String| Stored::Unreadable(format!("{}: {reason}", path.display()));
    match fs::read(path) {
        Ok(bytes) => match decode_png(&bytes) {
            Ok(image) => Stored::Read(image, bytes),
            Err(error) => unreadable(error.to_string()),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Stored::Missing,
        Err(error) => unreadable(error.to_string()),
    }
}

/// What a view came to, with the picture of its differences when it has
/// changed.
fn judge(stored: &Stored, picture: &Image, thresholds: Thresholds) -> (Verdict, Option<Image>) {
    let reference = match stored {
        Stored::Missing => return (Verdict::New, None),
        Stored::Unreadable(reason) => return (Verdict::Unreadable(reason.clone()), None),
        Stored::Read(reference, _) => reference,
    };
    match Comparison::new(reference, picture, thresholds.channel) {
        Err(mismatch) => (Verdict::SizeDiffers(mismatch), None),
        Ok(comparison) if !comparison.differs(thresholds) => (Verdict::Identical, None),
        Ok(comparison) => (
            Verdict::Differs {
                changed: comparison.changed_count(),
                total: u64::from(picture.width()) * u64::from(picture.height()),
            },
            Some(comparison.difference_image(picture)),
        ),
    }
}

/// Writes `bytes` to `path`.
fn write_file(path: &Path, bytes: impl AsRef<[u8]>) -> Result<(), ReferenceError> {
    fs::write(path, bytes).map_err(|error| ReferenceError::Write {
        path: path.to_owned(),
        error,
    })
}

/// Writes `image` to `path` as a PNG file.
fn write_png(path: &Path, image: &Image) -> Result<(), ReferenceError> {
    let bytes = encode_png(image).map_err(|error| ReferenceError::Png {
        path: path.to_owned(),
        error,
    })?;
    write_file(path, bytes)
}

/// Empties the folder of the page, or creates it.
fn fresh_folder(folder: &Path) -> Result<(), ReferenceError> {
    let failed = |error| ReferenceError::Write {
        path: folder.to_owned(),
        error,
    };
    if folder.exists() {
        fs::remove_dir_all(folder).map_err(failed)?;
    }
    fs::create_dir_all(folder).map_err(failed)
}

/// Draws every view, compares each with its reference and writes the
/// page. Returns whether every view is as validated.
fn compare(views: &ReferenceViews) -> Result<bool, ReferenceError> {
    let folder = Path::new(REFERENCE_FOLDER);
    let references = References::load(folder)?;
    let all: Vec<&ReferenceView> = views.views.iter().collect();
    let drawn = draw_views(&all, (&views.target_points, views.searchlight_point))?;
    let page_folder = Path::new(PAGE_FOLDER);
    fresh_folder(page_folder)?;
    let mut verdicts = Vec::with_capacity(drawn.views.len());
    for (name, picture) in &drawn.views {
        let stored = read_reference(&reference_file(folder, name));
        let (verdict, difference) = judge(&stored, picture, views.thresholds);
        // The page keeps a copy of the reference: it stays right after the
        // view is accepted.
        if let Stored::Read(_, bytes) = &stored
            && verdict.pictures().contains(&Picture::Reference)
        {
            write_file(&page_folder.join(Picture::Reference.file(name)), bytes)?;
        }
        if verdict.pictures().contains(&Picture::New) {
            write_png(&page_folder.join(Picture::New.file(name)), picture)?;
        }
        if let Some(difference) = difference {
            write_png(
                &page_folder.join(Picture::Difference.file(name)),
                &difference,
            )?;
        }
        verdicts.push((name.clone(), verdict));
    }
    let elsewhere = references.drawn_elsewhere(
        verdicts.iter().map(|(name, _)| name.as_str()),
        &drawn.device,
    );
    let page = page_text(&PageContent {
        views: &verdicts,
        device: &drawn.device,
        drawn_elsewhere: &elsewhere,
    });
    let page_path = page_folder.join(PAGE_FILE);
    write_file(&page_path, page)?;
    for (view, drawer) in &elsewhere {
        tracing::warn!(
            "the reference of {view} was drawn by {}, driver {}, and this run by {}, driver {}: \
             differences may come from the driver",
            drawer.card,
            drawer.driver,
            drawn.device.name,
            drawn.device.driver
        );
    }
    for (view, verdict) in verdicts
        .iter()
        .filter(|(_, verdict)| !verdict.is_identical())
    {
        tracing::warn!("{view}: {}", verdict.text());
    }
    let tally = Tally::of(verdicts.iter().map(|(_, verdict)| verdict));
    // The full path, written the way the system writes paths, so that it
    // can be opened from the terminal.
    let shown = std::path::absolute(&page_path).unwrap_or(page_path);
    tracing::info!("{}", tally.text());
    tracing::info!("page: {}", shown.display());
    Ok(tally.all_identical())
}

/// Draws the views named `names` and makes their pictures the references,
/// with the card and driver that drew them.
fn accept(views: &ReferenceViews, names: &[String]) -> Result<(), ReferenceError> {
    let chosen = views
        .named(names)
        .map_err(|name| ReferenceError::UnknownView {
            name: name.to_owned(),
            known: views.names(),
        })?;
    let folder = Path::new(REFERENCE_FOLDER);
    // A record that cannot be used refuses everything before anything is
    // drawn.
    let mut references = References::load(folder)?;
    let drawn = draw_views(&chosen, (&views.target_points, views.searchlight_point))?;
    fs::create_dir_all(folder).map_err(|error| ReferenceError::Write {
        path: folder.to_owned(),
        error,
    })?;
    let day = today();
    for (name, picture) in &drawn.views {
        write_png(&reference_file(folder, name), picture)?;
        references.accept(name, &drawn.device, &day);
    }
    let record = folder.join(RECORD_FILE);
    let text = references.text().map_err(|error| RecordError {
        path: record.clone(),
        error,
    })?;
    write_file(&record, text)?;
    let replaced: Vec<&str> = drawn.views.iter().map(|(name, _)| name.as_str()).collect();
    tracing::info!(
        "references replaced: {}, drawn by {}, driver {}",
        replaced.join(", "),
        drawn.device.name,
        drawn.device.driver
    );
    Ok(())
}

/// Does what the command line asked of the reference images. Returns
/// whether every view is as validated, or the views were accepted.
pub(crate) fn run(order: &ReferenceOrder) -> Result<bool, ReferenceError> {
    let views = ReferenceViews::load().map_err(ReferenceError::Views)?;
    match order {
        ReferenceOrder::Compare => compare(&views),
        ReferenceOrder::Accept(names) => accept(&views, names).map(|()| true),
        ReferenceOrder::Stability => stability::measure(&views).map(|()| true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GREY: [u8; 4] = [100, 100, 100, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];

    fn stored(image: &Image) -> Stored {
        Stored::Read(image.clone(), encode_png(image).unwrap())
    }

    #[test]
    fn a_view_is_judged_against_what_its_reference_holds() {
        let picture = Image::plain(3, 2, GREY);
        let thresholds = Thresholds::default();
        assert_eq!(
            judge(&Stored::Missing, &picture, thresholds),
            (Verdict::New, None)
        );
        assert_eq!(
            judge(&stored(&picture), &picture, thresholds),
            (Verdict::Identical, None)
        );
        let changed = Image::from_fn(3, 2, |x, y| if (x, y) == (1, 1) { WHITE } else { GREY });
        let (verdict, difference) = judge(&stored(&picture), &changed, thresholds);
        assert_eq!(
            verdict,
            Verdict::Differs {
                changed: 1,
                total: 6,
            }
        );
        assert!(difference.is_some());
        let (verdict, _) = judge(&stored(&Image::plain(2, 2, GREY)), &picture, thresholds);
        assert!(matches!(verdict, Verdict::SizeDiffers(_)));
    }

    #[test]
    fn a_damaged_or_missing_reference_is_named_never_a_crash() {
        let folder = std::env::temp_dir().join("coriolis_reference_files");
        fs::create_dir_all(&folder).unwrap();
        let damaged = reference_file(&folder, "damaged");
        fs::write(&damaged, b"not a picture").unwrap();
        match read_reference(&damaged) {
            Stored::Unreadable(reason) => assert!(reason.contains("damaged.png"), "{reason}"),
            other => panic!("{other:?}"),
        }
        let cut = reference_file(&folder, "cut");
        let whole = encode_png(&Image::plain(4, 4, GREY)).unwrap();
        fs::write(&cut, &whole[..whole.len() / 2]).unwrap();
        assert!(matches!(read_reference(&cut), Stored::Unreadable(_)));
        assert_eq!(
            read_reference(&reference_file(&folder, "missing")),
            Stored::Missing
        );
        let (verdict, _) = judge(
            &read_reference(&damaged),
            &Image::plain(1, 1, GREY),
            Thresholds::default(),
        );
        assert!(matches!(verdict, Verdict::Unreadable(_)));
        fs::remove_dir_all(&folder).unwrap();
    }
}
