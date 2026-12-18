//! The place a server simulates.

use coriolis_core::math::StartPoint;
use coriolis_core::solid::Solid;
use coriolis_net::MAX_SCENE_NAME_LENGTH;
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
    /// Its name is empty or longer than clients can be told.
    #[error("the name of a scene must be 1 to {MAX_SCENE_NAME_LENGTH} bytes long")]
    Name,
}

/// What a server needs to know of a place: its name, which clients are told
/// so that they load the same place, what characters collide with, where
/// they start, and how low is too low.
pub struct Scene {
    pub(crate) name: String,
    pub(crate) collision: StaticCollisionWorld,
    pub(crate) start_points: Vec<StartPoint>,
    pub(crate) fall_limit: f32,
}

impl Scene {
    /// Builds a scene from its name, its scenery, its start points and the
    /// height under which a character has fallen out of it.
    ///
    /// # Errors
    ///
    /// Fails when the name is empty or too long, when the scenery has no
    /// volume to collide with or when there is no start point.
    pub fn new(
        name: &str,
        solids: impl IntoIterator<Item = Solid>,
        start_points: Vec<StartPoint>,
        fall_limit: f32,
    ) -> Result<Self, SceneError> {
        if name.is_empty() || name.len() > MAX_SCENE_NAME_LENGTH {
            return Err(SceneError::Name);
        }
        if start_points.is_empty() {
            return Err(SceneError::NoStartPoint);
        }
        Ok(Self {
            name: name.to_owned(),
            collision: StaticCollisionWorld::new(solids)?,
            start_points,
            fall_limit,
        })
    }
}
