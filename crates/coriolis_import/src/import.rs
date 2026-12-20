//! Importing the models of a content folder into its cache.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use coriolis_core::content::{
    COLLISION_KIND, CacheKind, ContentFolders, ContentPath, ContentProblem, Dependency,
    DependencyReading, FileFingerprints, InvalidCollision, LocateError, MODELS_DIRECTORY,
    ModelSettings, cache_file_bytes, list_model_sources, read_cache_file,
};
use coriolis_core::data::parse_record;
use coriolis_core::encoded_texture::EncodedTexture;
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::image::Image;
use coriolis_geometry::{GeometryError, ReductionSettings};
use thiserror::Error;

use crate::collision::build_collision;
use crate::compression::CompressionQuality;
use crate::drawn::TextureKey;
use crate::model::{DRAWING_KIND, ImportedModel};
use crate::source::{SourceProblem, read_source};
use crate::texture::decode_png;

/// The folder of the cache that holds each texture once, under its
/// fingerprint.
const TEXTURES_DIRECTORY: &str = "textures";

/// The extension of the drawing file of a model in the cache.
const DRAWING_EXTENSION: &str = "drawing";

/// The extension of a texture in the cache.
const TEXTURE_EXTENSION: &str = "png";

/// The extension of a texture encoded for the graphics card in the cache.
const ENCODED_EXTENSION: &str = "texture";

/// What the name of a texture encoded for the graphics card says of how
/// carefully it was compressed.
fn quality_name(quality: CompressionQuality) -> &'static str {
    match quality {
        CompressionQuality::Fast => "fast",
        CompressionQuality::High => "high",
    }
}

/// The kind of the cache file of a texture encoded for the graphics card:
/// its encoding, its size and every level, as `EncodedTexture` writes
/// them.
pub const ENCODED_TEXTURE_KIND: CacheKind = CacheKind {
    magic: *b"CORITEXR",
    version: 1,
};

/// The extension of a file of the cache while it is being written. It
/// takes its name once whole, so that a file of the cache is never read
/// half written.
const TEMPORARY_EXTENSION: &str = "tmp";

/// Reason a model could not be imported or read back from the cache.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ImportProblem {
    /// Its source cannot be used.
    #[error("{0}")]
    Source(#[from] SourceProblem),
    /// One of its parts could not be cut into clusters.
    #[error("the triangles of the material \"{material}\" cannot be prepared for drawing: {error}")]
    Geometry {
        /// The material of the part.
        material: String,
        /// What went wrong.
        error: GeometryError,
    },
    /// Its settings file cannot be used.
    #[error("its settings file {file} cannot be used: {reason}")]
    Settings {
        /// The settings file, as its path in the content.
        file: String,
        /// What is wrong with it.
        reason: String,
    },
    /// What it is collided against could not be put together.
    #[error("its collision cannot be prepared: {0}")]
    Collision(#[from] InvalidCollision),
    /// The cache could not be written or read.
    #[error("the cache file {file} could not be {action}: {reason}")]
    Cache {
        /// The file of the cache.
        file: PathBuf,
        /// What was being done: "written" or "read".
        action: &'static str,
        /// What the operating system or the reading reported.
        reason: String,
    },
}

/// A model that could not be imported, and why.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{file}: {problem}")]
pub struct ImportError {
    /// The source of the model, as its path in the content.
    pub file: String,
    /// What went wrong.
    pub problem: ImportProblem,
}

/// What importing a model came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportOutcome {
    /// The model was converted and the cache written.
    Imported,
    /// The cache already held the model as its source is now.
    UpToDate,
}

/// A model that is in the cache as its source is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    /// Whether anything had to be converted.
    pub outcome: ImportOutcome,
    /// What tells this version of the model in the cache from any other:
    /// the fingerprint of its drawing file.
    pub identity: Fingerprint,
    /// What did not prevent the import but will look wrong.
    pub warnings: Vec<String>,
}

/// What the importer remembers of a model it found current, so that
/// finding it current again reads nothing but dates.
#[derive(Debug, Clone)]
struct Known {
    identity: Fingerprint,
    /// The fingerprint of its collision file.
    collision: Fingerprint,
    dependencies: Vec<Dependency>,
    warnings: Vec<String>,
}

