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
//! The server also simulates weapons and the projectiles they fire, and
//! says who was hit; what a hit means belongs to the game, which plugs its
//! [`Rules`] in. The rules of the engine's test ground are an example.
//!
//! A server simulates one scene and tells its name to each client it
//! admits, so that every client collides against the same place. The
//! models a map places there are read from the cache of imported content:
//! a server converts nothing, and tells its clients one fingerprint of
//! what it collides against.
//!
//! Step 3a limit, accepted by the owner: every client receives every
//! player, instead of only those it can perceive. The filtering rules do
//! not exist yet; see `docs/domains/networking.md`.

mod rules;
mod runner;
mod scene;
mod server;
mod settings;
mod simulation;
mod start;
mod test_ground;

pub use rules::{HitEvent, NoRules, RaidControl, Rules};
pub use runner::run;
pub use scene::{Scene, SceneError, SurfaceReport};
pub use server::{Server, ServerConfig, ServerError, TuningError};
pub use settings::{
    BUILT_IN_LIGHTING, BUILT_IN_MOVEMENT, BUILT_IN_SETTINGS, BUILT_IN_SHOOTING,
    BUILT_IN_SURFACE_TYPES, BUILT_IN_VISIBILITY, BuiltInDataError, ClockFile, LIGHTING_FILE,
    MOVEMENT_FILE, SETTINGS_FILE, SHOOTING_FILE, SURFACE_TYPES_FILE, ServerSettings,
    VISIBILITY_FILE, read_data_file, watch_data_file,
};
pub use start::{
    ContentRefusal, Scenery, StartError, TargetMotion, imported_scenery, named_scene, sample_scene,
    start_on_sample_scene,
};
pub use test_ground::{
    BUILT_IN_TEST_GROUND, TEST_GROUND_FILE, TestGroundNotice, TestGroundRules, TestGroundStatus,
    TestGroundTuning,
};
