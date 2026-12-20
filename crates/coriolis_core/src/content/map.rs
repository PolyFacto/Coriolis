//! A map: a folder of the content with one file per placed object.

use std::fs;
use std::path::Path;

use crate::content::{ContentPath, ContentProblem, PATH_SEPARATOR, PlacedObject, list_files};
use crate::data::{DataError, load_record};

/// The folder of the content that holds the maps, one folder each.
pub const MAPS_DIRECTORY: &str = "maps";

/// The extension of the file of a placed object.
pub const PLACED_OBJECT_EXTENSION: &str = "ron";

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