/// What importing a whole content folder came to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportReport {
    /// Each model with what became of it, in the order of their paths.
    pub models: Vec<(ContentPath, Result<Imported, ImportError>)>,
    /// What could not even be listed.
    pub problems: Vec<ContentProblem>,
}

impl ImportReport {
    /// Number of models that had to be converted.
    #[must_use]
    pub fn imported_count(&self) -> usize {
        self.count(
            |result| matches!(result, Ok(imported) if imported.outcome == ImportOutcome::Imported),
        )
    }

    /// Number of models the cache already held as they are.
    #[must_use]
    pub fn up_to_date_count(&self) -> usize {
        self.count(
            |result| matches!(result, Ok(imported) if imported.outcome == ImportOutcome::UpToDate),
        )
    }

    /// Number of models that could not be imported, plus what could not
    /// be listed.
    #[must_use]
    pub fn failure_count(&self) -> usize {
        self.count(Result::is_err) + self.problems.len()
    }

    fn count(&self, is_counted: impl Fn(&Result<Imported, ImportError>) -> bool) -> usize {
        self.models
            .iter()
            .filter(|(_, result)| is_counted(result))
            .count()
    }
}

/// Turns the models of a content folder into what the engine draws, and
/// keeps the result in the cache.
#[derive(Debug)]
pub struct Importer {
    folders: ContentFolders,
    fingerprints: FileFingerprints,
    known: HashMap<ContentPath, Known>,
}

impl Importer {
    /// An importer for the content and the cache of `folders`.
    #[must_use]
    pub fn new(folders: ContentFolders) -> Self {
        Self {
            folders,
            fingerprints: FileFingerprints::default(),
            known: HashMap::new(),
        }
    }

    /// The folders this importer reads and writes.
    #[must_use]
    pub fn folders(&self) -> &ContentFolders {
        &self.folders
    }

    /// Where the drawing file of a model is in the cache.
    #[must_use]
    pub fn drawing_file(&self, model: &ContentPath) -> PathBuf {
        model
            .with_extension(DRAWING_EXTENSION)
            .under(&self.folders.imported.join(MODELS_DIRECTORY))
    }

    /// Where a texture is in the cache.
    #[must_use]
    pub fn texture_file(&self, texture: Fingerprint) -> PathBuf {
        self.folders
            .imported
            .join(TEXTURES_DIRECTORY)
            .join(format!("{texture}.{TEXTURE_EXTENSION}"))
    }

    /// Where a texture encoded for the graphics card at `quality` is in
    /// the cache.
    #[must_use]
    pub fn encoded_texture_file(&self, key: &TextureKey, quality: CompressionQuality) -> PathBuf {
        self.folders.imported.join(TEXTURES_DIRECTORY).join(format!(
            "{}.{}.{ENCODED_EXTENSION}",
            key.fingerprint(),
            quality_name(quality)
        ))
    }

    /// The texture of `key` as the cache holds it encoded at `quality`, or
    /// none when it holds no such file or a file that cannot be used: it is
    /// then made again.
    #[must_use]
    pub fn load_encoded_texture(
        &self,
        key: &TextureKey,
        quality: CompressionQuality,
    ) -> Option<EncodedTexture> {
        let bytes = fs::read(self.encoded_texture_file(key, quality)).ok()?;
        let cached = read_cache_file(&bytes, ENCODED_TEXTURE_KIND).ok()?;
        let texture = EncodedTexture::from_bytes(cached.body).ok()?;
        (texture.encoding() == key.encoding).then_some(texture)
    }

    /// Keeps the texture of `key` encoded at `quality` in the cache.
    ///
    /// # Errors
    ///
    /// Fails when the cache cannot be written.
    pub fn store_encoded_texture(
        &self,
        key: &TextureKey,
        quality: CompressionQuality,
        texture: &EncodedTexture,
    ) -> Result<(), ImportProblem> {
        let bytes = cache_file_bytes(ENCODED_TEXTURE_KIND, &[], &texture.to_bytes());
        write_whole(&self.encoded_texture_file(key, quality), &bytes)
    }

    /// Takes the texture of `key` encoded at `quality` out of the cache,
    /// once a better one replaced it. A file that cannot be removed only
    /// takes room.
    pub fn forget_encoded_texture(&self, key: &TextureKey, quality: CompressionQuality) {
        let _ = fs::remove_file(self.encoded_texture_file(key, quality));
    }

