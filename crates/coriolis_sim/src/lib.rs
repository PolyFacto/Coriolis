//! Headless simulation toolkit shared by the client and the dedicated server.
//!
//! Engine building blocks that decide the outcome of a raid live here, written
//! once and run identically on both sides so that client prediction and the
//! server's verdict agree.
//!
//! This crate must never depend on rendering, audio or windowing: it has to
//! run headless, in tests and on the server. It holds no game-specific
//! gameplay; that belongs to the game's own repository.

mod fixed_step;

pub use fixed_step::{DEFAULT_STEPS_PER_SECOND, FixedStepClock, FrameAdvance};
