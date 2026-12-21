//! The cache of imported models: reused while nothing changed, made again
//! otherwise, and never trusted when damaged.

use std::fs;

use coriolis_core::content::{CacheKind, cache_file_bytes, read_cache_file};
use coriolis_import::{DRAWING_KIND, ImportOutcome, ImportedModel, Importer};

use crate::common::{GltfBuilder, Project, path, png_of, square, two_material_model, wavy_model};

/// Imports with a fresh importer, as a program that just started does.
fn outcome(project: &Project, source: &str) -> ImportOutcome {
    project.importer().import(&path(source)).unwrap().outcome
}

fn drawing_bytes(importer: &Importer, model: &str) -> Vec<u8> {
    fs::read(importer.drawing_file(&path(model))).unwrap()
}

#[test]
fn importing_twice_gives_the_same_bytes() {
    let project = Project::new("same_bytes");
    project.write("crate.glb", &two_material_model().glb());
    let importer = project.importer();
    assert_eq!(outcome(&project, "crate.glb"), ImportOutcome::Imported);
    let first = drawing_bytes(&importer, "crate");
    fs::remove_dir_all(project.folders().imported).unwrap();
    assert_eq!(outcome(&project, "crate.glb"), ImportOutcome::Imported);
    assert_eq!(drawing_bytes(&importer, "crate"), first);
}

#[test]
fn the_cache_is_reused_while_nothing_changed() {
    let project = Project::new("reused");
    project.write("crate.glb", &two_material_model().glb());
    let mut importer = project.importer();
    let first = importer.import(&path("crate.glb")).unwrap();
    assert_eq!(first.outcome, ImportOutcome::Imported);
    // By the importer that wrote it, and by one that finds it on disk.
    let again = importer.import(&path("crate.glb")).unwrap();
    assert_eq!(again.outcome, ImportOutcome::UpToDate);
    assert_eq!(again.identity, first.identity);
    let found = project.importer().import(&path("crate.glb")).unwrap();
    assert_eq!(
        (found.outcome, found.identity),
        (ImportOutcome::UpToDate, first.identity)
    );
}

#[test]
fn a_changed_source_is_imported_again() {
    let project = Project::new("changed_source");
    let mut gltf = two_material_model();
    project.write("crate.glb", &gltf.glb());
    let mut importer = project.importer();
    let first = importer.import(&path("crate.glb")).unwrap();

    let extra = [square(&mut gltf, None)];
    let mesh = gltf.mesh("Extra", &extra);
    gltf.node("Extra", mesh, "");
    project.write("crate.glb", &gltf.glb());
    // Noticed by the importer that is running and by one that starts.
    assert_eq!(outcome(&project, "crate.glb"), ImportOutcome::Imported);
    let again = importer.import(&path("crate.glb")).unwrap();
    assert_ne!(again.identity, first.identity);
    assert_eq!(importer.load(&path("crate")).unwrap().triangle_count(), 5);
}

#[test]
fn a_changed_buffer_or_texture_is_imported_again() {
    let project = Project::new("changed_buffer");
    let mut gltf = GltfBuilder::default();
    let texture = gltf.texture_file("paint.png");
    let material = gltf.material("paint", [1.0; 3], Some(texture));
    let primitive = square(&mut gltf, Some(material));
    let mesh = gltf.mesh("Mesh", &[primitive]);
    gltf.node("Object", mesh, "");
    project.write_separate("kit/wall", &gltf);
    project.write("kit/paint.png", &png_of(2, 2, [255, 0, 0, 255]));
    assert_eq!(outcome(&project, "kit/wall.gltf"), ImportOutcome::Imported);
    assert_eq!(outcome(&project, "kit/wall.gltf"), ImportOutcome::UpToDate);

    // Retouching the texture is enough: nothing is exported again.
    project.write("kit/paint.png", &png_of(2, 2, [0, 255, 0, 255]));
    assert_eq!(outcome(&project, "kit/wall.gltf"), ImportOutcome::Imported);
    assert_eq!(outcome(&project, "kit/wall.gltf"), ImportOutcome::UpToDate);

    let mut moved = gltf.bin.clone();
    moved[0] ^= 0x01;
    project.write("kit/wall.bin", &moved);
    assert_eq!(outcome(&project, "kit/wall.gltf"), ImportOutcome::Imported);
}

