//! What a program that shows a map needs of the content: the objects the
//! map places, with the models and the textures that draw them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use coriolis_core::content::{
    ContentFolders, ContentPath, ContentProblem, DEFAULT_DETAIL, Disappearance, MapEntry,
    MaterialFiles, ModelCollision, ModelSettings, PlacedCollision, PlacedLight, PlacedObject,
    material_file, read_map, read_material,
};
use coriolis_core::data::DataError;
use coriolis_core::encoded_texture::EncodedTexture;
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::image::Image;
use coriolis_core::math::Mat4;
use coriolis_core::texture::MipChain;

use crate::compression::{CompressionQuality, encode, has_qualities};
use crate::drawn::{ImageSource, MaterialDrawing, TextureKey, resolve_layers, resolve_material};
use crate::import::Importer;
use crate::material::GltfMaterial;
use crate::model::ImportedModel;
use crate::texture::decode_png;

/// Why an image that changed between being fingerprinted and being read
/// is not used.
const CHANGED_WHILE_READ: &str = "it changed while it was read: it is read again in a moment";

/// One model placed in the world.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedModel {
    /// The model, as its path in the content without extension.
    pub model: ContentPath,
    /// Takes the model's own space to the world.
    pub world_from_local: Mat4,
    /// How much farther than the engine would choose this copy keeps each
    /// level of detail: its own setting, else its model's.
    pub detail: f32,
    /// How many levels of detail this copy uses, the full model included:
    /// its own setting, else its model's; all when neither says.
    pub lod_count: Option<u32>,
    /// Whether this copy cross-fades between two levels of detail: its own
    /// setting, else its model's.
    pub fade: bool,
    /// Whether this copy may stop being drawn when it looks small and far:
    /// its own setting, else its model's.
    pub disappears: Disappearance,
    /// The lights this copy brings, in the world: those of its model's
    /// settings as this copy overrides them. A light whose `glow` names a
    /// material makes that material of this copy glow with it.
    pub lights: Vec<PlacedLight>,
}

/// How a reader of a map makes the textures it hands over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TexturePace {
    /// A texture that is not in the cache yet is compressed fast, so that
    /// it shows at once, then at high quality by [`MapReader::refine`],
    /// one texture at a time. What a client that is played does.
    FastThenHigh,
    /// Every texture is compressed at high quality before it is handed
    /// over: slower, but the same every time, as reference images need.
    HighAtOnce,
}

/// What compressing a texture again at high quality came to.
#[derive(Debug, Clone, PartialEq)]
pub struct Refinement {
    /// The texture, as a material names it.
    pub key: TextureKey,
    /// It encoded at high quality, to replace its fast compression, or
    /// none when it could not be made: the fast one then stays until the
    /// texture is read again.
    pub texture: Option<EncodedTexture>,
    /// What went wrong, each with its file.
    pub problems: Vec<ContentProblem>,
}

/// What reading a map found, compared with the reading before: what is
/// placed now, and only the models and the textures that are new or
/// changed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MapUpdate {
    /// The models to draw from now on under their name, new or changed.
    pub models: Vec<(ContentPath, ImportedModel)>,
    /// The textures the materials of the placed models read that were not
    /// handed over yet, encoded for the graphics card with their smaller
    /// versions. A texture that is still to be refined comes back from
    /// [`MapReader::refine`].
    pub textures: Vec<(TextureKey, EncodedTexture)>,
    /// Every material the placed models wear now, by name, with the
    /// content's material file laid over the glTF's. A texture named here
    /// was handed over in this update or an earlier one, unless it could
    /// not be read; textures no material names any more can be let go of.
    pub materials: Vec<(String, MaterialDrawing)>,
    /// Everything the map places now. A model named here was handed over
    /// in this update or an earlier one; models that are no longer named
    /// can be let go of, and textures no model wears any more as well.
    pub placed: Vec<PlacedModel>,
    /// What everything the map places now is collided against, in the
    /// order of `placed`.
    pub collisions: Vec<PlacedCollision>,
    /// The lights the map places by hand, each a file of its folder, in the
    /// order of their files. The lights the placed models bring are with
    /// each of them in `placed`.
    pub lights: Vec<PlacedLight>,
    /// What is wrong with the content, each with its file.
    pub problems: Vec<ContentProblem>,
    /// How long the reading took.
    pub duration: Duration,
}

