//! Cost of making the levels of detail of a mesh: what an import of a
//! model of the size an artist authors adds, and what the client adds for
//! each mesh it generates when a scene loads. Kept apart from the import
//! benchmark, which reads, converts and stores a model as well.

use std::hint::black_box;

use coriolis_core::math::{Vec2, Vec3, Vec4};
use coriolis_core::mesh::{Mesh, Vertex};
use coriolis_geometry::{DetailedMesh, ReductionSettings};
use coriolis_samples::{District, DistrictKind, ObjectModel};
use criterion::{Criterion, criterion_group, criterion_main};

/// Quads along each side of the model: twice this squared is about a
/// hundred thousand triangles.
const GRID_QUADS: u16 = 224;

/// Distance between two neighbouring vertices of the model, and the
/// height and span of its waves, in metres: a flat grid would be kinder to
/// the simplifier than a real model.
const GRID_STEP: f32 = 0.05;
const WAVE_HEIGHT: f32 = 0.2;
const WAVE_SPAN: f32 = 0.45;

/// How many times each measurement is taken: one takes a good fraction of
/// a second.
const SAMPLE_COUNT: usize = 10;

/// A wavy square grid of about a hundred thousand triangles, with smooth
/// normals and texture coordinates.
fn wavy_grid() -> Mesh {
    let side = GRID_QUADS + 1;
    let mut vertices = Vec::new();
    for row in 0..side {
        for column in 0..side {
            let (x, y) = (f32::from(column) * GRID_STEP, f32::from(row) * GRID_STEP);
            let (along_x, along_y) = (x / WAVE_SPAN, y / WAVE_SPAN);
            let slope_x = WAVE_HEIGHT / WAVE_SPAN * along_x.cos() * along_y.cos();
            let slope_y = -WAVE_HEIGHT / WAVE_SPAN * along_x.sin() * along_y.sin();
            let length = (slope_x * slope_x + slope_y * slope_y + 1.0).sqrt();
            vertices.push(Vertex::new(
                Vec3::new(x, y, WAVE_HEIGHT * along_x.sin() * along_y.cos()),
                Vec3::new(-slope_x / length, -slope_y / length, 1.0 / length),
                Vec2::new(x, y),
                Vec4::X,
            ));
        }
    }
    let (side, quads) = (u32::from(side), u32::from(GRID_QUADS));
    let mut indices = Vec::new();
    for row in 0..quads {
        for column in 0..quads {
            let corner = row * side + column;
            indices.extend([
                corner,
                corner + 1,
                corner + side + 1,
                corner,
                corner + side + 1,
                corner + side,
            ]);
        }
    }
    Mesh::from_parts(vertices, indices)
        .unwrap_or_else(|error| panic!("the grid could not be built: {error}"))
}

/// Every mesh the client generates when the district loads: one per kind
/// of block, and one per model of repeated object.
fn district_meshes() -> Vec<Mesh> {
    let district = District::generate();
    let mut meshes = Vec::new();
    for kind in DistrictKind::ALL {
        meshes.push(
            district
                .mesh_of(kind)
                .unwrap_or_else(|error| panic!("{kind:?} could not be built: {error}")),
        );
    }
    for model in ObjectModel::ALL {
        meshes.push(
            model
                .mesh()
                .unwrap_or_else(|error| panic!("{model:?} could not be built: {error}")),
        );
    }
    meshes
}

fn levels(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("levels of detail");
    group.sample_size(SAMPLE_COUNT);
    let settings = ReductionSettings::default();
    group.bench_function(
        "make the levels of a model of 100,000 triangles",
        |bencher| {
            let mesh = wavy_grid();
            bencher.iter(|| DetailedMesh::build(black_box(&mesh), settings));
        },
    );
    group.bench_function("make the levels of a skip of the district", |bencher| {
        let mesh = ObjectModel::Skip
            .mesh()
            .unwrap_or_else(|error| panic!("the skip could not be built: {error}"));
        bencher.iter(|| DetailedMesh::build(black_box(&mesh), settings));
    });
    let meshes = district_meshes();
    group.bench_function("make the levels of every mesh of the district", |bencher| {
        bencher.iter(|| {
            meshes
                .iter()
                .map(|mesh| DetailedMesh::build(black_box(mesh), settings))
                .collect::<Vec<_>>()
        });
    });
    group.bench_function(
        "cut every mesh of the district into clusters, without levels",
        |bencher| {
            bencher.iter(|| {
                meshes
                    .iter()
                    .map(|mesh| DetailedMesh::whole(black_box(mesh)))
                    .collect::<Vec<_>>()
            });
        },
    );
    group.finish();
}

criterion_group!(benches, levels);
criterion_main!(benches);