#[test]
fn a_texture_that_appears_is_imported() {
    let project = Project::new("texture_appears");
    let mut gltf = GltfBuilder::default();
    let texture = gltf.texture_file("paint.png");
    let material = gltf.material("paint", [1.0; 3], Some(texture));
    let primitive = square(&mut gltf, Some(material));
    let mesh = gltf.mesh("Mesh", &[primitive]);
    gltf.node("Object", mesh, "");
    project.write_separate("wall", &gltf);
    let mut importer = project.importer();
    let without = importer.import(&path("wall.gltf")).unwrap();
    assert_eq!(without.warnings.len(), 1, "{:?}", without.warnings);
    assert!(without.warnings[0].contains("paint.png"));
    assert_eq!(
        importer.import(&path("wall.gltf")).unwrap().outcome,
        ImportOutcome::UpToDate
    );

    project.write("paint.png", &png_of(2, 2, [255, 0, 0, 255]));
    let with = importer.import(&path("wall.gltf")).unwrap();
    assert_eq!(with.outcome, ImportOutcome::Imported);
    assert!(with.warnings.is_empty());
}

#[test]
fn a_cache_of_another_format_version_is_made_again() {
    let project = Project::new("other_version");
    project.write("crate.glb", &two_material_model().glb());
    let importer = project.importer();
    assert_eq!(outcome(&project, "crate.glb"), ImportOutcome::Imported);
    let current = drawing_bytes(&importer, "crate");
    let cached = read_cache_file(&current, DRAWING_KIND).unwrap();
    let older = CacheKind {
        version: DRAWING_KIND.version + 1,
        ..DRAWING_KIND
    };
    fs::write(
        importer.drawing_file(&path("crate")),
        cache_file_bytes(older, &cached.dependencies, cached.body),
    )
    .unwrap();
    assert_eq!(outcome(&project, "crate.glb"), ImportOutcome::Imported);
    assert_eq!(drawing_bytes(&importer, "crate"), current);
}

#[test]
fn a_damaged_cache_is_made_again_not_trusted() {
    let project = Project::new("damaged_cache");
    project.write("crate.glb", &two_material_model().glb());
    let importer = project.importer();
    assert_eq!(outcome(&project, "crate.glb"), ImportOutcome::Imported);
    let whole = drawing_bytes(&importer, "crate");
    let file = importer.drawing_file(&path("crate"));

    let mut altered = whole.clone();
    let last = altered.len() - 1;
    altered[last] ^= 0x10;
    for damaged in [&whole[..whole.len() / 2], &altered[..], &[][..]] {
        fs::write(&file, damaged).unwrap();
        assert!(importer.load(&path("crate")).is_err());
        assert_eq!(outcome(&project, "crate.glb"), ImportOutcome::Imported);
        assert_eq!(drawing_bytes(&importer, "crate"), whole);
    }
}

#[test]
fn a_failed_import_keeps_what_the_cache_held() {
    let project = Project::new("keeps");
    let glb = two_material_model().glb();
    project.write("crate.glb", &glb);
    let mut importer = project.importer();
    importer.import(&path("crate.glb")).unwrap();
    let whole = drawing_bytes(&importer, "crate");

    // Half an export, as when a file is seen while it is being written.
    project.write("crate.glb", &glb[..glb.len() / 2]);
    assert!(importer.import(&path("crate.glb")).is_err());
    assert_eq!(drawing_bytes(&importer, "crate"), whole);
    assert_eq!(importer.load(&path("crate")).unwrap().triangle_count(), 3);

    project.write("crate.glb", &glb);
    assert_eq!(
        importer.import(&path("crate.glb")).unwrap().outcome,
        ImportOutcome::UpToDate
    );
}

