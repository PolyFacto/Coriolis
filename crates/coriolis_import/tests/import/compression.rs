//! Textures compressed for the graphics card: fast first, then at high
//! quality, both kept in the cache.

use std::fs;

use coriolis_core::encoded_texture::TextureEncoding;
use coriolis_core::texture::TextureRole;
use coriolis_import::{CompressionQuality, MapReader, MapUpdate, TextureKey, TexturePace};

use crate::common::{Project, png_of, two_material_model};

/// A project whose map places a model wearing the material `wood`, whose
/// file names `material`'s maps.
fn project(test: &str, material: &str) -> Project {
    let project = Project::new(test);
    project.write("crate.glb", &two_material_model().glb());
    project.write(
        "maps/yard/crate.ron",
        r#"(model: "crate", position: (0, 0, 0))"#.as_bytes(),
    );
    project.write("textures/wood.png", &png_of(8, 8, [200, 150, 100, 255]));
    project.write(
        "textures/wood_normal.png",
        &png_of(8, 8, [128, 128, 255, 255]),
    );
    project.write("materials/wood.ron", material.as_bytes());
    project
}

/// A material file that names a base colour.
const BASE_COLOUR: &str = r#"(surface: "wood", base_colour: (texture: "textures/wood.png"))"#;

fn reader(project: &Project, pace: TexturePace) -> MapReader {
    MapReader::new(project.folders(), "yard", pace)
}

/// The one texture of an update, with its key.
fn only_texture(
    update: &MapUpdate,
) -> (TextureKey, coriolis_core::encoded_texture::EncodedTexture) {
    assert!(update.problems.is_empty(), "{:?}", update.problems);
    assert_eq!(update.textures.len(), 1);
    update.textures[0].clone()
}

#[test]
fn a_new_texture_shows_fast_then_is_refined_and_kept() {
    let project = project("compression_refined", BASE_COLOUR);
    let mut reader = reader(&project, TexturePace::FastThenHigh);
    let (key, fast) = only_texture(&reader.read());
    assert_eq!(key.role, TextureRole::BaseColour);
    assert_eq!(fast.encoding(), TextureEncoding::Bc7);
    assert_eq!(reader.refining_count(), 1);
    let importer = project.importer();
    assert!(
        importer
            .encoded_texture_file(&key, CompressionQuality::Fast)
            .is_file()
    );

    let refinement = reader.refine().unwrap();
    assert!(refinement.problems.is_empty(), "{:?}", refinement.problems);
    assert_eq!(refinement.key, key);
    let high = refinement.texture.unwrap();
    assert_eq!(high.encoding(), TextureEncoding::Bc7);
    assert_eq!(reader.refining_count(), 0);
    assert!(reader.refine().is_none());
    // The fast one gave way to the high-quality one in the cache.
    assert!(
        importer
            .encoded_texture_file(&key, CompressionQuality::High)
            .is_file()
    );
    assert!(
        !importer
            .encoded_texture_file(&key, CompressionQuality::Fast)
            .is_file()
    );
    // Reading again hands over nothing new.
    assert!(reader.read().textures.is_empty());

    // A later launch shows the high-quality one at once, with nothing left
    // to refine.
    let mut later = self::reader(&project, TexturePace::FastThenHigh);
    let (_, shown) = only_texture(&later.read());
    assert_eq!(shown, high);
    assert_eq!(later.refining_count(), 0);
}

#[test]
fn a_launch_before_the_refinement_finds_the_fast_one_and_refines_it() {
    let project = project("compression_fast_kept", BASE_COLOUR);
    let (_, fast) = only_texture(&reader(&project, TexturePace::FastThenHigh).read());
    let mut later = reader(&project, TexturePace::FastThenHigh);
    let (_, shown) = only_texture(&later.read());
    assert_eq!(shown, fast);
    assert_eq!(later.refining_count(), 1);
    assert!(later.refine().unwrap().texture.is_some());
}

