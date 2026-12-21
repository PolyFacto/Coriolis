//! The content folder of a project: where its assets live, how they are
//! named, and the cache of what was imported from them.
//!
//! A project has one content folder, organised in sub-folders. What sits
//! in it is what the artists' tools export; the imported form is a cache
//! beside it that can be deleted without harm. Everything here is what a
//! dedicated server needs too: it reads no source format.

mod cache;
mod collision;
mod light;
mod map;
mod material;
mod path;
mod placed;
mod settings;

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub use cache::{
    CacheError, CacheFile, CacheKind, Dependency, DependencyReading, cache_file_bytes,
    read_cache_file,
};
pub use collision::{
    COLLISION_EXTENSION, COLLISION_KIND, CachedCollision, ChannelResponse, CollisionMesh,
    CollisionSettings, CollisionUnavailable, InvalidCollision, MIN_HULL_POINTS, MODELS_DIRECTORY,
    MaterialRun, ModelCollision, MovementShape, PlacedCollision, load_map_collisions,
    scenery_fingerprint,
};
pub use light::{
    DEFAULT_ATTENUATION_RADIUS, LightColour, LightOverride, LightSettings, LightShape, LightTarget,
    MAX_ATTENUATION_RADIUS, MAX_CONE_ANGLE, MAX_LUMENS, MAX_SWITCH_NAME_LENGTH, Mobility,
    PlacedLight, WHITE, validate_switch_name,
};
pub use map::{
    DEFAULT_LATITUDE, DEFAULT_NORTH, MAP_SETTINGS_EXTENSION, MAPS_DIRECTORY, MapEntry, MapFile,
    MapFiles, MapSettings, PLACED_OBJECT_EXTENSION, list_maps, read_map, read_map_settings,
};
pub use material::{
    ColourMap, Compression, DEFAULT_CUTOUT_THRESHOLD, DEFAULT_GLASS_OPACITY, DEFAULT_GLASS_TINT,
    DEFAULT_LAYER_SHARPNESS, EmissiveMap, GlassSettings, HeightMap, LAYER_COUNT, LayerSettings,
    MATERIAL_EXTENSION, MATERIALS_DIRECTORY, MaterialFiles, MaterialMode, MaterialSettings,
    NormalMap, OrmMap, SECOND_UV_SET, TEXTURE_EXTENSION, TextureMap, material_file, read_material,
};
pub use path::{ContentPath, InvalidContentPath, LocateError, PATH_SEPARATOR, file_name_problem};
pub use placed::PlacedObject;
pub use settings::{
    DEFAULT_DETAIL, DEFAULT_REDUCTION, Disappearance, MAX_DETAIL_LEVELS, MAX_REDUCTION,
    MIN_REDUCTION, MODEL_SETTINGS_EXTENSION, ModelSettings, validate_detail, validate_lod_count,
};

use crate::fingerprint::Fingerprint;

/// The content folder, relative to the directory a program is started in.
pub const CONTENT_DIRECTORY: &str = "content";

/// The cache of imported content, relative to the directory a program is
/// started in.
pub const IMPORTED_DIRECTORY: &str = "imported";

/// The extensions of the files a model is imported from: glTF 2.0 in one
/// binary file, or as text with its buffers and textures beside it.
pub const MODEL_EXTENSIONS: [&str; 2] = ["glb", "gltf"];

/// Where a project keeps its content and what was imported from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentFolders {
    /// The content folder.
    pub content: PathBuf,
    /// The cache of imported content.
    pub imported: PathBuf,
}

impl ContentFolders {
    /// The folders of the project a program is started in.
    #[must_use]
    pub fn beside_program() -> Self {
        Self {
            content: PathBuf::from(CONTENT_DIRECTORY),
            imported: PathBuf::from(IMPORTED_DIRECTORY),
        }
    }
}

/// Something wrong with a file of the content, to show to whoever made it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContentProblem {
    /// The file, as its path in the content folder.
    pub file: String,
    /// What is wrong with it.
    pub reason: String,
}

impl ContentProblem {
    /// Reports that `file` has a problem.
    #[must_use]
    pub fn new(file: impl Into<String>, reason: &impl ToString) -> Self {
        Self {
            file: file.into(),
            reason: reason.to_string(),
        }
    }
}

/// The files found under a folder of the content.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Listing {
    /// The files, in the order of their paths.
    pub files: Vec<ContentPath>,
    /// What could not be listed, and why.
    pub problems: Vec<ContentProblem>,
}

/// Lists the files under `folder`, or under the whole content when there
/// is none, however deep, whose extension is one of `extensions`. A folder
/// that does not exist holds no file.
#[must_use]
pub fn list_files(content: &Path, folder: Option<&ContentPath>, extensions: &[&str]) -> Listing {
    let mut listing = Listing::default();
    let start = folder.map_or_else(|| content.to_owned(), |folder| folder.under(content));
    let prefix = folder.map_or_else(String::new, |folder| format!("{folder}{PATH_SEPARATOR}"));
    list_into(&start, &prefix, extensions, &mut listing);
    listing.files.sort();
    listing.problems.sort();
    listing
}

