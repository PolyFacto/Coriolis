//! Behaviour of the character on the real test ground, with the real
//! collision queries and the tuning file shipped with the engine.
//!
//! Layout reminders, in metres: the room spans -5 to 5 on X and Y, with its
//! floor at height 0; see `coriolis_samples::TestGround` for the rest.

#![expect(
    clippy::unwrap_used,
    reason = "a helper that cannot prepare its test should fail it"
)]

mod common;
mod district;
mod players;
mod relief;
mod stances;
mod vaulting;
mod walking;
