//! The Coriolis authoritative server, as a library.
//!
//! The dedicated server program is a thin shell around it, and the client
//! runs the same code inside itself to play alone, so there is a single
//! path for movement: what is played alone is what runs online.
//!
//! A [`Server`] owns the characters of its players as entities and advances
//! them at a fixed rate. Clients send intents, never positions; the server
//! takes exactly one intent per character and per step, whatever arrives,
//! and sends every client the state of every player after each step, with
//! the number of the last intent it applied to that client's character.
//!
//! Step 3a limit, accepted by the owner: every client receives every
//! player, instead of only those it can perceive. The filtering rules do
//! not exist yet; see `docs/domains/networking.md`.

mod runner;
mod scene;
mod server;
mod settings;
mod simulation;
mod start;

pub use runner::run;
pub use scene::{Scene, SceneError};
pub use server::{Server, ServerConfig, ServerError, TuningError};
pub use settings::{
    BUILT_IN_MOVEMENT, BUILT_IN_SETTINGS, BuiltInDataError, MOVEMENT_FILE, SETTINGS_FILE,
    ServerSettings, watch_movement_file,
};
pub use start::{StartError, start_on_test_ground};
