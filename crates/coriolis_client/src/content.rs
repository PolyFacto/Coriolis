//! The imported content of the scene: the models its map places, read
//! and imported on a thread of its own, then handed to the renderer
//! between two frames, with what the scene is collided against from then
//! on.

use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use coriolis_core::content::{
    ContentFolders, ContentPath, ContentProblem, MaterialFiles, PlacedCollision,
    scenery_fingerprint,
};
use coriolis_core::data::WatchedRecord;
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::math::Vec3;
use coriolis_core::watch::ChangeWatcher;
use coriolis_import::{
    DEFAULT_MATERIAL, ImportedModel, MapReader, MapUpdate, PartTexture, PlacedModel,
};
use coriolis_physics::StaticCollisionWorld;
use coriolis_render::{Instance, MeshHandle, RenderError, Renderer, TextureHandle};
use coriolis_sim::surface::{MaterialSurfaces, SurfaceId, SurfaceTypes};

/// How long the content must stay untouched before it is read again.
/// Blender writes a file in several steps: reading between two of them
/// would import half a model.
const SETTLE_TIME: Duration = Duration::from_millis(300);

/// Pause between two looks at whether the content changed.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Milliseconds in a second, to log durations.
const MILLISECONDS_PER_SECOND: f64 = 1000.0;

/// Name of the thread that reads and imports the content.
const THREAD_NAME: &str = "content";

/// Where the problems of the renderer's table of textures are reported.
const TEXTURE_TABLE: &str = "textures";

/// Where a failure to build what the scene is collided against is
/// reported.
const COLLISIONS: &str = "collisions";

/// How long the content must have differed from the server's before the
/// screen says so. A server inside the client takes a new export a few
/// steps after the client drew it; that is no difference to report.
const MISMATCH_GRACE: Duration = Duration::from_secs(1);

/// Compares what this client collides against with what its server says
/// it collides against, both as the fingerprint of the placed models.
#[derive(Debug, Default)]
pub(crate) struct SceneryComparison {
    /// What this client collides against, once its content was read.
    local: Option<Fingerprint>,
    /// Since when that differs from the server's, while it does.
    differs_since: Option<Instant>,
}

impl SceneryComparison {
    /// Notes what this client collides against from now on.
    pub(crate) fn set_local(&mut self, local: Fingerprint) {
        self.local = Some(local);
    }

    /// Whether the server collides against the same placed models as this
    /// client, once both are known.
    pub(crate) fn matches(&self, server: Option<Fingerprint>) -> Option<bool> {
        self.local
            .zip(server)
            .map(|(local, server)| local == server)
    }

    /// Whether the screen should say that the content differs from the
    /// server's: it does, and has for longer than a server inside the
    /// client takes to follow.
    pub(crate) fn shows_mention(&mut self, server: Option<Fingerprint>, now: Instant) -> bool {
        if self.matches(server) != Some(false) {
            self.differs_since = None;
            return false;
        }
        let since = *self.differs_since.get_or_insert(now);
        now.saturating_duration_since(since) >= MISMATCH_GRACE
    }
}

/// What the map places and what follows from it, as the thread that
/// reads the content worked it out.
struct SceneUpdate {
    map: MapUpdate,
    /// The list of surface types as its file has it now.
    types: SurfaceTypes,
    /// The surface type of each material the placed models wear.
    surfaces: MaterialSurfaces,
    /// What the scene is collided against with what the map places, or
    /// why it could not be built: what was collided against then stays.
    scenery: Result<StaticCollisionWorld, String>,
}

/// What the thread that reads the content tells the frame loop.
enum Message {
    /// The map was read.
    Update(Box<SceneUpdate>),
    /// Changes of the content will not be noticed, and why.
    NotWatched(String),
}

