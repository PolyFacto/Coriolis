//! The server a client runs inside itself to play alone.
//!
//! It is the same server as the dedicated one, on a thread of its own, and
//! the client talks to it through the same protocol, in memory instead of
//! over the network: no port is opened. What is played alone is therefore
//! what runs online.
//!
//! The client still talks to it through the bad-connection simulator, which
//! sits on the client's end of the link: a bad connection can be tried
//! alone.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

use coriolis_core::data::ReloadStatus;
use coriolis_net::{MemoryNetwork, MemoryTransport, PeerAddress};
use coriolis_samples::SampleScene;
use coriolis_server::{BuiltInDataError, Scenery, ServerSettings, StartError, TargetMotion};
use thiserror::Error;

/// Name of the thread the internal server runs on.
const THREAD_NAME: &str = "internal server";

/// Reason the internal server could not start.
#[derive(Debug, Error)]
pub(crate) enum InternalServerError {
    /// The built-in server settings are unusable.
    #[error(transparent)]
    Settings(#[from] BuiltInDataError),
    /// Its thread could not be created.
    #[error("the thread of the internal server could not be created: {0}")]
    Thread(#[from] io::Error),
    /// The server could not be started.
    #[error(transparent)]
    Start(#[from] StartError),
    /// Its thread ended before saying whether the server started.
    #[error("the internal server stopped before it started")]
    Vanished,
}

/// Outcome of the latest attempts of a server to read its data files.
#[derive(Debug, Clone, Default)]
pub(crate) struct DataStatus {
    /// The movement file.
    pub(crate) movement: ReloadStatus,
    /// The shooting file.
    pub(crate) shooting: ReloadStatus,
    /// The list of surface types.
    pub(crate) surfaces: ReloadStatus,
    /// What may be left out of the picture when it looks small.
    pub(crate) visibility: ReloadStatus,
    /// The values of exposure and bloom.
    pub(crate) lighting: ReloadStatus,
}

/// A server running inside the client. Dropping it stops the server.
pub(crate) struct InternalServer {
    is_stopped: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    data_status: Arc<Mutex<DataStatus>>,
    /// Gives the server the models its scene has from now on.
    sceneries: Sender<Scenery>,
}

/// An internal server and what its client needs to talk to it.
pub(crate) struct InternalLink {
    pub(crate) server: InternalServer,
    /// The client's end of the in-memory network.
    pub(crate) transport: MemoryTransport,
    /// Where the server listens on that network.
    pub(crate) address: PeerAddress,
}

impl InternalServer {
    /// Starts a server on its own thread and waits until it listens. It
    /// simulates `scene` when one is given, and else the scene of the
    /// server settings, with its targets moving as `targets` says.
    pub(crate) fn start(
        scene: Option<SampleScene>,
        targets: TargetMotion,
    ) -> Result<InternalLink, InternalServerError> {
        let mut settings = ServerSettings::read()?;
        if let Some(scene) = scene {
            scene.name().clone_into(&mut settings.scene);
        }
        let network = MemoryNetwork::new();
        let server_transport = network.endpoint();
        let address = server_transport.address();
        let is_stopped = Arc::new(AtomicBool::new(false));
        let data_status = Arc::new(Mutex::new(DataStatus::default()));
        let (started, has_started) = mpsc::channel();
        let (sceneries, new_sceneries) = mpsc::channel::<Scenery>();

        let thread = {
            let is_stopped = Arc::clone(&is_stopped);
            let data_status = Arc::clone(&data_status);
            thread::Builder::new()
                .name(THREAD_NAME.to_owned())
                .spawn(move || {
                    let mut server = match coriolis_server::start_on_sample_scene(
                        Box::new(server_transport),
                        settings,
                        &Scenery::default(),
                        &targets,
                    ) {
                        Ok(server) => server,
                        Err(error) => {
                            // The client stopped waiting if this fails, and
                            // then nobody is left to tell.
                            let _ = started.send(Err(error));
                            return;
                        }
                    };
                    if started.send(Ok(())).is_err() {
                        return;
                    }
                    coriolis_server::run(&mut server, &is_stopped, |server| {
                        // Between two steps: no step sees half a scene.
                        for scenery in new_sceneries.try_iter() {
                            if let Err(error) =
                                server.place_models(&scenery.placed, &scenery.materials)
                            {
                                tracing::error!(
                                    "the internal server keeps the models it had: {error}"
                                );
                            }
                        }
                        let mut status = data_status.lock().unwrap_or_else(PoisonError::into_inner);
                        status.movement.clone_from(server.movement_status());
                        status.shooting.clone_from(server.shooting_status());
                        status.surfaces.clone_from(server.surfaces_status());
                        status.visibility.clone_from(server.visibility_status());
                        status.lighting.clone_from(server.lighting_status());
                    });
                })?
        };
        let server = Self {
            is_stopped,
            thread: Some(thread),
            data_status,
            sceneries,
        };
        has_started
            .recv()
            .map_err(|_| InternalServerError::Vanished)??;
        Ok(InternalLink {
            server,
            transport: network.endpoint(),
            address,
        })
    }

    /// Gives the server the models its scene has from now on, which it
    /// takes between two steps. The server starts with none: the client
    /// imports and reads the content, then says what it found.
    pub(crate) fn place_models(&self, scenery: Scenery) {
        // The server only stops listening when it stops altogether.
        let _ = self.sceneries.send(scenery);
    }

    /// Outcome of the server's latest attempts to read its data files.
    pub(crate) fn data_status(&self) -> DataStatus {
        self.data_status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for InternalServer {
    fn drop(&mut self) {
        self.is_stopped.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("the internal server stopped on an error of its own");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use coriolis_core::data::parse_record;
    use coriolis_net::{ClientConnection, ConnectionState};

    use super::*;
    use crate::settings::{BUILT_IN_SETTINGS, ClientSettings};

    #[test]
    fn a_client_reaches_its_internal_server_and_stopping_it_ends_its_thread() {
        const PATIENCE: Duration = Duration::from_secs(20);
        let settings: ClientSettings = parse_record(BUILT_IN_SETTINGS).unwrap();
        let link =
            InternalServer::start(Some(SampleScene::District), TargetMotion::Moving).unwrap();
        let mut connection = ClientConnection::connect(
            Box::new(link.transport),
            link.address,
            settings.network.connection(),
            Instant::now(),
        )
        .unwrap();
        let start = Instant::now();
        while !matches!(connection.state(), ConnectionState::Connected { .. }) {
            assert!(start.elapsed() < PATIENCE, "still {}", connection.state());
            connection.poll(Instant::now());
            thread::sleep(Duration::from_millis(1));
        }
        // The server simulates the scene it was started on, and says so.
        assert!(matches!(
            connection.state(),
            ConnectionState::Connected { scene, .. } if scene == SampleScene::District.name()
        ));
        // Dropping the server joins its thread: the test ends only if the
        // server really stops.
        drop(link.server);
    }
}
