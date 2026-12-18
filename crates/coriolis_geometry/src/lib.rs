//! Geometry processing of the Coriolis engine.
//!
//! Turns a mesh into what the renderer draws: clusters of a few dozen
//! triangles, each with the bounds that tell whether it can be seen. The
//! renderer uses it when a scene loads; asset import will from step 6a.
//! The dedicated server never needs it.

mod clusters;

pub use clusters::{
    Cluster, ClusteredMesh, ClusteredMeshParts, GeometryError, MAX_CLUSTER_TRIANGLES,
    MAX_CLUSTER_VERTICES, NormalCone, Sphere,
};
