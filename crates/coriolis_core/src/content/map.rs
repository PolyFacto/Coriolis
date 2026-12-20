//! A map: a folder of the content with one file per placed object, and a
//! settings file beside it that says where on Earth the map lies, as
//! Unreal's World Settings.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::content::{ContentPath, ContentProblem, PATH_SEPARATOR, PlacedObject, list_files};
use crate::data::{DataError, InvalidValue, Record, load_record, require};

/// The folder of the content that holds the maps, one folder each.
pub const MAPS_DIRECTORY: &str = "maps";

/// The extension of the file of a placed object.
pub const PLACED_OBJECT_EXTENSION: &str = "ron";

/// The extension of the settings file of a map, `maps/<name>.ron`, beside
/// the folder of the map.
pub const MAP_SETTINGS_EXTENSION: &str = "ron";

/// The latitude of a map whose settings file is missing, in degrees: the
/// middle of the northern temperate zone.
pub const DEFAULT_LATITUDE: f64 = 45.0;

/// The north of a map whose settings file is missing, in degrees: its +Y
/// axis points to true north.
pub const DEFAULT_NORTH: f64 = 0.0;

/// The latitude of a pole, in degrees.
const POLE_LATITUDE: f64 = 90.0;

/// The widest turn the north of a map may be given, in degrees, either way.
const FULL_TURN_DEGREES: f64 = 360.0;

/// Where on Earth a map lies, from its settings file: what places the sun,
/// the moon and the stars in its sky with the date and hour of the world.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MapSettings {
    /// The latitude of the map, in degrees: positive north of the equator,
    /// negative south of it, from -90 to 90.
    pub latitude: f64,
    /// Where the map's +Y axis points, as a compass bearing in degrees:
    /// clockwise from true north seen from above. 0: +Y points to true
    /// north and +X to true east; 90: +Y points east, so true north lies
    /// along -X. From -360 to 360.
    pub north: f64,
}

impl Default for MapSettings {
    fn default() -> Self {
        Self {
            latitude: DEFAULT_LATITUDE,
            north: DEFAULT_NORTH,
        }
    }
}

impl Record for MapSettings {
    fn validate(&self) -> Result<(), InvalidValue> {
        require(
            (-POLE_LATITUDE..=POLE_LATITUDE).contains(&self.latitude),
            "latitude",
            "be from -90 (the south pole) to 90 (the north pole) degrees",
        )?;
        require(
            (-FULL_TURN_DEGREES..=FULL_TURN_DEGREES).contains(&self.north),
            "north",
            "be from -360 to 360 degrees",
        )
    }
}

/// One file of a map's folder.
#[derive(Debug, Clone, PartialEq)]
pub struct MapFile {
    /// The file.
    pub file: ContentPath,
    /// The object it places, or why it places none.
    pub object: Result<PlacedObject, DataError>,
}

/// The files of a map's folder.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MapFiles {
    /// One entry per file, sub-folders included, in the order of their
    /// paths.
    pub files: Vec<MapFile>,
    /// What could not be listed, and why.
    pub problems: Vec<ContentProblem>,
}

/// The names of the maps of the content: the folders under `maps`, in the
/// order of their names. None when the content has no such folder.
#[must_use]
pub fn list_maps(content: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(content.join(MAPS_DIRECTORY)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort_unstable();
    names
}

/// Reads the settings of the map named `name`, `maps/<name>.ron` beside
/// its folder. A map without a settings file lies at [`DEFAULT_LATITUDE`]
/// with its +Y axis to true north.
///
/// # Errors
///
/// Reports a settings file that cannot be read, is not a valid record or
/// holds a value out of range, with the name of the field.
pub fn read_map_settings(content: &Path, name: &str) -> Result<MapSettings, DataError> {
    let path = content
        .join(MAPS_DIRECTORY)
        .join(format!("{name}.{MAP_SETTINGS_EXTENSION}"));
    if path.exists() {
        load_record(&path)
    } else {
        Ok(MapSettings::default())
    }
}

/// Reads the map named `name`: every placed object file under
/// `maps/<name>`. A map without a folder places nothing.
#[must_use]
pub fn read_map(content: &Path, name: &str) -> MapFiles {
    let folder = match ContentPath::new(&format!("{MAPS_DIRECTORY}{PATH_SEPARATOR}{name}")) {
        Ok(folder) => folder,
        Err(error) => {
            return MapFiles {
                files: Vec::new(),
                problems: vec![ContentProblem::new(name, &error)],
            };
        }
    };
    let listing = list_files(content, Some(&folder), &[PLACED_OBJECT_EXTENSION]);
    MapFiles {
        files: listing
            .files
            .into_iter()
            .map(|file| MapFile {
                object: load_record(&file.under(content)),
                file,
            })
            .collect(),
        problems: listing.problems,
    }
}
