//! Foundation layer shared by every Coriolis program.
//!
//! This crate sits at the bottom of the dependency graph: it depends on no
//! other Coriolis crate.

mod build;
pub mod data;
pub mod image;
pub mod logging;
pub mod math;
pub mod mesh;
pub mod solid;

pub use build::{BuildInfo, ENGINE_BUILD, ProgramRole};