/// Where the content of the scene stands, for the debug panel.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ContentStatus {
    /// Number of imported models the scene draws.
    pub(crate) models: usize,
    /// Number of parts of those models: one per material.
    pub(crate) parts: usize,
    /// Number of textures those models wear.
    pub(crate) textures: usize,
    /// Number of objects the map places.
    pub(crate) placed: usize,
    /// What is wrong with the content, each with its file.
    pub(crate) problems: Vec<ContentProblem>,
    /// The materials of the placed models that have no file yet, and so
    /// the default surface type: what is left to set.
    pub(crate) unset_materials: Vec<String>,
    /// When the content was last read, and how long reading it took.
    pub(crate) last_read: Option<(Instant, Duration)>,
    /// Whether the content is read again by itself when it changes.
    pub(crate) reimports: bool,
    /// Why changes of the content are not noticed, if they are not.
    pub(crate) watch_error: Option<String>,
}

/// One part of an imported model in the renderer.
#[derive(Debug, Clone, Copy)]
struct DrawnPart {
    mesh: MeshHandle,
    tint: Vec3,
    texture: PartTexture,
}

/// What a new reading of the content changes outside the renderer.
pub(crate) struct NewScenery {
    /// What the scene is collided against from now on.
    pub(crate) world: StaticCollisionWorld,
    /// What each placed model is collided against.
    pub(crate) placed: Vec<PlacedCollision>,
    /// The surface type of the materials of the placed models.
    pub(crate) surfaces: MaterialSurfaces,
    /// What tells this set of placed models from any other.
    pub(crate) fingerprint: Fingerprint,
}

/// The colour of a surface type in the "surface types" view.
pub(crate) fn surface_tint(types: &SurfaceTypes, surface: SurfaceId) -> Vec3 {
    Vec3::from(types.get(surface).colour)
}

/// The imported content of the scene, in the renderer.
pub(crate) struct SceneContent {
    messages: Receiver<Message>,
    /// Tells the thread whether to read the content again when it changes.
    reimports: Arc<AtomicBool>,
    /// Tells the thread to end.
    stops: Arc<AtomicBool>,
    /// A plain white texture, for the parts that have none: they show the
    /// colour of their tint.
    white: TextureHandle,
    models: HashMap<ContentPath, Vec<DrawnPart>>,
    /// The name of the material of each part of `models`.
    materials: HashMap<ContentPath, Vec<String>>,
    textures: HashMap<Fingerprint, TextureHandle>,
    /// What the map places now.
    placed: Vec<PlacedModel>,
    /// The surface type of the materials of the placed models.
    surfaces: MaterialSurfaces,
    status: ContentStatus,
}

impl Drop for SceneContent {
    fn drop(&mut self) {
        self.stops.store(true, Ordering::Relaxed);
    }
}

