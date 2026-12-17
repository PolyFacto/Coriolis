//! Collision queries of the Coriolis engine, implemented with Rapier.
//!
//! This is the only crate that names Rapier types. The simulation asks its
//! questions through `coriolis_sim::collision::CollisionWorld`; replacing the
//! physics library means rewriting this crate and nothing else.

mod static_world;

pub use static_world::{PhysicsError, StaticCollisionWorld};
