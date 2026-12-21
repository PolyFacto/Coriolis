//! Starting a server on one of the engine's sample scenes, the same way for
//! the dedicated server and for the server a client runs inside itself.

use std::fmt;

use coriolis_core::content::{
    ContentFolders, ContentProblem, MaterialFiles, PlacedCollision, load_map_collisions,
    read_map_settings,
};
use coriolis_core::data::DataError;
use coriolis_net::Transport;
use coriolis_samples::{District, SampleScene, TargetTrack, TestGround};
use coriolis_sim::DEFAULT_STEPS_PER_SECOND;
use coriolis_sim::surface::SurfaceTypes;
use thiserror::Error;

use crate::scene::{Scene, SceneError};
use crate::server::{Server, ServerConfig, ServerError};
use crate::settings::{
    BUILT_IN_LIGHTING, BUILT_IN_MOVEMENT, BUILT_IN_SETTINGS, BUILT_IN_SHOOTING,
    BUILT_IN_SURFACE_TYPES, BUILT_IN_VISIBILITY, BuiltInDataError, LIGHTING_FILE, MOVEMENT_FILE,
    SETTINGS_FILE, SHOOTING_FILE, SURFACE_TYPES_FILE, ServerSettings, VISIBILITY_FILE,
    watch_data_file,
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
    /// The settings file of the map of the scene, which says where on Earth
    /// it lies, cannot be used.
    #[error("the settings of the map {map} cannot be used: {error}")]
    MapSettings {
        /// The map.
        map: String,
        /// What is wrong with its settings file.
        error: DataError,
    },
    /// The operating system gave no random number to scatter shots and
    /// draw ricochets with.
    #[error("the operating system gave no random number: {0}")]
    Randomness(#[from] getrandom::Error),
    /// The targets were to be held still, but not one point was given for
    /// each of them.
    #[error("the scene has {tracks} targets but {given} points to hold them at were given")]
    HeldTargets {
        /// Number of points given.
        given: usize,
        /// Number of targets of the scene.
        tracks: usize,
    },
}

/// How the targets of the firing lane move.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum TargetMotion {
    /// They walk and sprint to and fro along their tracks, as in play.
    #[default]
    Moving,
    /// Each stands still at a share of its track, from 0 at its start to 1
    /// at its far end, in the order of the lane: for pictures that must be
    /// the same every time. A scene without targets ignores it.
    Held(Vec<f32>),
}

impl TargetMotion {
    /// The tracks the targets of a scene follow, given those they follow in
    /// play.
    fn tracks(&self, tracks: Vec<TargetTrack>) -> Result<Vec<TargetTrack>, StartError> {
        match self {
            Self::Moving => Ok(tracks),
            Self::Held(_) if tracks.is_empty() => Ok(tracks),
            Self::Held(shares) if shares.len() != tracks.len() => Err(StartError::HeldTargets {
                given: shares.len(),
                tracks: tracks.len(),
            }),
            Self::Held(shares) => Ok(tracks
                .into_iter()
                .zip(shares)
                .map(|(track, share)| track.held_at(*share))
                .collect()),
        }
    }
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
/// with the values of their data files and its targets moving as
/// `targets` says, listening on `transport`. The world's clock follows the
/// `clock` block of the settings file while the server runs; where the map
/// lies on Earth is read from its settings file in the content folder
/// beside the program. What is wrong with the surfaces of the scene is
/// logged: materials left without a type, files that cannot be used, names
/// the list does not have.
///
/// # Errors
///
/// Fails when the settings name no sample scene, when built-in values are
/// unusable, when the server cannot be built from them and from `settings`,
/// when the settings file of the map cannot be used, when the placed models
/// cannot be collided against, when the targets are to be held without one
/// point for each, or when the operating system gives no random number.
pub fn start_on_sample_scene(
    transport: Box<dyn Transport>,
    settings: ServerSettings,
    scenery: &Scenery,
    targets: &TargetMotion,
) -> Result<Server, StartError> {
    let (mut scene, target_tracks) = sample_scene(named_scene(&settings)?)?;
    let map = read_map_settings(&ContentFolders::beside_program().content, &settings.scene)
        .map_err(|error| StartError::MapSettings {
            map: settings.scene.clone(),
            error,
        })?;
    let target_tracks = targets.tracks(target_tracks)?;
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
            visibility: watch_data_file(VISIBILITY_FILE, BUILT_IN_VISIBILITY)?,
            lighting: watch_data_file(LIGHTING_FILE, BUILT_IN_LIGHTING)?,
            map,
            clock_file: Some(watch_data_file(SETTINGS_FILE, BUILT_IN_SETTINGS)?),
            scene,
            steps_per_second: DEFAULT_STEPS_PER_SECOND,
            rules: Box::new(rules),
            random_seed: getrandom::u64()?,
            raid_seed: getrandom::u64()?,
        },
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_targets_stand_at_their_point_and_moving_ones_keep_their_tracks() {
        let tracks = TestGround::generate().target_tracks();
        let moving = TargetMotion::Moving.tracks(tracks.clone()).unwrap();
        assert_eq!(moving, tracks);
        let shares = vec![0.5; tracks.len()];
        let held = TargetMotion::Held(shares).tracks(tracks.clone()).unwrap();
        assert_eq!(held.len(), tracks.len());
        for (held, track) in held.iter().zip(&tracks) {
            assert_eq!(*held, track.held_at(0.5));
        }
    }

    #[test]
    fn held_targets_need_one_point_each_unless_the_scene_has_none() {
        let tracks = TestGround::generate().target_tracks();
        let outcome = TargetMotion::Held(vec![0.5]).tracks(tracks.clone());
        assert!(matches!(
            outcome,
            Err(StartError::HeldTargets { given: 1, tracks }) if tracks > 1
        ));
        assert_eq!(
            TargetMotion::Held(vec![0.5]).tracks(Vec::new()).unwrap(),
            []
        );
    }
}
