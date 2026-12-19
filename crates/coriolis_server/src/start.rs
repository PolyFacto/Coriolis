//! Starting a server on one of the engine's sample scenes, the same way for
//! the dedicated server and for the server a client runs inside itself.

use std::fmt;

use coriolis_core::content::{
    ContentFolders, ContentProblem, MaterialFiles, PlacedCollision, load_map_collisions,
};
use coriolis_net::Transport;
use coriolis_samples::{District, SampleScene, TargetTrack, TestGround};
use coriolis_sim::DEFAULT_STEPS_PER_SECOND;
use coriolis_sim::surface::SurfaceTypes;
use thiserror::Error;

use crate::scene::{Scene, SceneError};
use crate::server::{Server, ServerConfig, ServerError};
use crate::settings::{
    BUILT_IN_MOVEMENT, BUILT_IN_SHOOTING, BUILT_IN_SURFACE_TYPES, BuiltInDataError, MOVEMENT_FILE,
    SHOOTING_FILE, SURFACE_TYPES_FILE, ServerSettings, watch_data_file,
};
use crate::test_ground::{BUILT_IN_TEST_GROUND, TEST_GROUND_FILE, TestGroundRules};

/// Reason a server could not be started on a sample scene.
#[derive(Debug, Error)]
pub enum StartError {
    /// The copy of a data file built into the program is unusable.
    #[error(transparent)]
    BuiltInData(#[from] BuiltInDataError),
    /// The settings name a scene that does not exist.
    #[error("{} is not a sample scene: it must be {}", .0, SampleScene::names())]
    UnknownScene(String),
    /// The scene cannot be simulated.
    #[error(transparent)]
    Scene(#[from] SceneError),
    /// The server refused its configuration.
    #[error(transparent)]
    Server(#[from] ServerError),
    /// The imported content does not hold what the map of the scene
    /// places, as the content has it now.
    #[error(transparent)]
    Content(#[from] ContentRefusal),
    /// The operating system gave no random number to scatter shots and
    /// draw ricochets with.
    #[error("the operating system gave no random number: {0}")]
    Randomness(#[from] getrandom::Error),
}

/// Why a server refuses to start on the content it finds: it converts
/// nothing itself, so that what it collides against is what was imported.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub struct ContentRefusal {
    /// Everything that is wrong, each with its file or its model.
    pub problems: Vec<ContentProblem>,
}

impl fmt::Display for ContentRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            formatter,
            "the server does not start, because the imported content is not what the map places:"
        )?;
        for problem in &self.problems {
            writeln!(formatter, "  {}: {}", problem.file, problem.reason)?;
        }
        write!(
            formatter,
            "A server imports nothing itself. Launch the client once, or run coriolis_import, \
             then start the server again."
        )
    }
}

/// The models a map places in a scene, as a server collides against them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Scenery {
    /// What each placed model is collided against.
    pub placed: Vec<PlacedCollision>,
    /// What the content says of the materials they wear: the surface
    /// type each names and whether it is a sheet. A server resolves the
    /// names against its list of surface types, again when that list
    /// changes.
    pub materials: MaterialFiles,
}

/// Reads from the cache of imported content what the map of the scene
/// named `scene` places, converting nothing, and the file of each
/// material they wear from the content.
///
/// # Errors
///
/// Fails when a file of the map cannot be read, or when a model the map
/// places was never imported or changed since.
pub fn imported_scenery(folders: &ContentFolders, scene: &str) -> Result<Scenery, StartError> {
    let placed =
        load_map_collisions(folders, scene).map_err(|problems| ContentRefusal { problems })?;
    let materials = MaterialFiles::of_placed(&folders.content, &placed);
    Ok(Scenery { placed, materials })
}

/// A sample scene as a server simulates it, and where the targets its rules
/// add walk: the firing lane of the test ground has some, the district has
/// none.
///
/// # Errors
///
/// Fails when the scene cannot be turned into collision volumes.
pub fn sample_scene(scene: SampleScene) -> Result<(Scene, Vec<TargetTrack>), SceneError> {
    match scene {
        SampleScene::TestGround => {
            let ground = TestGround::generate();
            let simulated = Scene::new(
                scene.name(),
                ground.solids(),
                ground.start_points(),
                ground.fall_limit(),
            )?;
            Ok((simulated, ground.target_tracks()))
        }
        SampleScene::District => {
            let district = District::generate();
            let simulated = Scene::new(
                scene.name(),
                district.solids(),
                district.start_points(),
                district.fall_limit(),
            )?;
            Ok((simulated, Vec::new()))
        }
    }
}

/// The sample scene `settings` names, or why it is none.
///
/// # Errors
///
/// Fails when the settings name no sample scene.
pub fn named_scene(settings: &ServerSettings) -> Result<SampleScene, StartError> {
    SampleScene::from_name(&settings.scene)
        .ok_or_else(|| StartError::UnknownScene(settings.scene.clone()))
}

/// A server that simulates the sample scene `settings` names with
/// `scenery` placed in it, and applies the rules of the test ground there,
/// with the values of their data files, listening on `transport`. What is
/// wrong with the surfaces of the scene is logged: materials left without
/// a type, files that cannot be used, names the list does not have.
///
/// # Errors
///
/// Fails when the settings name no sample scene, when built-in values are
/// unusable, when the server cannot be built from them and from `settings`,
/// when the placed models cannot be collided against, or when the
/// operating system gives no random number.
pub fn start_on_sample_scene(
    transport: Box<dyn Transport>,
    settings: ServerSettings,
    scenery: &Scenery,
) -> Result<Server, StartError> {
    let (mut scene, target_tracks) = sample_scene(named_scene(&settings)?)?;
    let surfaces = watch_data_file::<SurfaceTypes>(SURFACE_TYPES_FILE, BUILT_IN_SURFACE_TYPES)?;
    scene.place(&scenery.placed, &scenery.materials, surfaces.value())?;
    scene.surface_report(surfaces.value()).log();
    let rules = TestGroundRules::new(
        watch_data_file(TEST_GROUND_FILE, BUILT_IN_TEST_GROUND)?,
        target_tracks,
    );
    Ok(Server::new(
        transport,
        ServerConfig {
            settings,
            movement: watch_data_file(MOVEMENT_FILE, BUILT_IN_MOVEMENT)?,
            shooting: watch_data_file(SHOOTING_FILE, BUILT_IN_SHOOTING)?,
            surfaces,
            scene,
            steps_per_second: DEFAULT_STEPS_PER_SECOND,
            rules: Box::new(rules),
            random_seed: getrandom::u64()?,
            raid_seed: getrandom::u64()?,
        },
    )?)
}
