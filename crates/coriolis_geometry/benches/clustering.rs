//! Cost of cutting one repeated object of the district into clusters, which
//! the client does for every mesh when a scene loads.

use std::hint::black_box;

use coriolis_geometry::ClusteredMesh;
use coriolis_samples::ObjectModel;
use criterion::{Criterion, criterion_group, criterion_main};

fn clustering(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("clustering");
    group.bench_function("cut a skip of the district into clusters", |bencher| {
        let mesh = ObjectModel::Skip
            .mesh()
            .unwrap_or_else(|error| panic!("the skip could not be built: {error}"));
        bencher.iter(|| ClusteredMesh::build(black_box(&mesh)));
    });
    group.finish();
}

criterion_group!(benches, clustering);
criterion_main!(benches);
