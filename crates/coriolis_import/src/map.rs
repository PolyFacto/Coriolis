//! What a program that shows a map needs of the content: the objects the
//! map places, with the models and the textures that draw them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use coriolis_core::content::{
    ContentFolders, ContentPath, ContentProblem, DEFAULT_DETAIL, Disappearance, ModelCollision,
    ModelSettings, PlacedCollision, PlacedObject, read_map,
};
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::image::Image;
use coriolis_core::math::Mat4;

use crate::import::Importer;
use crate::model::ImportedModel;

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
}

/// What reading a map found, compared with the reading before: what is
/// placed now, and only the models and the textures that are new or
/// changed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MapUpdate {
    /// The models to draw from now on under their name, new or changed.
    pub models: Vec<(ContentPath, ImportedModel)>,
    /// The textures those models wear that were not handed over yet.
    pub textures: Vec<(Fingerprint, Image)>,
    /// Everything the map places now. A model named here was handed over
    /// in this update or an earlier one; models that are no longer named
    /// can be let go of, and textures no model wears any more as well.
    pub placed: Vec<PlacedModel>,
    /// What everything the map places now is collided against, in the
    /// order of `placed`.
    pub collisions: Vec<PlacedCollision>,
    /// What is wrong with the content, each with its file.
    pub problems: Vec<ContentProblem>,
    /// How long the reading took.
    pub duration: Duration,
}

/// A model as it was last handed over.
#[derive(Debug, Clone)]
struct HandedOver {
    /// Which version of the model in the cache.
    identity: Fingerprint,
    textures: Vec<Fingerprint>,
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
    placements: BTreeMap<ContentPath, PlacedObject>,
    models: HashMap<ContentPath, HandedOver>,
    textures: HashSet<Fingerprint>,
    /// The settings of each placed model as last read when they could be:
    /// what is read when a model is drawn needs no import.
    settings: HashMap<ContentPath, ModelSettings>,
}

impl MapReader {
    /// A reader of the map named `map` in the content of `folders`.
    #[must_use]
    pub fn new(folders: ContentFolders, map: &str) -> Self {
        Self {
            importer: Importer::new(folders),
            map: map.to_owned(),
            placements: BTreeMap::new(),
            models: HashMap::new(),
            textures: HashSet::new(),
            settings: HashMap::new(),
        }
    }

    /// The folders this reader reads and writes.
    #[must_use]
    pub fn folders(&self) -> &ContentFolders {
        self.importer.folders()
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
        self.read_settings(placements.values());
        for (file, object) in &placements {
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
        let worn: HashSet<Fingerprint> = self
            .models
            .values()
            .flat_map(|model| model.textures.iter().copied())
            .collect();
        self.textures.retain(|texture| worn.contains(texture));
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
            match file.object {
                Ok(object) => {
                    placements.insert(file.file, object);
                }
                Err(error) => {
                    let kept = self.placements.get(&file.file).cloned();
                    let consequence = if kept.is_some() {
                        "the object stays where it was"
                    } else {
                        "it places nothing"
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

    /// Adds a model to an update, with the textures it wears, unless that
    /// version of it was handed over already.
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
        let textures = drawn.textures();
        for texture in &textures {
            if self.textures.contains(texture) {
                continue;
            }
            match self.importer.load_texture(*texture) {
                Ok(image) => {
                    update.textures.push((*texture, image));
                    self.textures.insert(*texture);
                }
                Err(problem) => update
                    .problems
                    .push(ContentProblem::new(model.as_str(), &problem)),
            }
        }
        self.models.insert(
            model.clone(),
            HandedOver {
                identity: version,
                textures,
                collision: Arc::new(collided.collision),
                collision_identity: collided.identity,
            },
        );
        update.models.push((model.clone(), drawn));
    }
}
