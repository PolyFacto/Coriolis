//! The place a server simulates.

use coriolis_core::content::{ContentProblem, MaterialFiles, PlacedCollision, scenery_fingerprint};
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::math::StartPoint;
use coriolis_core::solid::SurfacedSolid;
use coriolis_net::MAX_SCENE_NAME_LENGTH;
use coriolis_physics::{PhysicsError, StaticCollisionWorld};
use coriolis_sim::surface::{MaterialSurfaces, SurfaceTypes};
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
    /// The models placed in the scene and what the content says of their
    /// materials: what the surface of each triangle is resolved from,
    /// again each time the list of surface types changes its names.
    placed: Vec<PlacedCollision>,
    materials: MaterialFiles,
    /// The names of the list of surface types the surfaces were last
    /// resolved against, in order; none before the first time.
    resolved_against: Vec<String>,
}

/// The names of a list of surface types, in the order of the list.
fn names_of(types: &SurfaceTypes) -> Vec<String> {
    types
        .all()
        .map(|(_, surface)| surface.name.clone())
        .collect()
}

impl Scene {
    /// Builds a scene from its name, its generated scenery, its start
    /// points and the height under which a character has fallen out of it.
    /// No model is placed in it yet, and every surface has the default
    /// type until the scene is resolved against a list of surface types,
    /// which a server does when it is built.
    ///
    /// # Errors
    ///
    /// Fails when the name is empty or too long, when the scenery has no
    /// volume to collide with or when there is no start point.
    pub fn new(
        name: &str,
        solids: impl IntoIterator<Item = impl Into<SurfacedSolid>>,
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
            scenery: scenery_fingerprint(&[], &MaterialFiles::default()),
            start_points,
            fall_limit,
            placed: Vec::new(),
            materials: MaterialFiles::default(),
            resolved_against: Vec::new(),
        })
    }

    /// Places `placed` in the scene, in place of the models that were
    /// there. `materials` is what the content says of the materials they
    /// wear, and `types` the list of surface types these name.
    ///
    /// # Errors
    ///
    /// Fails when the models cannot be collided against; the scene then
    /// keeps the models it had.
    pub fn place(
        &mut self,
        placed: &[PlacedCollision],
        materials: &MaterialFiles,
        types: &SurfaceTypes,
    ) -> Result<(), SceneError> {
        self.collision = self.resolved(placed, materials, types)?;
        self.scenery = scenery_fingerprint(placed, materials);
        self.placed = placed.to_vec();
        self.materials = materials.clone();
        self.resolved_against = names_of(types);
        Ok(())
    }

    /// Gives every surface of the scene its type in `types`, when the
    /// names of that list are not those the scene was last resolved
    /// against: what is collided against is then built again from what
    /// the scene already holds. Returns whether it was. A list whose
    /// values alone changed rebuilds nothing.
    ///
    /// # Errors
    ///
    /// Fails when the models cannot be collided against; the scene then
    /// stays as it was.
    pub fn resolve(&mut self, types: &SurfaceTypes) -> Result<bool, SceneError> {
        let names = names_of(types);
        if names == self.resolved_against {
            return Ok(false);
        }
        self.collision = self.resolved(&self.placed, &self.materials, types)?;
        self.resolved_against = names;
        Ok(true)
    }

    /// What is collided against with `placed` in the scene and every
    /// surface given its type in `types`.
    fn resolved(
        &self,
        placed: &[PlacedCollision],
        materials: &MaterialFiles,
        types: &SurfaceTypes,
    ) -> Result<StaticCollisionWorld, SceneError> {
        let surfaces = MaterialSurfaces::resolve(materials, types);
        Ok(self
            .collision
            .with_solid_surfaces(&|name| types.id_of(name).unwrap_or_default())
            .with_models(placed, &|material| surfaces.of(material))?)
    }

    /// What is wrong with the surfaces of the scene for `types`: the
    /// material files that cannot be used, the materials without a file
    /// and the surface types the generated scenery names that the list
    /// does not have. All of them have the default type.
    #[must_use]
    pub fn surface_report(&self, types: &SurfaceTypes) -> SurfaceReport {
        let surfaces = MaterialSurfaces::resolve(&self.materials, types);
        SurfaceReport {
            problems: surfaces.problems,
            unset: surfaces.unset,
            unknown: self
                .collision
                .solid_surface_names()
                .into_iter()
                .filter(|name| types.id_of(name).is_none())
                .collect(),
        }
    }

    /// What tells the models placed in the scene from any other set.
    #[must_use]
    pub fn scenery(&self) -> Fingerprint {
        self.scenery
    }
}

/// What is wrong with the surfaces of a scene, see
/// [`Scene::surface_report`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SurfaceReport {
    /// The material files that cannot be used, and why.
    pub problems: Vec<ContentProblem>,
    /// The materials that have no file yet, in the order of their names.
    pub unset: Vec<String>,
    /// The surface types the generated scenery names that the list of
    /// surface types does not have.
    pub unknown: Vec<&'static str>,
}

impl SurfaceReport {
    /// Writes the report to the log, one line per kind of trouble.
    pub fn log(&self) {
        for problem in &self.problems {
            tracing::warn!("{}: {}", problem.file, problem.reason);
        }
        if !self.unset.is_empty() {
            tracing::info!(
                "materials without a surface type, which have the default one: {}",
                self.unset.join(", ")
            );
        }
        if !self.unknown.is_empty() {
            tracing::warn!(
                "surface types the generated scenery names and the list does not have, \
                 replaced by the default one: {}",
                self.unknown.join(", ")
            );
        }
    }
}