    /// Makes sure the cache holds the model of the content file `source`
    /// as that file is now: nothing is converted when it already does.
    ///
    /// # Errors
    ///
    /// Fails when the source cannot be used or the cache cannot be
    /// written. The cache then keeps what it held.
    pub fn import(&mut self, source: &ContentPath) -> Result<Imported, ImportError> {
        let model = source.without_extension();
        if let Some(imported) = self.reuse(&model) {
            return Ok(imported);
        }
        self.convert(source, &model).map_err(|problem| ImportError {
            file: source.to_string(),
            problem,
        })
    }

    /// What the cache holds of a model, when it holds it as its sources
    /// are now.
    fn reuse(&mut self, model: &ContentPath) -> Option<Imported> {
        let file = self.drawing_file(model);
        let content = self.folders.content.clone();
        let identity = self.fingerprints.of(&file).ok()?;
        let collision = self
            .fingerprints
            .of(&self.folders.collision_file(model))
            .ok()?;
        if let Some(known) = self.known.get(model)
            && known.identity == identity
            && known.collision == collision
            && self.fingerprints.are_current(&content, &known.dependencies)
        {
            return Some(Imported {
                outcome: ImportOutcome::UpToDate,
                identity,
                warnings: known.warnings.clone(),
            });
        }
        // Anything wrong with the cache means importing again: a cache is
        // never trusted further than it can be checked.
        let bytes = fs::read(&file).ok()?;
        let cached = read_cache_file(&bytes, DRAWING_KIND).ok()?;
        if !self
            .fingerprints
            .are_current(&content, &cached.dependencies)
        {
            return None;
        }
        let drawn = ImportedModel::from_bytes(cached.body).ok()?;
        if !drawn
            .textures()
            .into_iter()
            .all(|texture| self.texture_file(texture).is_file())
        {
            return None;
        }
        // Both files of a model are written from the same sources: a
        // collision file made from others is not this model's.
        let collided = self.folders.cached_collision(model).ok()?;
        if collided.dependencies != cached.dependencies {
            return None;
        }
        let identity = Fingerprint::of(&bytes);
        self.known.insert(
            model.clone(),
            Known {
                identity,
                collision: collided.identity,
                dependencies: cached.dependencies,
                warnings: drawn.warnings.clone(),
            },
        );
        Some(Imported {
            outcome: ImportOutcome::UpToDate,
            identity,
            warnings: drawn.warnings,
        })
    }

    /// Converts a model and writes it to the cache.
    fn convert(
        &mut self,
        source: &ContentPath,
        model: &ContentPath,
    ) -> Result<Imported, ImportProblem> {
        let mut read = read_source(&self.folders.content, source)?;
        let settings = self.read_settings(model, &mut read.dependencies)?;
        let collision = build_collision(&read.parts, read.hulls, settings.collision)?;
        let reduction = ReductionSettings {
            reduction: settings.reduction,
            keep_seams: settings.keep_seams,
        };
        let drawn = ImportedModel::build(read.parts, read.warnings, reduction)
            .map_err(|(material, error)| ImportProblem::Geometry { material, error })?;
        for (fingerprint, png) in &read.textures {
            let file = self.texture_file(*fingerprint);
            if !file.is_file() {
                write_whole(&file, png)?;
            }
        }
        // The drawing file is written last: it is the one that says the
        // model is in the cache.
        let collision_bytes =
            cache_file_bytes(COLLISION_KIND, &read.dependencies, &collision.to_bytes());
        write_whole(&self.folders.collision_file(model), &collision_bytes)?;
        let bytes = cache_file_bytes(DRAWING_KIND, &read.dependencies, &drawn.to_bytes());
        write_whole(&self.drawing_file(model), &bytes)?;
        let identity = Fingerprint::of(&bytes);
        self.known.insert(
            model.clone(),
            Known {
                identity,
                collision: Fingerprint::of(&collision_bytes),
                dependencies: read.dependencies,
                warnings: drawn.warnings.clone(),
            },
        );
        Ok(Imported {
            outcome: ImportOutcome::Imported,
            identity,
            warnings: drawn.warnings,
        })
    }