#[test]
fn a_whole_content_folder_is_imported_and_reported() {
    let project = Project::new("whole_folder");
    let gltf = two_material_model();
    project.write("kit/crate.glb", &gltf.glb());
    project.write_separate("kit/deep/barrel", &gltf);
    project.write("kit/broken.glb", b"not a model");
    // One model in both variants: nobody can tell which one is meant.
    project.write("twice.glb", &gltf.glb());
    project.write_separate("twice", &gltf);
    project.write("kit/notes.txt", b"not a model either");

    let mut importer = project.importer();
    let report = importer.import_all();
    let names: Vec<&str> = report
        .models
        .iter()
        .map(|(model, _)| model.as_str())
        .collect();
    assert_eq!(
        names,
        ["kit/broken", "kit/crate", "kit/deep/barrel", "twice"]
    );
    assert_eq!(
        (
            report.imported_count(),
            report.up_to_date_count(),
            report.failure_count()
        ),
        (2, 0, 2)
    );
    let failure = |place: usize| report.models[place].1.as_ref().unwrap_err().to_string();
    assert!(failure(0).starts_with("kit/broken.glb: "), "{}", failure(0));
    assert!(
        failure(3).contains("both as .glb and as .gltf"),
        "{}",
        failure(3)
    );

    let again = importer.import_all();
    assert_eq!(
        (
            again.imported_count(),
            again.up_to_date_count(),
            again.failure_count()
        ),
        (0, 2, 2)
    );
}

#[test]
fn the_levels_of_detail_are_read_back_from_the_cache_as_they_were_made() {
    let project = Project::new("levels_read_back");
    project.write("ground.glb", &wavy_model().glb());
    let model = project.import("ground.glb");
    assert!(model.level_count() > 2, "{}", model.level_count());
    let part = &model.parts[0].mesh;
    assert_eq!(part.levels().len(), model.level_count());
    assert!(part.stored_triangle_count() < 2 * model.triangle_count());
    assert_eq!(ImportedModel::from_bytes(&model.to_bytes()), Ok(model));
}

#[test]
fn only_the_settings_import_reads_import_a_model_again() {
    let project = Project::new("settings_import");
    project.write("ground.glb", &wavy_model().glb());
    assert_eq!(outcome(&project, "ground.glb"), ImportOutcome::Imported);
    // The triangles of the second level.
    let second =
        |project: &Project| project.import("ground.glb").parts[0].mesh.levels()[1].triangle_count();
    let halving = second(&project);

    // Read when the model is drawn: nothing to import.
    project.write("ground.ron", b"(detail: 2.0, lod_count: Some(1))");
    assert_eq!(outcome(&project, "ground.glb"), ImportOutcome::UpToDate);
    // Its lights too.
    project.write(
        "ground.ron",
        br#"(detail: 2.0, lod_count: Some(1), lights: [
            (name: Some("bulb"), shape: Point, position: (0, 0, 2), lumens: 800.0),
        ])"#,
    );
    assert_eq!(outcome(&project, "ground.glb"), ImportOutcome::UpToDate);
    project.write(
        "ground.ron",
        br#"(detail: 2.0, lod_count: Some(1), lights: [
            (name: Some("bulb"), shape: Point, position: (0, 0, 3), lumens: 1600.0,
                switch: Some("street_lamps"), glow: Some("M_Bulb")),
        ])"#,
    );
    assert_eq!(outcome(&project, "ground.glb"), ImportOutcome::UpToDate);

    // How the levels are made: imported again.
    project.write("ground.ron", b"(detail: 2.0, reduction: 0.8)");
    assert_eq!(outcome(&project, "ground.glb"), ImportOutcome::Imported);
    assert!(second(&project) > halving);
    project.write("ground.ron", b"(reduction: 0.8, keep_seams: false)");
    assert_eq!(outcome(&project, "ground.glb"), ImportOutcome::Imported);
    project.write(
        "ground.ron",
        b"(reduction: 0.8, keep_seams: false, lod_count: Some(2))",
    );
    assert_eq!(outcome(&project, "ground.glb"), ImportOutcome::UpToDate);

    // A setting out of range is refused with its name, and the cache kept.
    project.write("ground.ron", b"(reduction: 1.5)");
    let refused = project.importer().import(&path("ground.glb")).unwrap_err();
    assert!(refused.to_string().contains("reduction"), "{refused}");
}
