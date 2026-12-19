//! The Coriolis authoritative dedicated server.
//!
//! It listens on the UDP port of `data/server.ron` and simulates the sample
//! scene that file names until its terminal is closed. The models the map
//! of that scene places are read from the `imported/` cache when it starts:
//! it refuses to start when one is missing there or changed since.

use std::net::{Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use coriolis_core::content::ContentFolders;
use coriolis_core::{ENGINE_BUILD, ProgramRole, logging};
use coriolis_net::UdpTransport;
use coriolis_server::{BuiltInDataError, Server, ServerSettings, StartError, TargetMotion};
use coriolis_sim::DEFAULT_STEPS_PER_SECOND;
use thiserror::Error;

/// Reason the dedicated server could not start.
#[derive(Debug, Error)]
enum DedicatedError {
    /// The built-in settings are unusable.
    #[error(transparent)]
    Settings(#[from] BuiltInDataError),
    /// The port could not be opened.
    #[error("UDP port {port} could not be opened: {error}")]
    Port { port: u16, error: std::io::Error },
    /// The server could not be started.
    #[error(transparent)]
    Start(#[from] StartError),
}

fn start() -> Result<Server, DedicatedError> {
    let settings = ServerSettings::read()?;
    let (port, max_players) = (settings.port, settings.max_players);
    let scene = settings.scene.clone();
    // Checked before the port is opened: a refusal leaves nothing behind.
    coriolis_server::named_scene(&settings)?;
    let scenery = coriolis_server::imported_scenery(&ContentFolders::beside_program(), &scene)?;
    let transport = UdpTransport::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))
        .map_err(|error| DedicatedError::Port { port, error })?;
    let server = coriolis_server::start_on_sample_scene(
        Box::new(transport),
        settings,
        &scenery,
        &TargetMotion::Moving,
    )?;
    tracing::info!(
        "{} imported models placed by the map of {scene}",
        scenery.placed.len()
    );
    tracing::info!(
        "simulating {scene}, listening on UDP port {port} for up to {max_players} players, at {DEFAULT_STEPS_PER_SECOND} steps per second"
    );
    tracing::info!("this server is not encrypted: keep it on one PC or a local network");
    Ok(server)
}

fn main() -> ExitCode {
    if let Err(error) = logging::init_console_logging() {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    tracing::info!(
        "{}",
        ENGINE_BUILD.startup_banner(ProgramRole::DedicatedServer)
    );
    match start() {
        Ok(mut server) => {
            // Nothing ever sets the flag: the server runs until its
            // terminal is closed.
            coriolis_server::run(&mut server, &AtomicBool::new(false), |_| {});
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}