    /// Reads the settings of a model from the optional file beside its
    /// source, and notes that the model depends on what import reads in
    /// that file, whether or not it exists.
    fn read_settings(
        &self,
        model: &ContentPath,
        dependencies: &mut Vec<Dependency>,
    ) -> Result<ModelSettings, ImportProblem> {
        let file = ModelSettings::file_of(model);
        let unusable = |reason: String| ImportProblem::Settings {
            file: file.to_string(),
            reason,
        };
        let text = match file.locate(&self.folders.content) {
            Ok(path) => {
                Some(fs::read_to_string(path).map_err(|error| unusable(error.to_string()))?)
            }
            Err(LocateError::Missing) => None,
            Err(error) => return Err(unusable(error.to_string())),
        };
        dependencies.push(Dependency {
            file: file.clone(),
            reading: DependencyReading::ImportSettings,
            fingerprint: Some(text.as_deref().map_or_else(
                || ModelSettings::default().fingerprint_for_import(),
                ModelSettings::import_fingerprint,
            )),
        });
        match text {
            Some(text) => {
                parse_record::<ModelSettings>(&text).map_err(|error| unusable(error.to_string()))
            }
            None => Ok(ModelSettings::default()),
        }
    }

    /// Reads a model back from the cache, as it was last imported.
    ///
    /// # Errors
    ///
    /// Fails when the cache does not hold the model or holds a damaged
    /// file.
    pub fn load(&self, model: &ContentPath) -> Result<ImportedModel, ImportError> {
        let file = self.drawing_file(model);
        let unreadable = |reason: String| ImportError {
            file: model.to_string(),
            problem: unread(&file, reason),
        };
        let bytes = fs::read(&file).map_err(|error| unreadable(error.to_string()))?;
        let cached =
            read_cache_file(&bytes, DRAWING_KIND).map_err(|error| unreadable(error.to_string()))?;
        ImportedModel::from_bytes(cached.body).map_err(|error| unreadable(error.to_string()))
    }

    /// Reads a texture back from the cache and decodes it.
    ///
    /// # Errors
    ///
    /// Fails when the cache does not hold the texture, or holds a file
    /// that is no longer the one it was written as.
    pub fn load_texture(&self, texture: Fingerprint) -> Result<Image, ImportProblem> {
        let file = self.texture_file(texture);
        let bytes = fs::read(&file).map_err(|error| unread(&file, error.to_string()))?;
        if Fingerprint::of(&bytes) != texture {
            return Err(unread(&file, "it is damaged".to_owned()));
        }
        decode_png(&bytes).map_err(|error| unread(&file, error.to_string()))
    }

    /// Imports every model of the content folder.
    pub fn import_all(&mut self) -> ImportReport {
        let listing = list_model_sources(&self.folders.content);
        let mut report = ImportReport {
            models: Vec::with_capacity(listing.files.len()),
            problems: listing.problems,
        };
        for (place, source) in listing.files.iter().enumerate() {
            let model = source.without_extension();
            let has_twin = |other: Option<&ContentPath>| {
                other.is_some_and(|other| other.without_extension() == model)
            };
            // Sources come in the order of their paths: the two variants
            // of one model follow each other.
            if place > 0 && has_twin(listing.files.get(place - 1)) {
                continue;
            }
            let result = if has_twin(listing.files.get(place + 1)) {
                Err(ImportError {
                    file: source.to_string(),
                    problem: SourceProblem::Locate(LocateError::TwoSources).into(),
                })
            } else {
                self.import(source)
            };
            report.models.push((model, result));
        }
        report
    }
}

fn unread(file: &Path, reason: String) -> ImportProblem {
    ImportProblem::Cache {
        file: file.to_owned(),
        action: "read",
        reason,
    }
}

/// Writes a file of the cache so that it is either absent, as it was, or
/// whole: under another name first, then renamed.
fn write_whole(file: &Path, bytes: &[u8]) -> Result<(), ImportProblem> {
    let write = || -> io::Result<()> {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        let mut temporary = file.as_os_str().to_owned();
        temporary.push(".");
        temporary.push(TEMPORARY_EXTENSION);
        fs::write(&temporary, bytes)?;
        fs::rename(&temporary, file)
    };
    write().map_err(|error| ImportProblem::Cache {
        file: file.to_owned(),
        action: "written",
        reason: error.to_string(),
    })
}
