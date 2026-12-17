//! The Coriolis game client.

mod app;
mod debug_draw;
mod debug_panel;
mod free_camera;
mod input;
mod player;
mod scene;
mod settings;

use std::process::ExitCode;

use coriolis_core::{ENGINE_BUILD, ProgramRole, logging};

fn main() -> ExitCode {
    if let Err(error) = logging::init_console_logging() {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    tracing::info!("{}", ENGINE_BUILD.startup_banner(ProgramRole::Client));

    match app::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}
