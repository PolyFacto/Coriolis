//! The engine's own sample content: the models the owner exported from
//! Blender, and the program that imports them.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use coriolis_core::content::{ContentFolders, list_model_sources};
use coriolis_core::math::Vec3;
use coriolis_import::{ImportedModel, Importer, decode_png};
use coriolis_samples::layered_wall_textures;

use crate::common::{Project, path};

/// Slack on sizes, in metres, for the rounding of 32-bit floats.
const TOLERANCE: f32 = 1e-4;

/// The content folder of the repository.
fn sample_content() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content")
}

/// Imports a sample model into the cache of a test's project.
fn sample(importer: &mut Importer, model: &str) -> ImportedModel {
    importer.import(&path(&format!("{model}.glb"))).unwrap();
    importer.load(&path(model)).unwrap()
}

/// The corners of the box around a model.
fn extent(model: &ImportedModel) -> (Vec3, Vec3) {
    let positions = || {
        model
            .parts
            .iter()
            .flat_map(|part| part.mesh.full().vertices())
            .map(|vertex| Vec3::from_array(vertex.position))
    };
    (
        positions().fold(Vec3::splat(f32::INFINITY), Vec3::min),
        positions().fold(Vec3::splat(f32::NEG_INFINITY), Vec3::max),
    )
}

#[test]
fn the_three_sample_models_import() {
    let project = Project::new("samples");
    let mut importer = Importer::new(ContentFolders {
        content: sample_content(),
        imported: project.folders().imported,
    });
    let parts = |model: &ImportedModel| -> Vec<(String, usize)> {
        model
            .parts
            .iter()
            .map(|part| (part.material.clone(), part.mesh.full().triangle_count()))
            .collect()
    };

    // The crate: a bevelled cube of 2 m. Its collision volume is not drawn.
    let cube = sample(&mut importer, "samples/SM_Cube");
    assert_eq!(parts(&cube), [("M_Cube".to_owned(), 108)]);
    let (low, high) = extent(&cube);
    assert!(low.abs_diff_eq(Vec3::splat(-1.0), TOLERANCE), "{low}");
    assert!(high.abs_diff_eq(Vec3::splat(1.0), TOLERANCE), "{high}");

    // The stairs climb: they are taller than a step and stand upright.
    let stairs = sample(&mut importer, "samples/SM_Stairs");
    assert_eq!(parts(&stairs), [("M_Stairs".to_owned(), 164)]);
    let (low, high) = extent(&stairs);
    assert!(high.z - low.z > 1.0, "{low} {high}");

    let two = sample(&mut importer, "samples/SM_2_Mat_Object");
    assert_eq!(
        parts(&two),
        [("M_Cube".to_owned(), 12), ("M_Sphere".to_owned(), 960)]
    );
    assert_ne!(two.parts[0].gltf.base_colour, two.parts[1].gltf.base_colour);

    for model in [&cube, &stairs, &two] {
        assert!(model.warnings.is_empty(), "{:?}", model.warnings);
    }
}

#[test]
fn the_layered_wall_is_painted_for_its_layers() {
    let project = Project::new("layered_wall");
    let mut importer = Importer::new(ContentFolders {
        content: sample_content(),
        imported: project.folders().imported,
    });
    // A wall of 4 m by 3 m and 20 cm, with a window, cut in squares of
    // 10 cm for its paint; its four collision boxes are not drawn.
    let wall = sample(&mut importer, "samples/SM_Wall_Layers");
    assert_eq!(wall.parts.len(), 1);
    let part = &wall.parts[0];
    assert_eq!(part.material, "M_Wall_Layers");
    assert!(part.has_colours);
    assert!(wall.warnings.is_empty(), "{:?}", wall.warnings);
    let (low, high) = extent(&wall);
    assert!(
        (high - low).abs_diff_eq(Vec3::new(4.0, 0.2, 3.0), TOLERANCE),
        "{low} {high}"
    );
}

#[test]
fn the_textures_of_the_layered_wall_are_those_the_samples_generate() {
    // They are written by `cargo run -p coriolis_import --example
    // layer_textures`: a change of the generated materials must write
    // them again.
    for (name, image) in layered_wall_textures() {
        let committed = decode_png(&fs::read(sample_content().join(&name)).unwrap()).unwrap();
        assert!(committed == image, "{name} differs from what is generated");
    }
}

#[test]
fn the_import_program_imports_the_sample_content_then_finds_nothing_to_do() {
    let project = Project::new("program");
    project.copy_shipped_content();
    let sources = list_model_sources(&project.folders().content).files;
    assert!(!sources.is_empty());
    let run = || {
        let output = Command::new(env!("CARGO_BIN_EXE_coriolis_import"))
            .current_dir(project.root())
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        (output.status.success(), text)
    };
    let count = sources.len();
    let (succeeded, text) = run();
    assert!(succeeded, "{text}");
    assert!(
        text.contains(&format!("{count} imported, 0 up to date, 0 failed")),
        "{text}"
    );
    let (succeeded, text) = run();
    assert!(succeeded, "{text}");
    assert!(
        text.contains(&format!("0 imported, {count} up to date, 0 failed")),
        "{text}"
    );

    // A model that cannot be imported makes the program fail, and say why.
    project.write("broken.glb", b"not a model");
    let (succeeded, text) = run();
    assert!(!succeeded, "{text}");
    assert!(text.contains("broken.glb: "), "{text}");
}
