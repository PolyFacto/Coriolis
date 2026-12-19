//! A model of many triangles for the benchmarks: rolling ground, collided
//! against by its triangles as a model without a simple volume is.

use std::sync::Arc;

use coriolis_core::content::{
    CollisionMesh, CollisionSettings, ContentPath, Disappearance, MaterialRun, ModelCollision,
    PlacedCollision,
};
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::math::{Mat4, Vec3};

/// Height of the waves of the ground above and below its middle, and the
/// distance over which they repeat, in metres: gentle enough to walk on.
const WAVE_HEIGHT: f32 = 0.1;
const WAVE_LENGTH: f32 = 4.0;

/// How high the ground is at a point of it.
pub(crate) fn ground_height(x: f32, y: f32) -> f32 {
    let turns = std::f32::consts::TAU / WAVE_LENGTH;
    WAVE_HEIGHT * (x * turns).sin() * (y * turns).sin()
}

/// Rolling ground of `cells.0` by `cells.1` squares of two triangles,
/// `size` metres wide and long, with its low corner at `corner`.
pub(crate) fn rolling_ground(corner: Vec3, size: (f32, f32), cells: (u16, u16)) -> PlacedCollision {
    let (columns, rows) = (u32::from(cells.0), u32::from(cells.1));
    let vertices = (0..=cells.1)
        .flat_map(|row| (0..=cells.0).map(move |column| (column, row)))
        .map(|(column, row)| {
            let x = size.0 * f32::from(column) / f32::from(cells.0);
            let y = size.1 * f32::from(row) / f32::from(cells.1);
            Vec3::new(x, y, ground_height(x, y))
        })
        .collect();
    let triangles: Vec<[u32; 3]> = (0..rows)
        .flat_map(|row| (0..columns).map(move |column| row * (columns + 1) + column))
        .flat_map(|low| {
            let high = low + columns + 1;
            [[low, low + 1, high + 1], [low, high + 1, high]]
        })
        .collect();
    let materials = vec![MaterialRun {
        material: "M_Ground".to_owned(),
        triangle_count: u32::try_from(triangles.len()).unwrap(),
    }];
    let mesh = CollisionMesh::new(vertices, triangles, materials).unwrap();
    PlacedCollision {
        model: ContentPath::new("benchmark/ground").unwrap(),
        world_from_local: Mat4::from_translation(corner),
        collision: Arc::new(
            ModelCollision::new(Vec::new(), mesh, CollisionSettings::default()).unwrap(),
        ),
        identity: Fingerprint::of(b"ground"),
        disappears: Disappearance::Auto,
    }
}
