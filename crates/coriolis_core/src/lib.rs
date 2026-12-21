//! Foundation layer shared by every Coriolis program.
//!
//! This crate sits at the bottom of the dependency graph: it depends on no
//! other Coriolis crate.

mod build;
pub mod bytes;
pub mod colour;
pub mod content;
pub mod counter;
pub mod data;
pub mod ecs;
pub mod encoded_texture;
pub mod fingerprint;
pub mod image;
pub mod logging;
pub mod math;
pub mod mesh;
pub mod random;
pub mod solid;
pub mod stars;
pub mod texture;
pub mod watch;

pub use build::{BuildInfo, ENGINE_BUILD, ProgramRole};
