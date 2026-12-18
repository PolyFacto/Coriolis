//! The Coriolis game client.
//!
//! Started with `--connect <address>:<port>` it joins a dedicated server.
//! Started without argument it plays alone, on a server it runs inside
//! itself.

mod app;
mod arguments;
mod debug_draw;
mod debug_panel;
mod free_camera;
mod game;
mod hud;
mod input;
mod internal_server;
mod look;
mod notice;
mod pace;
mod predicted;
#[cfg(test)]
mod raid_tests;
mod remote;
mod scene;
mod settings;
mod shots;
mod smoothing;

use std::process::ExitCode;

use coriolis_core::{ENGINE_BUILD, ProgramRole, logging};

fn main() -> ExitCode {
    if let Err(error) = logging::init_console_logging() {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    tracing::info!("{}", ENGINE_BUILD.startup_banner(ProgramRole::Client));

    let server = match arguments::server_choice(std::env::args().skip(1)) {
        Ok(server) => server,
        Err(error) => {
            tracing::error!("{error}\n{}", arguments::USAGE);
            return ExitCode::FAILURE;
        }
    };
    match app::run(server) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}
