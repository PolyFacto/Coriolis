//! The Coriolis game client.
//!
//! Started with `--connect <address>:<port>` it joins a dedicated server.
//! Started without argument it plays alone, on a server it runs inside
//! itself; `--scene <name>` chooses the scene of that server. Started with
//! `--replay <file>` it replays a recorded camera flight, writes the report
//! of what drawing it took and closes. Started with `--reference-images`
//! it draws the reference images without a window, compares them with
//! those the owner validated, writes a page and closes. Started with
//! `--stability` it measures how much the picture of some of those views
//! changes from frame to frame and how grainy it is while the camera moves,
//! writes a report and closes.

mod app;
mod arguments;
mod content;
mod debug_draw;
mod debug_panel;
mod flight;
mod free_camera;
mod game;
mod hud;
mod input;
mod internal_server;
mod lights;
mod look;
mod notice;
mod pace;
mod predicted;
#[cfg(test)]
mod raid_tests;
mod reference;
mod remote;
mod report;
mod scene;
mod settings;
mod shots;
mod sky;
mod smoothing;
mod stage;

use std::process::ExitCode;

use coriolis_core::{ENGINE_BUILD, ProgramRole, logging};

use crate::app::Purpose;
use crate::arguments::{Launch, ReferenceOrder};
use crate::flight::Flight;

fn main() -> ExitCode {
    if let Err(error) = logging::init_console_logging() {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    tracing::info!("{}", ENGINE_BUILD.startup_banner(ProgramRole::Client));

    let purpose = match arguments::launch(std::env::args().skip(1)) {
        Ok(Launch::ReferenceImages(order)) => return reference_images(&order),
        Ok(Launch::Play(server)) => Purpose::Play(server),
        Ok(Launch::Replay { flight: path, hour }) => match Flight::load(&path) {
            Ok(flight) => Purpose::Replay { path, flight, hour },
            Err(error) => {
                tracing::error!("{error}");
                return ExitCode::FAILURE;
            }
        },
        Err(error) => {
            tracing::error!("{error}\n{}", arguments::USAGE);
            return ExitCode::FAILURE;
        }
    };
    match app::run(purpose) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Draws the reference images, or makes the views named the references,
/// and says whether every view is as validated.
fn reference_images(order: &ReferenceOrder) -> ExitCode {
    match reference::run(order) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}
