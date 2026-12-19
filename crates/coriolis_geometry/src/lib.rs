//! Geometry processing of the Coriolis engine.
//!
//! Turns a mesh into what the renderer draws: levels of detail, each cut
//! into clusters of a few dozen triangles with the bounds that tell
//! whether they can be seen. The client and asset import use it; the
//! dedicated server never needs it.

mod clusters;
mod distance;
mod levels;

pub use clusters::{
    Cluster, ClusteredMesh, ClusteredMeshParts, GeometryError, MAX_CLUSTER_TRIANGLES,
    MAX_CLUSTER_VERTICES, NormalCone, Sphere,
};
pub use levels::{
    DetailedMesh, FIRST_PERMISSIVE_LEVEL, MAX_DETAIL_LEVELS, MIN_LEVEL_TRIANGLES,
    MIN_SHARE_OF_REDUCTION, ReducedModel, ReductionSettings, reduce_model,
};