impl SceneContent {
    /// Starts reading the map named `map` in the content of `folders`.
    /// Nothing is drawn yet: what is read arrives with
    /// [`SceneContent::apply_updates`].
    ///
    /// `generated` is what the scene is collided against without its map,
    /// and `types` the list of surface types with the file it is kept in
    /// step with.
    pub(crate) fn start(
        folders: ContentFolders,
        map: &str,
        white: TextureHandle,
        reimports: bool,
        generated: StaticCollisionWorld,
        types: WatchedRecord<SurfaceTypes>,
    ) -> io::Result<Self> {
        let (sender, messages) = mpsc::channel();
        let reimports = Arc::new(AtomicBool::new(reimports));
        let stops = Arc::new(AtomicBool::new(false));
        let work = ContentThread {
            reader: MapReader::new(folders, map),
            generated,
            types,
            messages: sender,
            reimports: Arc::clone(&reimports),
            stops: Arc::clone(&stops),
        };
        thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || work.run())?;
        Ok(Self {
            messages,
            status: ContentStatus {
                reimports: reimports.load(Ordering::Relaxed),
                ..ContentStatus::default()
            },
            reimports,
            stops,
            white,
            models: HashMap::new(),
            materials: HashMap::new(),
            textures: HashMap::new(),
            placed: Vec::new(),
            surfaces: MaterialSurfaces::default(),
        })
    }

    /// Chooses whether the content is read again by itself when it
    /// changes. Changes made meanwhile are read when it is switched back
    /// on.
    pub(crate) fn set_reimports(&mut self, reimports: bool) {
        self.reimports.store(reimports, Ordering::Relaxed);
        self.status.reimports = reimports;
    }

    /// Where the content stands.
    pub(crate) fn status(&self) -> &ContentStatus {
        &self.status
    }

    /// Gives the renderer what was read since the last call, if anything:
    /// the scene becomes `generated`, what the scene is made of besides
    /// its map, plus what the map places. Called between two frames, so
    /// that a frame shows either the previous content or the new one.
    ///
    /// `types` is the list of surface types in use, replaced by the one
    /// read with the content; the scene is tinted by it when
    /// `shows_surfaces`. Returns what the scene is collided against from
    /// now on, when the content was read again.
    pub(crate) fn apply_updates(
        &mut self,
        renderer: &mut Renderer,
        generated: &[Instance],
        types: &mut SurfaceTypes,
        shows_surfaces: bool,
    ) -> Result<Option<NewScenery>, RenderError> {
        let mut scenery = None;
        while let Ok(message) = self.messages.try_recv() {
            match message {
                Message::Update(update) => {
                    let update = *update;
                    *types = update.types;
                    self.surfaces = update.surfaces;
                    let mut problems = self.surfaces.problems.clone();
                    match update.scenery {
                        Ok(world) => {
                            scenery = Some(NewScenery {
                                world,
                                fingerprint: scenery_fingerprint(&update.map.collisions),
                                placed: update.map.collisions.clone(),
                                surfaces: self.surfaces.clone(),
                            });
                        }
                        Err(reason) => problems.push(ContentProblem::new(COLLISIONS, &reason)),
                    }
                    let surface_view = shows_surfaces.then_some(&*types);
                    self.apply(update.map, problems, renderer, generated, surface_view)?;
                }
                Message::NotWatched(reason) => {
                    tracing::warn!("changes of the content will not be noticed: {reason}");
                    self.status.watch_error = Some(reason);
                }
            }
        }
        Ok(scenery)
    }

    /// What draws the scene: `generated` and what the map places, as they
    /// are, or each surface in the colour of its type when `surface_view`
    /// gives the list of surface types.
    pub(crate) fn instances(
        &self,
        generated: &[Instance],
        surface_view: Option<&SurfaceTypes>,
    ) -> Vec<Instance> {
        let mut instances = surface_instances(generated, self.white, surface_view);
        for object in &self.placed {
            let Some(parts) = self.models.get(&object.model) else {
                continue;
            };
            let materials = self.materials.get(&object.model);
            instances.extend(parts.iter().enumerate().map(|(place, part)| {
                let (texture, tint) = match surface_view {
                    Some(types) => {
                        let material = materials
                            .and_then(|materials| materials.get(place))
                            .map_or(DEFAULT_MATERIAL, String::as_str);
                        (
                            Some(self.white),
                            surface_tint(types, self.surfaces.of(material)),
                        )
                    }
                    None => (
                        match part.texture {
                            PartTexture::Plain => Some(self.white),
                            // A texture the renderer could not take, like
                            // one that could not be read, shows the missing
                            // pattern.
                            PartTexture::Image(fingerprint) => {
                                self.textures.get(&fingerprint).copied()
                            }
                            PartTexture::Unusable => None,
                        },
                        part.tint,
                    ),
                };
                Instance {
                    mesh: part.mesh,
                    texture,
                    tint,
                    world_from_local: object.world_from_local,
                }
            }));
        }
        instances
    }

    fn apply(
        &mut self,
        update: MapUpdate,
        mut problems: Vec<ContentProblem>,
        renderer: &mut Renderer,
        generated: &[Instance],
        surface_view: Option<&SurfaceTypes>,
    ) -> Result<(), RenderError> {
        problems.extend(update.problems);
        for (fingerprint, image) in &update.textures {
            match renderer.add_texture(image) {
                Ok(texture) => {
                    self.textures.insert(*fingerprint, texture);
                }
                Err(error @ RenderError::TooManyTextures) => {
                    problems.push(ContentProblem::new(TEXTURE_TABLE, &error));
                }
                Err(error) => return Err(error),
            }
        }
        // Meshes the scene stops drawing, to remove once it is replaced.
        let mut retired = Vec::new();
        for (model, drawn) in update.models {
            match add_parts(renderer, &drawn) {
                Ok(parts) => {
                    self.materials.insert(
                        model.clone(),
                        drawn
                            .parts
                            .iter()
                            .map(|part| part.material.clone())
                            .collect(),
                    );
                    if let Some(replaced) = self.models.insert(model, parts) {
                        retired.extend(replaced.iter().map(|part| part.mesh));
                    }
                }
                Err(error) => problems.push(ContentProblem::new(model.as_str(), &error)),
            }
        }

        self.placed = update.placed;
        let placed: HashSet<ContentPath> = self
            .placed
            .iter()
            .filter(|object| self.models.contains_key(&object.model))
            .map(|object| object.model.clone())
            .collect();
        renderer.set_scene(&self.instances(generated, surface_view))?;

        // What nothing draws any more leaves graphics memory, or exporting
        // a model a hundred times would fill it.
        self.models.retain(|model, parts| {
            let is_placed = placed.contains(model);
            if !is_placed {
                retired.extend(parts.iter().map(|part| part.mesh));
            }
            is_placed
        });
        self.materials.retain(|model, _| placed.contains(model));
        renderer.remove_meshes(&retired)?;
        let worn: HashSet<Fingerprint> = self
            .models
            .values()
            .flatten()
            .filter_map(|part| match part.texture {
                PartTexture::Image(fingerprint) => Some(fingerprint),
                PartTexture::Plain | PartTexture::Unusable => None,
            })
            .collect();
        let unworn: Vec<Fingerprint> = self
            .textures
            .keys()
            .filter(|texture| !worn.contains(texture))
            .copied()
            .collect();
        for fingerprint in unworn {
            if let Some(texture) = self.textures.remove(&fingerprint) {
                renderer.remove_texture(texture)?;
            }
        }

        for problem in &problems {
            tracing::warn!("{}: {}", problem.file, problem.reason);
        }
        self.status = ContentStatus {
            models: self.models.len(),
            parts: self.models.values().map(Vec::len).sum(),
            textures: self.textures.len(),
            placed: self.placed.len(),
            problems,
            unset_materials: self.surfaces.unset.clone(),
            last_read: Some((Instant::now(), update.duration)),
            reimports: self.status.reimports,
            watch_error: self.status.watch_error.take(),
        };
        tracing::info!(
            "content read in {:.0} ms: {} objects placed, {} models, {} textures; {} bytes of \
             graphics memory in use",
            update.duration.as_secs_f64() * MILLISECONDS_PER_SECOND,
            self.status.placed,
            self.status.models,
            self.status.textures,
            renderer.memory_in_use()?
        );
        Ok(())
    }
}

