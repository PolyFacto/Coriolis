//! Starting a server on the engine's test ground, the same way for the
//! dedicated server and for the server a client runs inside itself.

use coriolis_net::Transport;
use coriolis_samples::TestGround;
use coriolis_sim::DEFAULT_STEPS_PER_SECOND;
use thiserror::Error;

use crate::scene::{Scene, SceneError};
use crate::server::{Server, ServerConfig, ServerError};
use crate::settings::{BuiltInDataError, ServerSettings, watch_movement_file};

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
}

/// A server that simulates the test ground with the movement values of
/// their data file, listening on `transport`.
///
/// # Errors
///
/// Fails when the built-in movement values are unusable, or when the server
/// cannot be built from them and from `settings`.
pub fn start_on_test_ground(
    transport: Box<dyn Transport>,
    settings: ServerSettings,
) -> Result<Server, StartError> {
    let movement = watch_movement_file()?;
    let ground = TestGround::generate();
    let scene = Scene::new(ground.solids(), ground.start_points(), ground.fall_limit())?;
    Ok(Server::new(
        transport,
        ServerConfig {
            settings,
            movement,
            scene,
            steps_per_second: DEFAULT_STEPS_PER_SECOND,
        },
    )?)
}
