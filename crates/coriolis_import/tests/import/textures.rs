//! Base colour textures: PNG only, each held once.

use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::image::Image;
use coriolis_import::{
    ImportedModel, MAX_TEXTURE_SIDE, SourceTexture, TextureError, decode_png, encode_png,
};

use crate::common::{GltfBuilder, Project, path, png_of, square};

/// First bytes of a JPEG file.
const JPEG_START: [u8; 4] = [0xff, 0xd8, 0xff, 0xe0];

const RED: [u8; 4] = [255, 0, 0, 255];

/// Bytes of the chunk that closes a PNG file.
const PNG_END_BYTES: usize = 12;

/// A square wearing a texture kept in the model's own buffer.
fn textured(image: &[u8], mime_type: &str) -> GltfBuilder {
    let mut gltf = GltfBuilder::default();
    let texture = gltf.texture_in_buffer(image, mime_type);
    let material = gltf.material("paint", [0.5, 1.0, 1.0], Some(texture));
    let primitive = square(&mut gltf, Some(material));
    let mesh = gltf.mesh("Mesh", &[primitive]);
    gltf.node("Object", mesh, "");
    gltf
}

fn texture_of(model: &ImportedModel) -> Fingerprint {
    match model.parts[0].gltf.base_colour_texture {
        Some(SourceTexture::Image { image, uv: 0 }) => image,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_png_texture_is_kept_in_the_cache_and_decoded_back() {
    let project = Project::new("png");
    let png = png_of(4, 2, RED);
    project.write("wall.glb", &textured(&png, "image/png").glb());
    let model = project.import("wall.glb");
    assert!(model.warnings.is_empty(), "{:?}", model.warnings);
    let texture = texture_of(&model);
    assert_eq!(texture, Fingerprint::of(&png));
    assert_eq!(model.textures(), [texture]);
    let image = project.importer().load_texture(texture).unwrap();
    assert_eq!(image, Image::plain(4, 2, RED));
}

#[test]
fn identical_textures_of_two_models_are_one() {
    let project = Project::new("shared_texture");
    let png = png_of(2, 2, RED);
    // In the buffer of one model, beside another as a file.
    project.write("first.glb", &textured(&png, "image/png").glb());
    let mut gltf = GltfBuilder::default();
    let texture = gltf.texture_file("textures/red.png");
    let material = gltf.material("paint", [1.0; 3], Some(texture));
    let primitive = square(&mut gltf, Some(material));
    let mesh = gltf.mesh("Mesh", &[primitive]);
    gltf.node("Object", mesh, "");
    project.write_separate("kit/second", &gltf);
    project.write("kit/textures/red.png", &png);

    let (first, second) = (
        project.import("first.glb"),
        project.import("kit/second.gltf"),
    );
    assert_eq!(texture_of(&first), texture_of(&second));
    let cached = project.folders().imported.join("textures");
    assert_eq!(std::fs::read_dir(cached).unwrap().count(), 1);
}

#[test]
fn a_texture_that_is_not_png_shows_the_missing_pattern_and_says_why() {
    let project = Project::new("jpeg");
    project.write("wall.glb", &textured(&JPEG_START, "image/jpeg").glb());
    let mut importer = project.importer();
    let outcome = importer.import(&path("wall.glb")).unwrap();
    assert_eq!(outcome.warnings.len(), 1);
    assert!(
        outcome.warnings[0].contains("not a PNG file"),
        "{:?}",
        outcome.warnings
    );
    let model = importer.load(&path("wall")).unwrap();
    assert_eq!(
        model.parts[0].gltf.base_colour_texture,
        Some(SourceTexture::Unusable)
    );
    // The warning is kept with the model: it shows again at each launch.
    assert_eq!(model.warnings, outcome.warnings);
    assert_eq!(
        project
            .importer()
            .import(&path("wall.glb"))
            .unwrap()
            .warnings,
        outcome.warnings
    );
}

#[test]
fn a_damaged_or_oversized_png_is_refused() {
    assert_eq!(decode_png(&JPEG_START), Err(TextureError::NotPng));
    let png = png_of(8, 8, RED);
    // Cut anywhere before its closing chunk, the image is incomplete.
    for length in 0..png.len() - PNG_END_BYTES {
        assert!(decode_png(&png[..length]).is_err(), "{length}");
    }
    let too_wide = png_of(MAX_TEXTURE_SIDE + 1, 1, RED);
    assert_eq!(
        decode_png(&too_wide),
        Err(TextureError::TooLarge {
            width: MAX_TEXTURE_SIDE + 1,
            height: 1
        })
    );
    assert!(decode_png(&png_of(MAX_TEXTURE_SIDE, 1, RED)).is_ok());
}

#[test]
fn every_kind_of_png_becomes_four_channels() {
    let encoded = |color: png::ColorType, depth: png::BitDepth, pixel: &[u8]| {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
        encoder.set_color(color);
        encoder.set_depth(depth);
        if color == png::ColorType::Indexed {
            encoder.set_palette(vec![10, 20, 30, 40, 50, 60]);
        }
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(pixel).unwrap();
        writer.finish().unwrap();
        bytes
    };
    let eight = png::BitDepth::Eight;
    for (bytes, expected) in [
        (
            encoded(png::ColorType::Rgb, eight, &[1, 2, 3]),
            [1, 2, 3, 255],
        ),
        (
            encoded(png::ColorType::Grayscale, eight, &[7]),
            [7, 7, 7, 255],
        ),
        (
            encoded(png::ColorType::GrayscaleAlpha, eight, &[7, 9]),
            [7, 7, 7, 9],
        ),
        (
            encoded(png::ColorType::Indexed, eight, &[1]),
            [40, 50, 60, 255],
        ),
        (
            encoded(
                png::ColorType::Rgba,
                png::BitDepth::Sixteen,
                &[1, 0, 2, 0, 3, 0, 4, 0],
            ),
            [1, 2, 3, 4],
        ),
    ] {
        assert_eq!(decode_png(&bytes), Ok(Image::plain(1, 1, expected)));
    }
}

#[test]
fn an_image_written_as_png_reads_back_to_the_same_pixels() {
    let image = Image::from_fn(7, 3, |x, y| {
        let shade = u8::try_from(x * 30 + y * 5).unwrap();
        [
            shade,
            255 - shade,
            shade / 2,
            255 - u8::try_from(y).unwrap(),
        ]
    });
    let bytes = encode_png(&image).unwrap();
    assert_eq!(decode_png(&bytes), Ok(image));
}
