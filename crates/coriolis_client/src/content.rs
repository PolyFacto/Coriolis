//! The imported content of the scene: the models its map places, read
//! and imported on a thread of its own, then handed to the renderer
//! between two frames.

use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use coriolis_core::content::{ContentFolders, ContentPath, ContentProblem};
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::math::Vec3;
use coriolis_core::watch::ChangeWatcher;
use coriolis_import::{ImportedModel, MapReader, MapUpdate, PartTexture};
use coriolis_render::{Instance, MeshHandle, RenderError, Renderer, TextureHandle};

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

/// What the thread that reads the content tells the frame loop.
enum Message {
    /// The map was read.
    Update(MapUpdate),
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
    textures: HashMap<Fingerprint, TextureHandle>,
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
    pub(crate) fn start(
        folders: ContentFolders,
        map: &str,
        white: TextureHandle,
        reimports: bool,
    ) -> io::Result<Self> {
        let (sender, messages) = mpsc::channel();
        let reimports = Arc::new(AtomicBool::new(reimports));
        let stops = Arc::new(AtomicBool::new(false));
        let reader = MapReader::new(folders, map);
        let (thread_reimports, thread_stops) = (Arc::clone(&reimports), Arc::clone(&stops));
        thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || read_content(reader, &sender, &thread_reimports, &thread_stops))?;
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
            textures: HashMap::new(),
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
    pub(crate) fn apply_updates(
        &mut self,
        renderer: &mut Renderer,
        generated: &[Instance],
    ) -> Result<(), RenderError> {
        while let Ok(message) = self.messages.try_recv() {
            match message {
                Message::Update(update) => self.apply(update, renderer, generated)?,
                Message::NotWatched(reason) => {
                    tracing::warn!("changes of the content will not be noticed: {reason}");
                    self.status.watch_error = Some(reason);
                }
            }
        }
        Ok(())
    }

    fn apply(
        &mut self,
        update: MapUpdate,
        renderer: &mut Renderer,
        generated: &[Instance],
    ) -> Result<(), RenderError> {
        let mut problems = update.problems;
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
                    if let Some(replaced) = self.models.insert(model, parts) {
                        retired.extend(replaced.iter().map(|part| part.mesh));
                    }
                }
                Err(error) => problems.push(ContentProblem::new(model.as_str(), &error)),
            }
        }

        let mut instances = generated.to_vec();
        let mut placed = HashSet::new();
        for object in &update.placed {
            let Some(parts) = self.models.get(&object.model) else {
                continue;
            };
            placed.insert(object.model.clone());
            instances.extend(parts.iter().map(|part| Instance {
                mesh: part.mesh,
                texture: match part.texture {
                    PartTexture::Plain => Some(self.white),
                    // A texture the renderer could not take, like one
                    // that could not be read, shows the missing pattern.
                    PartTexture::Image(fingerprint) => self.textures.get(&fingerprint).copied(),
                    PartTexture::Unusable => None,
                },
                tint: part.tint,
                world_from_local: object.world_from_local,
            }));
        }
        renderer.set_scene(&instances)?;

        // What nothing draws any more leaves graphics memory, or exporting
        // a model a hundred times would fill it.
        self.models.retain(|model, parts| {
            let is_placed = placed.contains(model);
            if !is_placed {
                retired.extend(parts.iter().map(|part| part.mesh));
            }
            is_placed
        });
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
            placed: update.placed.len(),
            problems,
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

/// What the content thread does: reads the map at once, then again each
/// time the content changed and has settled, until told to stop.
fn read_content(
    mut reader: MapReader,
    messages: &Sender<Message>,
    reimports: &AtomicBool,
    stops: &AtomicBool,
) {
    // Watching starts before the first reading, so that no change falls
    // between the two.
    let watcher = ChangeWatcher::tree(&reader.folders().content, SETTLE_TIME);
    if messages.send(Message::Update(reader.read())).is_err() {
        return;
    }
    let mut watcher = match watcher {
        Ok(watcher) => watcher,
        Err(error) => {
            // The receiver only goes away with the scene content.
            let _ = messages.send(Message::NotWatched(error.to_string()));
            return;
        }
    };
    let mut is_stale = false;
    while !stops.load(Ordering::Relaxed) {
        thread::sleep(POLL_INTERVAL);
        is_stale |= watcher.poll();
        if is_stale && reimports.load(Ordering::Relaxed) {
            is_stale = false;
            if messages.send(Message::Update(reader.read())).is_err() {
                return;
            }
        }
    }
}