#[test]
fn reference_images_get_the_high_quality_at_once() {
    let project = project("compression_at_once", BASE_COLOUR);
    let mut reader = reader(&project, TexturePace::HighAtOnce);
    let (key, texture) = only_texture(&reader.read());
    assert_eq!(reader.refining_count(), 0);
    let importer = project.importer();
    assert_eq!(
        importer.load_encoded_texture(&key, CompressionQuality::High),
        Some(texture)
    );
    assert!(
        !importer
            .encoded_texture_file(&key, CompressionQuality::Fast)
            .is_file()
    );
}

#[test]
fn normal_maps_and_uncompressed_textures_have_one_quality() {
    let project = project(
        "compression_one_quality",
        r#"(surface: "wood",
            base_colour: (texture: "textures/wood.png", compression: Uncompressed),
            normal: (texture: "textures/wood_normal.png"))"#,
    );
    let mut reader = reader(&project, TexturePace::FastThenHigh);
    let update = reader.read();
    // The test model has no tangents, which a normal map makes worth
    // saying, and nothing else is wrong.
    assert!(
        update
            .problems
            .iter()
            .all(|problem| problem.reason.contains("without tangents")),
        "{:?}",
        update.problems
    );
    let mut encodings: Vec<(TextureRole, TextureEncoding)> = update
        .textures
        .iter()
        .map(|(key, texture)| {
            assert_eq!(key.encoding, texture.encoding());
            (key.role, key.encoding)
        })
        .collect();
    encodings.sort_by_key(|(role, _)| TextureRole::ALL.iter().position(|known| known == role));
    assert_eq!(
        encodings,
        [
            (TextureRole::BaseColour, TextureEncoding::Rgba8),
            (TextureRole::Normal, TextureEncoding::Bc5)
        ]
    );
    assert_eq!(reader.refining_count(), 0);
}

#[test]
fn a_damaged_texture_of_the_cache_is_made_again() {
    let project = project("compression_damaged", BASE_COLOUR);
    let (key, texture) = only_texture(&reader(&project, TexturePace::HighAtOnce).read());
    let file = project
        .importer()
        .encoded_texture_file(&key, CompressionQuality::High);
    let mut bytes = fs::read(&file).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x40;
    fs::write(&file, &bytes).unwrap();
    assert_eq!(
        project
            .importer()
            .load_encoded_texture(&key, CompressionQuality::High),
        None
    );
    let (_, again) = only_texture(&reader(&project, TexturePace::HighAtOnce).read());
    assert_eq!(again, texture);
    assert_eq!(
        project
            .importer()
            .load_encoded_texture(&key, CompressionQuality::High),
        Some(texture)
    );
}

#[test]
fn a_texture_saved_again_before_its_refinement_is_not_refined_from_the_new_picture() {
    let project = project("compression_changed", BASE_COLOUR);
    let mut reader = reader(&project, TexturePace::FastThenHigh);
    let (key, _) = only_texture(&reader.read());
    project.write("textures/wood.png", &png_of(8, 8, [10, 20, 30, 255]));
    let refinement = reader.refine().unwrap();
    assert!(refinement.texture.is_none());
    assert_eq!(refinement.problems.len(), 1, "{:?}", refinement.problems);
    assert!(
        refinement.problems[0]
            .reason
            .contains("changed while it was read")
    );
    assert!(
        !project
            .importer()
            .encoded_texture_file(&key, CompressionQuality::High)
            .is_file()
    );
    // Reading again hands over the new picture, which waits in turn.
    let (new_key, _) = only_texture(&reader.read());
    assert_ne!(new_key, key);
    assert_eq!(reader.refining_count(), 1);
}

#[test]
fn a_texture_no_material_names_any_more_is_not_refined() {
    let project = project("compression_dropped", BASE_COLOUR);
    let mut reader = reader(&project, TexturePace::FastThenHigh);
    only_texture(&reader.read());
    project.write("materials/wood.ron", br#"(surface: "wood")"#);
    assert!(reader.read().textures.is_empty());
    assert_eq!(reader.refining_count(), 0);
    assert!(reader.refine().is_none());
}
