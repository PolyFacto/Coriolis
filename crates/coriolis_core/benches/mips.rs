//! Cost of making the smaller versions of a large texture, as the import of
//! every texture does.

use coriolis_core::image::Image;
use coriolis_core::random::SeededRandom;
use coriolis_core::texture::{MipChain, TextureRole};
use criterion::{BatchSize, Criterion, criterion_group, criterion_main};

/// Side of the measured texture, in texels: the largest a sample asset uses.
const SIDE: u32 = 4096;

/// Alpha threshold of the measured cutout.
const CUTOUT: f32 = 0.5;

/// Number of measurements of each case: a chain takes long enough that
/// fewer than criterion's default suffice.
const SAMPLES: usize = 10;

/// A texture of noise, the same for the same seed.
fn noise(seed: u64) -> Image {
    Image::from_fn(SIDE, SIDE, |x, y| {
        let place = (u64::from(y) << u32::BITS) | u64::from(x);
        let [red, green, blue, alpha, ..] = SeededRandom::new(seed ^ place).draw().to_le_bytes();
        [red, green, blue, alpha]
    })
}

fn mips(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("mips");
    group.sample_size(SAMPLES);
    let colour = noise(1);
    group.bench_function("base colour of 4096 by 4096 with cutout", |bencher| {
        bencher.iter_batched(
            || colour.clone(),
            |image| MipChain::build(image, TextureRole::BaseColour, Some(CUTOUT)),
            BatchSize::LargeInput,
        );
    });
    let normals = noise(2);
    group.bench_function("normal map of 4096 by 4096", |bencher| {
        bencher.iter_batched(
            || normals.clone(),
            |image| MipChain::build(image, TextureRole::Normal, None),
            BatchSize::LargeInput,
        );
    });
    group.finish();
}

criterion_group!(benches, mips);
criterion_main!(benches);