fn list_into(directory: &Path, prefix: &str, extensions: &[&str], listing: &mut Listing) {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => {
            listing.problems.push(ContentProblem::new(
                prefix.trim_end_matches(PATH_SEPARATOR),
                &error,
            ));
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                listing.problems.push(ContentProblem::new(prefix, &error));
                continue;
            }
        };
        let name = entry.file_name();
        let written = format!("{prefix}{}", name.to_string_lossy());
        let path = entry.path();
        if path.is_dir() {
            let deeper = format!("{written}{PATH_SEPARATOR}");
            list_into(&path, &deeper, extensions, listing);
            continue;
        }
        let has_extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extensions.contains(&extension));
        if !has_extension {
            continue;
        }
        match ContentPath::new(&written) {
            Ok(file) => listing.files.push(file),
            Err(error) => listing.problems.push(ContentProblem::new(written, &error)),
        }
    }
}

/// Lists the files of the content a model is imported from.
#[must_use]
pub fn list_model_sources(content: &Path) -> Listing {
    list_files(content, None, &MODEL_EXTENSIONS)
}

/// Finds the file a model is imported from. `model` names the model
/// without extension, as placed objects do.
///
/// # Errors
///
/// Fails when no file of that name exists with exactly that case, or when
/// two do, one for each variant of the format.
pub fn find_model_source(content: &Path, model: &ContentPath) -> Result<ContentPath, LocateError> {
    let mut found = None;
    let mut first_failure = None;
    for extension in MODEL_EXTENSIONS {
        let source = model.with_extension(extension);
        match source.locate(content) {
            Ok(_) if found.is_some() => return Err(LocateError::TwoSources),
            Ok(_) => found = Some(source),
            Err(LocateError::Missing) => {}
            Err(error) => first_failure = first_failure.or(Some(error)),
        }
    }
    match (found, first_failure) {
        (Some(source), _) => Ok(source),
        (None, Some(error)) => Err(error),
        (None, None) => Err(LocateError::Missing),
    }
}

/// What told a file apart the last time its fingerprint was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    length: u64,
    modified: Option<SystemTime>,
    fingerprint: Fingerprint,
}

/// The fingerprints of files, taken again only when a file's size or date
/// changed, so that checking a whole content folder stays cheap.
#[derive(Debug, Default)]
pub struct FileFingerprints {
    stamps: HashMap<PathBuf, FileStamp>,
    /// The same for the settings import reads in a settings file.
    import_settings: HashMap<PathBuf, FileStamp>,
}

impl FileFingerprints {
    /// The fingerprint of the bytes of a file.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read.
    pub fn of(&mut self, path: &Path) -> io::Result<Fingerprint> {
        Self::stamped(&mut self.stamps, path, Fingerprint::of)
    }

    /// The fingerprint of the settings import reads in the settings file
    /// of a model, as [`ModelSettings::import_fingerprint`] takes it.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read.
    pub fn of_import_settings(&mut self, path: &Path) -> io::Result<Fingerprint> {
        Self::stamped(&mut self.import_settings, path, |bytes| {
            ModelSettings::import_fingerprint(&String::from_utf8_lossy(bytes))
        })
    }

    /// A fingerprint of the bytes of a file, taken again only when the
    /// file's size or date changed since the one in `stamps`.
    fn stamped(
        stamps: &mut HashMap<PathBuf, FileStamp>,
        path: &Path,
        fingerprint_of: impl Fn(&[u8]) -> Fingerprint,
    ) -> io::Result<Fingerprint> {
        let metadata = fs::metadata(path)?;
        let (length, modified) = (metadata.len(), metadata.modified().ok());
        if let Some(stamp) = stamps.get(path)
            && stamp.length == length
            && stamp.modified == modified
            && modified.is_some()
        {
            return Ok(stamp.fingerprint);
        }
        let fingerprint = fingerprint_of(&fs::read(path)?);
        stamps.insert(
            path.to_owned(),
            FileStamp {
                length,
                modified,
                fingerprint,
            },
        );
        Ok(fingerprint)
    }

    /// The fingerprint of a file of the content, or none when the content
    /// holds no such file.
    ///
    /// # Errors
    ///
    /// Fails when the file exists and cannot be read, or exists under a
    /// name that differs by its case.
    pub fn of_content(
        &mut self,
        content: &Path,
        file: &ContentPath,
    ) -> Result<Option<Fingerprint>, LocateError> {
        self.of_content_read(content, file, DependencyReading::Whole)
    }

    /// The fingerprint of what counts of a file of the content, read as
    /// `reading` says. When the content holds no such file, none for a file
    /// read whole, and that of the defaults for a settings file.
    ///
    /// # Errors
    ///
    /// Fails when the file exists and cannot be read, or exists under a
    /// name that differs by its case.
    pub fn of_content_read(
        &mut self,
        content: &Path,
        file: &ContentPath,
        reading: DependencyReading,
    ) -> Result<Option<Fingerprint>, LocateError> {
        match file.locate(content) {
            Ok(path) => match reading {
                DependencyReading::Whole => self.of(&path),
                DependencyReading::ImportSettings => self.of_import_settings(&path),
            }
            .map(Some)
            .map_err(|error| LocateError::Unreadable(error.to_string())),
            Err(LocateError::Missing) => Ok(match reading {
                DependencyReading::Whole => None,
                // No settings file is the default settings.
                DependencyReading::ImportSettings => {
                    Some(ModelSettings::default().fingerprint_for_import())
                }
            }),
            Err(error) => Err(error),
        }
    }

    /// Whether every file something was made from is still as it was.
    pub fn are_current(&mut self, content: &Path, dependencies: &[Dependency]) -> bool {
        dependencies.iter().all(|dependency| {
            self.of_content_read(content, &dependency.file, dependency.reading)
                .is_ok_and(|fingerprint| fingerprint == dependency.fingerprint)
        })
    }
}
