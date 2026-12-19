//! The place a server simulates.

use coriolis_core::content::{PlacedCollision, scenery_fingerprint};
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::math::StartPoint;
use coriolis_core::solid::Solid;
use coriolis_net::MAX_SCENE_NAME_LENGTH;
use coriolis_physics::{PhysicsError, StaticCollisionWorld};
use coriolis_sim::surface::MaterialSurfaces;
use thiserror::Error;

/// Reason a scene cannot be simulated.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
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
/// so that they load the same place, what characters and shots collide
/// with, where characters start, and how low is too low.
pub struct Scene {
    pub(crate) name: String,
    pub(crate) collision: StaticCollisionWorld,
    /// What tells the models placed in the scene, and what they are
    /// collided against, from any other set.
    pub(crate) scenery: Fingerprint,
    pub(crate) start_points: Vec<StartPoint>,
    pub(crate) fall_limit: f32,
}

impl Scene {
    /// Builds a scene from its name, its generated scenery, its start
    /// points and the height under which a character has fallen out of it.
    /// No model is placed in it yet.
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
            scenery: scenery_fingerprint(&[]),
            start_points,
            fall_limit,
        })
    }

    /// Places `placed` in the scene, in place of the models that were
    /// there. `surfaces` gives the surface type of their materials.
    ///
    /// # Errors
    ///
    /// Fails when the models cannot be collided against; the scene then
    /// keeps the models it had.
    pub fn place(
        &mut self,
        placed: &[PlacedCollision],
        surfaces: &MaterialSurfaces,
    ) -> Result<(), SceneError> {
        self.collision = self
            .collision
            .with_models(placed, &|material| surfaces.of(material))?;
        self.scenery = scenery_fingerprint(placed);
        Ok(())
    }

    /// What tells the models placed in the scene from any other set.
    #[must_use]
    pub fn scenery(&self) -> Fingerprint {
        self.scenery
    }
}
