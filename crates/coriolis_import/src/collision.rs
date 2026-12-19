//! Building what a model is collided against from what its file holds.

use std::collections::HashMap;

use coriolis_core::content::{
    CollisionMesh, CollisionSettings, InvalidCollision, MaterialRun, ModelCollision,
};
use coriolis_core::math::Vec3;

use crate::hull::Hull;
use crate::source::SourcePart;

/// Number of corners of a triangle.
const TRIANGLE_CORNERS: usize = 3;

/// The collision of a model: its simple volumes, and as complex collision
/// the triangles that are drawn, part after part.
///
/// Corners drawn at the same place are one corner here: a seam of the
/// texture or a hard edge splits what is drawn, not what is touched.
/// Triangles left without area are dropped, since they stop nothing.
pub(crate) fn build_collision(
    parts: &[SourcePart],
    hulls: Vec<Hull>,
    settings: CollisionSettings,
) -> Result<ModelCollision, InvalidCollision> {
    let mut places: HashMap<[u32; 3], u32> = HashMap::new();
    let mut vertices: Vec<Vec3> = Vec::new();
    let mut triangles = Vec::new();
    let mut materials = Vec::with_capacity(parts.len());
    for part in parts {
        let mut triangle_count = 0;
        let part_vertices = part.mesh.vertices();
        for corners in part.mesh.indices().chunks_exact(TRIANGLE_CORNERS) {
            let mut welded = [0; TRIANGLE_CORNERS];
            for (place, corner) in welded.iter_mut().zip(corners) {
                let position = part_vertices
                    .get(*corner as usize)
                    .ok_or(InvalidCollision::UnknownVertex)?
                    .position;
                let next =
                    u32::try_from(vertices.len()).map_err(|_| InvalidCollision::UnknownVertex)?;
                *place = *places.entry(position.map(f32::to_bits)).or_insert_with(|| {
                    vertices.push(Vec3::from_array(position));
                    next
                });
            }
            let [a, b, c] = welded;
            if a != b && b != c && a != c {
                triangles.push(welded);
                triangle_count += 1;
            }
        }
        if triangle_count > 0 {
            materials.push(MaterialRun {
                material: part.material.clone(),
                triangle_count,
            });
        }
    }
    ModelCollision::new(
        hulls.into_iter().map(|hull| hull.points).collect(),
        CollisionMesh::new(vertices, triangles, materials)?,
        settings,
    )
}
