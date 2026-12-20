//! Import of glTF models into the cache, against the real file system,
//! on glTF files the tests build themselves and on the engine's samples.

#![expect(
    clippy::unwrap_used,
    reason = "a helper that cannot prepare its test should fail it"
)]

mod attributes;
mod cache;
mod common;
mod compression;
mod damaged;
mod map;
mod reading;
mod samples;
mod textures;
mod touch;