/// What a part of a model says of its material.
#[derive(Debug, Clone)]
struct PartMaterial {
    name: String,
    gltf: GltfMaterial,
    tangents_computed: bool,
    has_second_uvs: bool,
    has_colours: bool,
}

/// A PNG file of the content as last fingerprinted: the time it was
/// written and its length tell whether it must be read again.
#[derive(Debug, Clone, Copy)]
struct KnownFile {
    modified: SystemTime,
    length: u64,
    fingerprint: Fingerprint,
}

/// A model as it was last handed over.
#[derive(Debug, Clone)]
struct HandedOver {
    /// Which version of the model in the cache.
    identity: Fingerprint,
    parts: Vec<PartMaterial>,
    collision: Arc<ModelCollision>,
    /// Which version of its collision in the cache.
    collision_identity: Fingerprint,
}

/// Reads a map again and again, importing what changed and keeping what
/// worked when a file turns out broken: a bad export or a badly written
/// placed object never takes anything off the screen.
#[derive(Debug)]
pub struct MapReader {
    importer: Importer,
    /// The name of the map: its folder under the maps of the content.
    map: String,
    /// What each file of the map last placed when it could be read.
    placements: BTreeMap<ContentPath, MapEntry>,
    models: HashMap<ContentPath, HandedOver>,
    /// The textures handed over and still named by a material.
    textures: HashSet<TextureKey>,
    /// How textures are made.
    pace: TexturePace,
    /// The textures handed over in their fast compression, waiting for
    /// their high-quality one, with where their image comes from, the
    /// first to refine first.
    refining: Vec<(TextureKey, ImageSource)>,
    /// The PNG files of the content that material files name.
    files: HashMap<ContentPath, KnownFile>,
    /// The settings of each placed model as last read when they could be:
    /// what is read when a model is drawn needs no import.
    settings: HashMap<ContentPath, ModelSettings>,
}

impl MapReader {
    /// A reader of the map named `map` in the content of `folders`, which
    /// makes textures at `pace`.
    #[must_use]
    pub fn new(folders: ContentFolders, map: &str, pace: TexturePace) -> Self {
        Self {
            importer: Importer::new(folders),
            map: map.to_owned(),
            placements: BTreeMap::new(),
            models: HashMap::new(),
            textures: HashSet::new(),
            pace,
            refining: Vec::new(),
            files: HashMap::new(),
            settings: HashMap::new(),
        }
    }

    /// The folders this reader reads and writes.
    #[must_use]
    pub fn folders(&self) -> &ContentFolders {
        self.importer.folders()
    }

    /// Number of textures handed over in their fast compression that wait
    /// for their high-quality one.
    #[must_use]
    pub fn refining_count(&self) -> usize {
        self.refining.len()
    }

    /// Compresses at high quality the texture that has waited longest in
    /// its fast compression, keeps it in the cache and gives it, to replace
    /// the fast one. Nothing when no texture waits.
    pub fn refine(&mut self) -> Option<Refinement> {
        if self.refining.is_empty() {
            return None;
        }
        let (key, source) = self.refining.remove(0);
        let content = self.importer.folders().content.clone();
        let mut problems = Vec::new();
        let texture = self.make_texture(
            &key,
            &source,
            &content,
            CompressionQuality::High,
            &mut problems,
        );
        // The fast one goes once the high-quality one is kept instead.
        if texture.is_some() && problems.is_empty() {
            self.importer
                .forget_encoded_texture(&key, CompressionQuality::Fast);
        }
        Some(Refinement {
            key,
            texture,
            problems,
        })
    }

