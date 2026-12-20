//! Cost of importing one model of the size an artist authors, its levels
//! of detail included, and of decoding one of the largest textures a model
//! may wear: what an export from Blender waits for before it shows in the
//! running client. The levels alone are measured by `coriolis_geometry`'s
//! `levels` benchmark.

use std::fs;
use std::hint::black_box;
use std::path::PathBuf;

use coriolis_core::content::{ContentFolders, ContentPath};
use coriolis_core::image::Image;
use coriolis_import::{Importer, MAX_TEXTURE_SIDE, decode_png, encode_png};
use criterion::{BatchSize, Criterion, criterion_group, criterion_main};

/// Quads along each side of the model: twice this squared is about a
/// hundred thousand triangles.
const GRID_QUADS: u16 = 224;

/// Indices that draw a quad: two triangles.
const INDICES_PER_QUAD: u32 = 6;

/// Distance between two neighbouring vertices of the model, in metres.
const GRID_STEP: f32 = 0.05;

/// Height of the waves of the model, in metres, and how many vertices one
/// wave spans: a flat grid would be kinder to the importer than a real
/// model.
const WAVE_HEIGHT: f32 = 0.2;
const WAVE_SPAN: f32 = 9.0;

/// How many times each measurement is taken: one takes a good fraction of
/// a second.
const SAMPLE_COUNT: usize = 10;

/// The glTF component types of 32-bit floats and of 32-bit indices.
const GLTF_FLOAT: u32 = 5126;
const GLTF_UNSIGNED_INT: u32 = 5125;

/// A wavy square grid as a glTF file and the buffer beside it.
fn grid_model(buffer_name: &str) -> (String, Vec<u8>) {
    let side = GRID_QUADS + 1;
    let mut buffer = Vec::new();
    for row in 0..side {
        for column in 0..side {
            let (column, row) = (f32::from(column), f32::from(row));
            let (x, z) = (column * GRID_STEP, row * GRID_STEP);
            let height = WAVE_HEIGHT * (column / WAVE_SPAN).sin() * (row / WAVE_SPAN).cos();
            for coordinate in [x, height, z] {
                buffer.extend(coordinate.to_le_bytes());
            }
        }
    }
    let positions_size = buffer.len();
    let (side, quads) = (u32::from(side), u32::from(GRID_QUADS));
    for row in 0..quads {
        for column in 0..quads {
            let corner = row * side + column;
            for index in [
                corner,
                corner + side,
                corner + 1,
                corner + 1,
                corner + side,
                corner + side + 1,
            ] {
                buffer.extend(index.to_le_bytes());
            }
        }
    }
    let (vertex_count, index_count) = (side * side, quads * quads * INDICES_PER_QUAD);
    let indices_size = buffer.len() - positions_size;
    let extent = f32::from(GRID_QUADS) * GRID_STEP;
    let gltf = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
"nodes":[{{"mesh":0,"name":"Grid"}}],
"meshes":[{{"name":"Grid","primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],
"buffers":[{{"uri":"{buffer_name}","byteLength":{}}}],
"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{positions_size}}},
{{"buffer":0,"byteOffset":{positions_size},"byteLength":{indices_size}}}],
"accessors":[{{"bufferView":0,"componentType":{GLTF_FLOAT},"count":{vertex_count},"type":"VEC3",
"min":[0,{},0],"max":[{extent},{WAVE_HEIGHT},{extent}]}},
{{"bufferView":1,"componentType":{GLTF_UNSIGNED_INT},"count":{index_count},"type":"SCALAR"}}]}}"#,
        buffer.len(),
        -WAVE_HEIGHT
    );
    (gltf, buffer)
}

/// A PNG file as large as a texture may be, whose pixels vary the way a
/// painted texture's do rather than being one colour.
fn large_png() -> Vec<u8> {
    let side = MAX_TEXTURE_SIDE;
    let mut pixels = Vec::new();
    for y in 0..side {
        for x in 0..side {
            pixels.extend((x * x + y * 3).to_le_bytes());
        }
    }
    Image::from_pixels(side, side, pixels)
        .map_err(|error| error.to_string())
        .and_then(|image| encode_png(&image).map_err(|error| error.to_string()))
        .unwrap_or_else(|error| panic!("the texture could not be written: {error}"))
}

/// A project folder of its own for the benchmark, emptied first.
fn project() -> ContentFolders {
    let root: PathBuf =
        std::env::temp_dir().join(format!("coriolis_import_benchmark_{}", std::process::id()));
    // It only exists when an earlier run of the same number was cut short.
    let _ = fs::remove_dir_all(&root);
    ContentFolders {
        content: root.join("content"),
        imported: root.join("imported"),
    }
}

fn import(criterion: &mut Criterion) {
    let folders = project();
    let source = ContentPath::new("grid.gltf")
        .unwrap_or_else(|error| panic!("the name of the model is refused: {error}"));
    let (gltf, buffer) = grid_model("grid.bin");
    fs::create_dir_all(&folders.content)
        .and_then(|()| fs::write(folders.content.join("grid.gltf"), gltf))
        .and_then(|()| fs::write(folders.content.join("grid.bin"), buffer))
        .unwrap_or_else(|error| panic!("the model could not be written: {error}"));
    let texture = large_png();

    let mut group = criterion.benchmark_group("import");
    group.sample_size(SAMPLE_COUNT);
    group.bench_function(
        "import a model of a hundred thousand triangles with its levels of detail and tangents",
        |bencher| {
            bencher.iter_batched(
                || {
                    // Without its cache, the model is converted every time.
                    let _ = fs::remove_dir_all(&folders.imported);
                    Importer::new(folders.clone())
                },
                |mut importer| {
                    importer
                        .import(black_box(&source))
                        .unwrap_or_else(|error| panic!("the model was refused: {error}"))
                },
                BatchSize::PerIteration,
            );
        },
    );
    group.bench_function("decode a texture of the largest size", |bencher| {
        bencher.iter(|| decode_png(black_box(&texture)));
    });
    group.finish();
    // Left behind, it would only take room in the temporary folder.
    let _ = fs::remove_dir_all(folders.content.parent().unwrap_or(&folders.content));
}

criterion_group!(benches, import);
criterion_main!(benches);
