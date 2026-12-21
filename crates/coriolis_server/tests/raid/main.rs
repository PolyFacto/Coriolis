//! A server and its clients, headless: arrivals and departures, what the
//! server accepts and refuses, and what every client is told.

#![expect(
    clippy::unwrap_used,
    reason = "a helper that cannot prepare its test should fail it"
)]

mod clock;
mod common;
mod compensation;
mod connections;
mod district;
mod integrity;
mod lights;
mod matter;
mod movement;
mod scenery;
mod shooting;
mod values;
