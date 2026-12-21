//! A map: a folder of the content with one file per placed object or light,
//! and a settings file beside it that says where on Earth the map lies, as
//! Unreal's World Settings.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::content::light::{LightSettings, MapLightFile};
use crate::content::{ContentPath, ContentProblem, PATH_SEPARATOR, PlacedObject, list_files};
use crate::data::{
    DataError, InvalidValue, LINE_COMMENT, Record, load_record, parse_record, read_data_text,
    require,
};

/// The folder of the content that holds the maps, one folder each.
pub const MAPS_DIRECTORY: &str = "maps";

/// The extension of the file of a placed object or light.
pub const PLACED_OBJECT_EXTENSION: &str = "ron";

/// The first field of the file of a light placed on a map, which tells it
/// from that of an object.
const LIGHT_FIELD: &str = "light";

/// What starts and ends a comment that may span lines in a RON file.
const BLOCK_COMMENT: (&str, &str) = ("/*", "*/");

/// What opens a record in a RON file.
const RECORD_OPENING: char = '(';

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

/// What one file of a map's folder places.
#[derive(Debug, Clone, PartialEq)]
pub enum MapEntry {
    /// A model: `(model: "...", position: (...), ...)`.
    Object(PlacedObject),
    /// A light placed by hand, from the world's origin:
    /// `(light: (shape: Point, position: (...), lumens: 800.0))`.
    Light(LightSettings),
}

/// One file of a map's folder.
#[derive(Debug, Clone, PartialEq)]
pub struct MapFile {
    /// The file.
    pub file: ContentPath,
    /// Whether it is the file of a light, its first field being `light`,
    /// whether or not it could be read.
    pub places_light: bool,
    /// The object or the light it places, or why it places nothing.
    pub entry: Result<MapEntry, DataError>,
}

impl MapEntry {
    /// Reads the text of a file of a map's folder: a light when its first
    /// field is `light`, an object otherwise.
    ///
    /// # Errors
    ///
    /// Fails when the text is not a valid record of what it places, or
    /// holds a value out of range, with the name of the field.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        if is_light(text) {
            parse_record::<MapLightFile>(text).map(|file| Self::Light(file.light))
        } else {
            parse_record(text).map(Self::Object)
        }
    }
}

/// Whether the text of a file of a map's folder is that of a light.
fn is_light(text: &str) -> bool {
    first_field(text) == Some(LIGHT_FIELD)
}

/// Reads a file of a map's folder.
fn read_map_file(content: &Path, file: ContentPath) -> MapFile {
    match read_data_text(&file.under(content)) {
        Ok(text) => MapFile {
            places_light: is_light(&text),
            entry: MapEntry::parse(&text),
            file,
        },
        Err(error) => MapFile {
            places_light: false,
            entry: Err(error),
            file,
        },
    }
}

/// The name of the first field of the record a RON text holds, past its
/// comments and the name of its type, if any.
fn first_field(text: &str) -> Option<&str> {
    let mut rest = skip_comments(text);
    if !rest.starts_with(RECORD_OPENING) {
        let name_length = rest
            .find(|character: char| !is_identifier(character))
            .unwrap_or(rest.len());
        rest = skip_comments(&rest[name_length..]);
    }
    let rest = skip_comments(rest.strip_prefix(RECORD_OPENING)?);
    let length = rest
        .find(|character: char| !is_identifier(character))
        .unwrap_or(rest.len());
    (length > 0).then(|| &rest[..length])
}

/// Whether a character may be part of a name in a RON file.
fn is_identifier(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// `text` past the blanks and comments it starts with.
fn skip_comments(text: &str) -> &str {
    let mut rest = text.trim_start();
    loop {
        if let Some(comment) = rest.strip_prefix(LINE_COMMENT) {
            rest = comment.split_once('\n').map_or("", |(_, after)| after);
        } else if let Some(comment) = rest.strip_prefix(BLOCK_COMMENT.0) {
            rest = comment
                .split_once(BLOCK_COMMENT.1)
                .map_or("", |(_, after)| after);
        } else {
            return rest;
        }
        rest = rest.trim_start();
    }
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

/// Reads the map named `name`: every file of an object or a light under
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
            .map(|file| read_map_file(content, file))
            .collect(),
        problems: listing.problems,
    }
}