    /// Imports whatever changed in the content and reads the map.
    pub fn read(&mut self) -> MapUpdate {
        let started = Instant::now();
        let mut update = MapUpdate::default();
        self.read_placements(&mut update.problems);

        let report = self.importer.import_all();
        update.problems.extend(report.problems);
        // Each model of the content with the version the cache holds of
        // it, or none when it could not be imported.
        let mut versions = HashMap::with_capacity(report.models.len());
        for (model, result) in report.models {
            let version = match result {
                Ok(imported) => {
                    update.problems.extend(
                        imported
                            .warnings
                            .iter()
                            .map(|warning| ContentProblem::new(model.as_str(), warning)),
                    );
                    Some(imported.identity)
                }
                Err(error) => {
                    update
                        .problems
                        .push(ContentProblem::new(error.file, &error.problem));
                    None
                }
            };
            versions.insert(model, version);
        }

        let mut placed_models = HashSet::new();
        let placements = std::mem::take(&mut self.placements);
        let objects = || {
            placements.iter().filter_map(|(file, entry)| match entry {
                MapEntry::Object(object) => Some((file, object)),
                MapEntry::Light(_) => None,
            })
        };
        self.read_settings(objects().map(|(_, object)| object));
        update.lights = map_lights(placements.values());
        for (file, object) in objects() {
            let Ok(model) = object.model_path() else {
                continue;
            };
            match versions.get(&model) {
                Some(Some(version)) => self.hand_over(&model, *version, &mut update),
                // Its import failed, which is already reported.
                Some(None) => {}
                None => update.problems.push(ContentProblem::new(
                    file.as_str(),
                    &format!("it places the model \"{model}\", which the content does not hold"),
                )),
            }
            // A model that broke or went away stays as it last worked.
            if let Some(known) = self.models.get(&model) {
                let world_from_local = object.world_from_local();
                let settings = self.settings.get(&model);
                let disappears = object.disappearance(settings);
                let lights = copy_lights(file, object, settings, &mut update.problems);
                update.placed.push(PlacedModel {
                    model: model.clone(),
                    world_from_local,
                    detail: object
                        .detail
                        .or(settings.map(|settings| settings.detail))
                        .unwrap_or(DEFAULT_DETAIL),
                    lod_count: object
                        .lod_count
                        .or(settings.and_then(|settings| settings.lod_count)),
                    fade: object
                        .fade
                        .or(settings.map(|settings| settings.fade))
                        .unwrap_or(true),
                    disappears,
                    lights,
                });
                update.collisions.push(PlacedCollision {
                    model: model.clone(),
                    world_from_local,
                    collision: Arc::clone(&known.collision),
                    identity: known.collision_identity,
                    disappears,
                });
                placed_models.insert(model);
            }
        }
        self.placements = placements;

        self.models.retain(|model, _| placed_models.contains(model));
        self.settings
            .retain(|model, _| placed_models.contains(model));
        self.resolve_materials(&mut update);
        update.problems.sort();
        update.problems.dedup();
        update.duration = started.elapsed();
        update
    }

    /// Reads the files of the map. A file that cannot be read keeps what
    /// it placed before.
    fn read_placements(&mut self, problems: &mut Vec<ContentProblem>) {
        let map = read_map(&self.importer.folders().content, &self.map);
        problems.extend(map.problems);
        let mut placements = BTreeMap::new();
        for file in map.files {
            match file.entry {
                Ok(entry) => {
                    placements.insert(file.file, entry);
                }
                Err(error) => {
                    let kept = self.placements.get(&file.file).cloned();
                    let consequence = match kept {
                        Some(MapEntry::Object(_)) => "the object stays where it was",
                        Some(MapEntry::Light(_)) => "the light stays as it was",
                        None => "it places nothing",
                    };
                    problems.push(ContentProblem::new(
                        file.file.as_str(),
                        &format!("{error} ({consequence})"),
                    ));
                    if let Some(kept) = kept {
                        placements.insert(file.file, kept);
                    }
                }
            }
        }
        self.placements = placements;
    }