/// Gives the renderer the parts of a model. When one is refused, none
/// stays.
fn add_parts(
    renderer: &mut Renderer,
    model: &ImportedModel,
) -> Result<Vec<DrawnPart>, RenderError> {
    let mut parts = Vec::with_capacity(model.parts.len());
    for part in &model.parts {
        match renderer.add_mesh(&part.mesh) {
            Ok(mesh) => parts.push(DrawnPart {
                mesh,
                tint: part.tint,
                texture: part.texture,
            }),
            Err(error) => {
                let added: Vec<MeshHandle> = parts.iter().map(|part| part.mesh).collect();
                renderer.remove_meshes(&added)?;
                return Err(error);
            }
        }
    }
    Ok(parts)
}

/// The scene tinted for the "surface types" view when `surface_view`
/// gives the list of surface types, and as it is otherwise. Scenery
/// generated by code has the default type.
pub(crate) fn surface_instances(
    generated: &[Instance],
    white: TextureHandle,
    surface_view: Option<&SurfaceTypes>,
) -> Vec<Instance> {
    match surface_view {
        Some(types) => {
            let tint = surface_tint(types, SurfaceId::DEFAULT);
            generated
                .iter()
                .map(|instance| Instance {
                    texture: Some(white),
                    tint,
                    ..*instance
                })
                .collect()
        }
        None => generated.to_vec(),
    }
}

