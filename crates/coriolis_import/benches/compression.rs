//! Cost of compressing one of the largest textures a model may wear, with
//! its smaller versions: fast, which an export waits for before it shows,
//! and at high quality, which replaces it a moment later. Making the
//! smaller versions is measured by `coriolis_core`'s `mips` benchmark.

use std::hint::black_box;

use coriolis_core::encoded_texture::TextureEncoding;
use coriolis_core::image::Image;
use coriolis_core::texture::{MipChain, TextureRole};
use coriolis_import::{CompressionQuality, MAX_TEXTURE_SIDE, encode};
use criterion::{Criterion, criterion_group, criterion_main};

/// How many times each measurement is taken: one at high quality takes
/// seconds.
const SAMPLE_COUNT: usize = 10;

/// Period of the ripple of the measured texture, in texels.
const RIPPLE: u32 = 37;

/// A value of a channel, kept within a byte.
fn byte(value: u32) -> u8 {
    u8::try_from(value).unwrap_or(u8::MAX)
}

/// A texture as large as a texture may be, shaded softly with a ripple, as
/// a painted one is.
fn painted() -> Image {
    let side = MAX_TEXTURE_SIDE;
    Image::from_fn(side, side, |x, y| {
        [
            byte(64 + x * 128 / side),
            byte(48 + y * 96 / side),
            byte(32 + (x * 7 + y * 3) % RIPPLE * 4),
            u8::MAX,
        ]
    })
}

fn compression(criterion: &mut Criterion) {
    let colour = MipChain::build(painted(), TextureRole::BaseColour, None);
    let normals = MipChain::build(painted(), TextureRole::Normal, None);
    let mut group = criterion.benchmark_group("compression");
    group.sample_size(SAMPLE_COUNT);
    for (name, quality) in [
        (
            "fast BC7 of a 4096 base colour with its levels",
            CompressionQuality::Fast,
        ),
        (
            "high-quality BC7 of a 4096 base colour with its levels",
            CompressionQuality::High,
        ),
    ] {
        group.bench_function(name, |bencher| {
            bencher.iter(|| encode(black_box(&colour), TextureEncoding::Bc7, quality));
        });
    }
    group.bench_function("BC5 of a 4096 normal map with its levels", |bencher| {
        bencher.iter(|| {
            encode(
                black_box(&normals),
                TextureEncoding::Bc5,
                CompressionQuality::High,
            )
        });
    });
    group.finish();
}

criterion_group!(benches, compression);
criterion_main!(benches);