    /// Reads the settings of each model placed by `placements`. A file that
    /// cannot be read keeps the settings it gave before: importing the
    /// model reports what is wrong with it.
    fn read_settings<'a>(&mut self, placements: impl Iterator<Item = &'a PlacedObject>) {
        let content = self.importer.folders().content.clone();
        for object in placements {
            let Ok(model) = object.model_path() else {
                continue;
            };
            if let Some(settings) = ModelSettings::read(&content, &model) {
                self.settings.insert(model, settings);
            }
        }
    }

    /// Adds a model to an update unless that version of it was handed over
    /// already.
    fn hand_over(&mut self, model: &ContentPath, version: Fingerprint, update: &mut MapUpdate) {
        if self
            .models
            .get(model)
            .is_some_and(|known| known.identity == version)
        {
            return;
        }
        let drawn = match self.importer.load(model) {
            Ok(drawn) => drawn,
            Err(error) => {
                update
                    .problems
                    .push(ContentProblem::new(error.file, &error.problem));
                return;
            }
        };
        let collided = match self.importer.folders().cached_collision(model) {
            Ok(collided) => collided,
            Err(error) => {
                update
                    .problems
                    .push(ContentProblem::new(model.as_str(), &error));
                return;
            }
        };
        self.models.insert(
            model.clone(),
            HandedOver {
                identity: version,
                parts: drawn
                    .parts
                    .iter()
                    .map(|part| PartMaterial {
                        name: part.material.clone(),
                        gltf: part.gltf.clone(),
                        tangents_computed: part.tangents_computed,
                        has_second_uvs: part.has_second_uvs,
                        has_colours: part.has_colours,
                    })
                    .collect(),
                collision: Arc::new(collided.collision),
                collision_identity: collided.identity,
            },
        );
        update.models.push((model.clone(), drawn));
    }

    /// Resolves every material the placed models wear, adds them to an
    /// update with the textures they read that were not handed over yet,
    /// and lets go of the textures no material reads any more.
    fn resolve_materials(&mut self, update: &mut MapUpdate) {
        // Models are looked at in the order of their names, so that the
        // same content always gives the same material when two models
        // describe one differently.
        let mut models: Vec<(&ContentPath, &HandedOver)> = self.models.iter().collect();
        models.sort_unstable_by_key(|(model, _)| *model);
        let described = described_materials(&models, &mut update.problems);
        let content = self.importer.folders().content.clone();
        let files = MaterialFiles::read(&content, described.keys().copied());
        let mut sources: HashMap<Fingerprint, ImageSource> = HashMap::new();
        let mut materials: HashMap<String, MaterialDrawing> = HashMap::new();
        for (name, read) in files.materials {
            let Some((_, gltf)) = described.get(name.as_str()) else {
                continue;
            };
            let where_ =
                material_file(&name).map_or_else(|_| name.clone(), |file| file.to_string());
            let file = read.unwrap_or_else(|reason| {
                update.problems.push(ContentProblem::new(
                    where_.clone(),
                    &format!("{reason} (the material is drawn as the model exports it)"),
                ));
                None
            });
            let mut fingerprint =
                |path: &ContentPath| fingerprint_of(&mut self.files, &content, path);
            let resolved = if let Some(layers) = file.as_ref().and_then(|file| file.layers.as_ref())
            {
                resolve_layers(
                    layers,
                    &mut |layer| read_material(&content, layer),
                    &|layer| described.get(layer).map(|(_, gltf)| (*gltf).clone()),
                    &mut fingerprint,
                )
            } else {
                resolve_material(gltf, file.as_ref(), &mut fingerprint).into()
            };
            update.problems.extend(
                resolved
                    .problems
                    .iter()
                    .map(|problem| ContentProblem::new(where_.clone(), problem)),
            );
            sources.extend(resolved.images);
            materials.insert(name, resolved.drawing);
        }
        for (model, handed) in &models {
            for part in &handed.parts {
                let Some(material) = materials.get(&part.name) else {
                    continue;
                };
                update.problems.extend(
                    part_problems(part, material)
                        .map(|problem| ContentProblem::new(model.as_str(), &problem)),
                );
            }
        }

        let needed: HashSet<TextureKey> = materials
            .values()
            .flat_map(MaterialDrawing::textures)
            .collect();
        for key in &needed {
            if self.textures.contains(key) {
                continue;
            }
            let Some(source) = sources.get(&key.image) else {
                continue;
            };
            if let Some(texture) = self.supply_texture(key, source, &content, &mut update.problems)
            {
                update.textures.push((*key, texture));
                self.textures.insert(*key);
            }
        }
        self.textures.retain(|key| needed.contains(key));
        self.refining.retain(|(key, _)| needed.contains(key));
        let named: HashSet<&ContentPath> = sources
            .values()
            .filter_map(|source| match source {
                ImageSource::Content(path) => Some(path),
                ImageSource::Cache(_) => None,
            })
            .collect();
        self.files.retain(|path, _| named.contains(path));
        let mut materials: Vec<(String, MaterialDrawing)> = materials.into_iter().collect();
        materials.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
        update.materials = materials;
    }

    /// The texture of `key` encoded for the graphics card: from the cache
    /// at high quality when it holds it, else made. At the pace
    /// [`TexturePace::FastThenHigh`], a texture that has qualities is made
    /// or taken from the cache in its fast compression and waits to be
    /// refined. What goes wrong is added to `problems`.
    fn supply_texture(
        &mut self,
        key: &TextureKey,
        source: &ImageSource,
        content: &Path,
        problems: &mut Vec<ContentProblem>,
    ) -> Option<EncodedTexture> {
        if let Some(texture) = self
            .importer
            .load_encoded_texture(key, CompressionQuality::High)
        {
            return Some(texture);
        }
        let refines = self.pace == TexturePace::FastThenHigh && has_qualities(key.encoding);
        if !refines {
            return self.make_texture(key, source, content, CompressionQuality::High, problems);
        }
        let texture = self
            .importer
            .load_encoded_texture(key, CompressionQuality::Fast)
            .or_else(|| {
                self.make_texture(key, source, content, CompressionQuality::Fast, problems)
            })?;
        self.refining.push((*key, source.clone()));
        Some(texture)
    }

    /// Makes the texture of `key` from its image, encoded at `quality`,
    /// and keeps it in the cache. What goes wrong is added to `problems`:
    /// a texture that could not be kept in the cache is still given.
    fn make_texture(
        &self,
        key: &TextureKey,
        source: &ImageSource,
        content: &Path,
        quality: CompressionQuality,
        problems: &mut Vec<ContentProblem>,
    ) -> Option<EncodedTexture> {
        let image = match self.load_image(key.image, source, content) {
            Ok(image) => image,
            Err((file, reason)) => {
                problems.push(ContentProblem::new(file, &reason));
                return None;
            }
        };
        let mips = MipChain::build(image, key.role, key.cutout());
        let texture = match encode(&mips, key.encoding, quality) {
            Ok(texture) => texture,
            Err(error) => {
                problems.push(ContentProblem::new(self.source_name(source), &error));
                return None;
            }
        };
        if let Err(problem) = self.importer.store_encoded_texture(key, quality, &texture) {
            problems.push(ContentProblem::new(self.source_name(source), &problem));
        }
        Some(texture)
    }

    /// The file an image comes from, to name it in a problem.
    fn source_name(&self, source: &ImageSource) -> String {
        match source {
            ImageSource::Cache(image) => self.importer.texture_file(*image).display().to_string(),
            ImageSource::Content(path) => path.to_string(),
        }
    }

    /// Reads the image of a texture, or says which file could not be read
    /// and why. An image that is no longer the one fingerprinted as
    /// `image` is refused: it changed since, and is read again with the
    /// change.
    fn load_image(
        &self,
        image: Fingerprint,
        source: &ImageSource,
        content: &Path,
    ) -> Result<Image, (String, String)> {
        match source {
            ImageSource::Cache(image) => self
                .importer
                .load_texture(*image)
                .map_err(|problem| (problem.to_string(), problem.to_string())),
            ImageSource::Content(path) => {
                let read = path
                    .locate(content)
                    .map_err(|error| error.to_string())
                    .and_then(|file| fs::read(file).map_err(|error| error.to_string()))
                    .and_then(|bytes| {
                        if Fingerprint::of(&bytes) == image {
                            decode_png(&bytes).map_err(|error| error.to_string())
                        } else {
                            Err(CHANGED_WHILE_READ.to_owned())
                        }
                    });
                read.map_err(|reason| (path.to_string(), reason))
            }
        }
    }
}

