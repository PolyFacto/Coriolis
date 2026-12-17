//! The place a server simulates.

use coriolis_core::math::StartPoint;
use coriolis_core::solid::Solid;
use coriolis_physics::{PhysicsError, StaticCollisionWorld};
use thiserror::Error;

/// Reason a scene cannot be simulated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SceneError {
    /// Its scenery could not be turned into collision volumes.
    #[error("the collisions of the scene could not be built: {0}")]
    Physics(#[from] PhysicsError),
    /// There is nowhere to put a character.
    #[error("the scene has no start point")]
    NoStartPoint,
}

/// What a server needs to know of a place: what characters collide with,
/// where they start, and how low is too low.
pub struct Scene {
    pub(crate) collision: StaticCollisionWorld,
    pub(crate) start_points: Vec<StartPoint>,
    pub(crate) fall_limit: f32,
}

impl Scene {
    /// Builds a scene from its scenery, its start points and the height
    /// under which a character has fallen out of it.
    ///
    /// # Errors
    ///
    /// Fails when the scenery has no volume to collide with or when there
    /// is no start point.
    pub fn new(
        solids: impl IntoIterator<Item = Solid>,
        start_points: Vec<StartPoint>,
        fall_limit: f32,
    ) -> Result<Self, SceneError> {
        if start_points.is_empty() {
            return Err(SceneError::NoStartPoint);
        }
        Ok(Self {
            collision: StaticCollisionWorld::new(solids)?,
            start_points,
            fall_limit,
        })
    }
}
