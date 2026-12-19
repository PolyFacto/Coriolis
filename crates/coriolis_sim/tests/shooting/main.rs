//! Behaviour of shooting with the real collision queries and the tuning
//! files shipped with the engine: flights, hit zones, the weapon and its
//! zeroing.

#![expect(
    clippy::unwrap_used,
    reason = "a helper that cannot prepare its test should fail it"
)]

mod common;
mod flights;
mod matter;
mod weapons;
mod zeroing;
mod zones;