/// What looks wrong when a part wears a material: a second UV map the
/// model does not have, a normal map over tangents the export left out, or
/// layers mixed by a vertex colour the model does not have.
fn part_problems(
    part: &PartMaterial,
    material: &MaterialDrawing,
) -> impl Iterator<Item = String> + use<> {
    let reads_second_uvs = material.maps().any(|map| map.second_uv);
    let has_normal_map = material
        .materials()
        .iter()
        .any(|material| material.normal_map.is_some());
    let name = &part.name;
    let missing_uvs = (reads_second_uvs && !part.has_second_uvs).then(|| {
        format!(
            "its material \"{name}\" reads a second UV map, which the model does not have: the \
             first stands in (add a second UV map in Blender)"
        )
    });
    let computed = (has_normal_map && part.tangents_computed).then(|| {
        format!(
            "its material \"{name}\" has a normal map but the model was exported without \
             tangents: they were worked out, which may show seams where the normal map was baked \
             otherwise (tick Data > Mesh > Tangents in Blender's glTF export)"
        )
    });
    let unpainted =
        (matches!(material, MaterialDrawing::Layered(_)) && !part.has_colours).then(|| {
            format!(
                "its material \"{name}\" is layered but the model has no vertex colour: every \
                 vertex counts as white, which shows the third layer (paint a Color Attribute \
                 in Blender and export it: Data > Mesh > Vertex Color, Active)"
            )
        });
    missing_uvs.into_iter().chain(computed).chain(unpainted)
}

