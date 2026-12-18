//! Starting a server on the engine's test ground, the same way for the
//! dedicated server and for the server a client runs inside itself.

use coriolis_net::Transport;
use coriolis_samples::TestGround;
use coriolis_sim::DEFAULT_STEPS_PER_SECOND;
use thiserror::Error;

use crate::scene::{Scene, SceneError};
use crate::server::{Server, ServerConfig, ServerError};
use crate::settings::{
    BUILT_IN_MOVEMENT, BUILT_IN_SHOOTING, BuiltInDataError, MOVEMENT_FILE, SHOOTING_FILE,
    ServerSettings, watch_data_file,
};
use crate::test_ground::{BUILT_IN_TEST_GROUND, TEST_GROUND_FILE, TestGroundRules};

/// Reason a server could not be started on the test ground.
#[derive(Debug, Error)]
pub enum StartError {
    /// The copy of a data file built into the program is unusable.
    #[error(transparent)]
    BuiltInData(#[from] BuiltInDataError),
    /// The test ground cannot be simulated.
    #[error(transparent)]
    Scene(#[from] SceneError),
    /// The server refused its configuration.
    #[error(transparent)]
    Server(#[from] ServerError),
    /// The operating system gave no random number to scatter shots with.
    #[error("the operating system gave no random number: {0}")]
    Randomness(#[from] getrandom::Error),
}

/// A server that simulates the test ground and applies its rules, with the
/// values of their data files, listening on `transport`.
///
/// # Errors
///
/// Fails when built-in values are unusable, when the server cannot be built
/// from them and from `settings`, or when the operating system gives no
/// random number.
pub fn start_on_test_ground(
    transport: Box<dyn Transport>,
    settings: ServerSettings,
) -> Result<Server, StartError> {
    let ground = TestGround::generate();
    let scene = Scene::new(ground.solids(), ground.start_points(), ground.fall_limit())?;
    let rules = TestGroundRules::new(
        watch_data_file(TEST_GROUND_FILE, BUILT_IN_TEST_GROUND)?,
        ground.target_tracks(),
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