/// What the content thread works with.
struct ContentThread {
    reader: MapReader,
    /// What the scene is collided against without its map.
    generated: StaticCollisionWorld,
    types: WatchedRecord<SurfaceTypes>,
    messages: Sender<Message>,
    reimports: Arc<AtomicBool>,
    stops: Arc<AtomicBool>,
}

impl ContentThread {
    /// Reads the map and works out what follows from it. Whether the
    /// frame loop is still there to hear of it is returned.
    fn read_and_tell(&mut self) -> bool {
        let map = self.reader.read();
        let types = self.types.value().clone();
        let files = MaterialFiles::of_placed(&self.reader.folders().content, &map.collisions);
        let surfaces = MaterialSurfaces::resolve(&files, &types);
        let scenery = self
            .generated
            .with_models(&map.collisions, &|material| surfaces.of(material))
            .map_err(|error| error.to_string());
        let update = SceneUpdate {
            map,
            types,
            surfaces,
            scenery,
        };
        self.messages
            .send(Message::Update(Box::new(update)))
            .is_ok()
    }

    /// Reads the map at once, then again each time the content or the
    /// list of surface types changed and has settled, until told to stop.
    fn run(mut self) {
        // Watching starts before the first reading, so that no change
        // falls between the two.
        let watcher = ChangeWatcher::tree(&self.reader.folders().content, SETTLE_TIME);
        if !self.read_and_tell() {
            return;
        }
        let mut watcher = match watcher {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                // The receiver only goes away with the scene content.
                let _ = self.messages.send(Message::NotWatched(error.to_string()));
                None
            }
        };
        let mut is_stale = false;
        while !self.stops.load(Ordering::Relaxed) {
            thread::sleep(POLL_INTERVAL);
            is_stale |= watcher.as_mut().is_some_and(ChangeWatcher::poll);
            // The list of surface types is a data file: it is followed
            // whether or not the content is.
            let types_changed = self.types.poll();
            if types_changed || (is_stale && self.reimports.load(Ordering::Relaxed)) {
                is_stale = false;
                if !self.read_and_tell() {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mention_waits_for_a_difference_that_lasts() {
        let (ours, theirs) = (Fingerprint::of(b"ours"), Fingerprint::of(b"theirs"));
        let start = Instant::now();
        let mut comparison = SceneryComparison::default();
        // Nothing is compared before both sides are known.
        assert_eq!(comparison.matches(Some(theirs)), None);
        assert!(!comparison.shows_mention(Some(theirs), start + 2 * MISMATCH_GRACE));
        comparison.set_local(ours);
        assert_eq!(comparison.matches(None), None);
        assert!(!comparison.shows_mention(None, start + 2 * MISMATCH_GRACE));

        assert_eq!(comparison.matches(Some(ours)), Some(true));
        assert!(!comparison.shows_mention(Some(ours), start));

        // A difference is said once it lasted, for as long as it lasts.
        assert_eq!(comparison.matches(Some(theirs)), Some(false));
        assert!(!comparison.shows_mention(Some(theirs), start));
        assert!(!comparison.shows_mention(Some(theirs), start + MISMATCH_GRACE / 2));
        assert!(comparison.shows_mention(Some(theirs), start + MISMATCH_GRACE));
        assert!(comparison.shows_mention(Some(theirs), start + 3 * MISMATCH_GRACE));

        // The server caught up, then differs again: the wait starts over.
        assert!(!comparison.shows_mention(Some(ours), start + 4 * MISMATCH_GRACE));
        assert!(!comparison.shows_mention(Some(theirs), start + 4 * MISMATCH_GRACE));
        assert!(comparison.shows_mention(Some(theirs), start + 5 * MISMATCH_GRACE));
    }
}