/// The glTF material each material name stands for: the one the first of
/// `models` that wears it exports. A later model that exports it otherwise
/// adds a problem to `problems`.
fn described_materials<'a>(
    models: &[(&'a ContentPath, &'a HandedOver)],
    problems: &mut Vec<ContentProblem>,
) -> BTreeMap<&'a str, (&'a ContentPath, &'a GltfMaterial)> {
    let mut described: BTreeMap<&str, (&ContentPath, &GltfMaterial)> = BTreeMap::new();
    for (model, handed) in models {
        for part in &handed.parts {
            match described.get(part.name.as_str()) {
                None => {
                    described.insert(&part.name, (model, &part.gltf));
                }
                Some((first, gltf)) if **gltf != part.gltf => {
                    problems.push(ContentProblem::new(
                        model.as_str(),
                        &format!(
                            "its material \"{}\" is not exported as {first} exports it: \
                             {first}'s is drawn (give both the same material in Blender, \
                             or name them apart)",
                            part.name
                        ),
                    ));
                }
                Some(_) => {}
            }
        }
    }
    described
}

/// The fingerprint of a PNG file of the content, read again only when it
/// changed since it was last fingerprinted.
fn fingerprint_of(
    known: &mut HashMap<ContentPath, KnownFile>,
    content: &Path,
    path: &ContentPath,
) -> Result<Fingerprint, String> {
    let file = path.locate(content).map_err(|error| error.to_string())?;
    let metadata = fs::metadata(&file).map_err(|error| error.to_string())?;
    let modified = metadata.modified().map_err(|error| error.to_string())?;
    if let Some(found) = known
        .get(path)
        .filter(|found| found.modified == modified && found.length == metadata.len())
    {
        return Ok(found.fingerprint);
    }
    let bytes = fs::read(&file).map_err(|error| error.to_string())?;
    let fingerprint = Fingerprint::of(&bytes);
    known.insert(
        path.clone(),
        KnownFile {
            modified,
            length: metadata.len(),
            fingerprint,
        },
    );
    Ok(fingerprint)
}

/// The lights the map places itself, in the order of their files.
fn map_lights<'a>(entries: impl Iterator<Item = &'a MapEntry>) -> Vec<PlacedLight> {
    entries
        .filter_map(|entry| match entry {
            MapEntry::Light(light) => Some(light.placed(Mat4::IDENTITY)),
            MapEntry::Object(_) => None,
        })
        .collect()
}

/// The lights the copy of a model that `file` places brings, as the
/// model's `settings` declare them and the copy changes them; none, with a
/// problem added to `problems`, when the copy changes them wrongly.
fn copy_lights(
    file: &ContentPath,
    object: &PlacedObject,
    settings: Option<&ModelSettings>,
    problems: &mut Vec<ContentProblem>,
) -> Vec<PlacedLight> {
    settings.map_or_else(Vec::new, |settings| {
        object.placed_lights(settings).unwrap_or_else(|invalid| {
            problems.push(ContentProblem::new(
                file.as_str(),
                &format!("{} (this copy brings no light)", DataError::from(invalid)),
            ));
            Vec::new()
        })
    })
}
