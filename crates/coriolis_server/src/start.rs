//! Starting a server on one of the engine's sample scenes, the same way for
//! the dedicated server and for the server a client runs inside itself.

use coriolis_net::Transport;
use coriolis_samples::{District, SampleScene, TargetTrack, TestGround};
use coriolis_sim::DEFAULT_STEPS_PER_SECOND;
use thiserror::Error;

use crate::scene::{Scene, SceneError};
use crate::server::{Server, ServerConfig, ServerError};
use crate::settings::{
    BUILT_IN_MOVEMENT, BUILT_IN_SHOOTING, BuiltInDataError, MOVEMENT_FILE, SHOOTING_FILE,
    ServerSettings, watch_data_file,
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
    /// The operating system gave no random number to scatter shots with.
    #[error("the operating system gave no random number: {0}")]
    Randomness(#[from] getrandom::Error),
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

/// A server that simulates the sample scene `settings` names and applies
/// the rules of the test ground there, with the values of their data
/// files, listening on `transport`.
///
/// # Errors
///
/// Fails when the settings name no sample scene, when built-in values are
/// unusable, when the server cannot be built from them and from `settings`,
/// or when the operating system gives no random number.
pub fn start_on_sample_scene(
    transport: Box<dyn Transport>,
    settings: ServerSettings,
) -> Result<Server, StartError> {
    let scene = SampleScene::from_name(&settings.scene)
        .ok_or_else(|| StartError::UnknownScene(settings.scene.clone()))?;
    let (scene, target_tracks) = sample_scene(scene)?;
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
            scene,
            steps_per_second: DEFAULT_STEPS_PER_SECOND,
            rules: Box::new(rules),
            random_seed: getrandom::u64()?,
        },
    )?)
}
