//! The content folder against the real file system: finding files with
//! their exact case, listing them, reading a map and telling when a file
//! changed.

#![expect(
    clippy::unwrap_used,
    reason = "a helper that cannot prepare its test should fail it"
)]

use std::fs;
use std::path::PathBuf;

use coriolis_core::content::{
    ContentPath, DEFAULT_LATITUDE, Dependency, DependencyReading, FileFingerprints, LightShape,
    LocateError, MapEntry, MapSettings, MaterialFiles, find_model_source, list_files, list_maps,
    list_model_sources, read_map, read_map_settings, scenery_fingerprint,
};
use coriolis_core::data::DataError;
use coriolis_core::fingerprint::Fingerprint;

/// A content folder of its own for each test, in Cargo's directory for
/// test files, holding `files`.
fn content_for(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let content = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("content")
        .join(test);
    if content.exists() {
        fs::remove_dir_all(&content).unwrap();
    }
    fs::create_dir_all(&content).unwrap();
    for (file, text) in files {
        let path = path(file).under(&content);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    content
}

fn path(text: &str) -> ContentPath {
    ContentPath::new(text).unwrap()
}

#[test]
fn the_maps_are_the_folders_under_maps() {
    let content = content_for(
        "list_maps",
        &[
            ("maps/yard/crate.ron", "()"),
            ("maps/alley/lamp.ron", "()"),
            ("maps/notes.txt", "not a map"),
        ],
    );
    assert_eq!(list_maps(&content), ["alley", "yard"]);
    assert!(list_maps(&content.join("nowhere")).is_empty());
}

#[test]
fn the_settings_of_a_map_are_the_file_beside_its_folder() {
    let content = content_for(
        "map_settings",
        &[
            ("maps/yard/crate.ron", "()"),
            ("maps/yard.ron", "(latitude: -33.9, north: 30.0)"),
            ("maps/south_pole.ron", "(latitude: -91.0, north: 0.0)"),
            ("maps/spun.ron", "(latitude: 10.0, north: 400.0)"),
            (
                "maps/extra.ron",
                "(latitude: 10.0, north: 0.0, altitude: 5.0)",
            ),
        ],
    );
    assert_eq!(
        read_map_settings(&content, "yard"),
        Ok(MapSettings {
            latitude: -33.9,
            north: 30.0
        })
    );
    let missing = read_map_settings(&content, "alley").unwrap();
    assert_eq!(missing, MapSettings::default());
    assert!((missing.latitude - DEFAULT_LATITUDE).abs() < f64::EPSILON);
    let refused = |name| match read_map_settings(&content, name) {
        Err(DataError::OutOfRange { field, .. }) => Some(field),
        _ => None,
    };
    assert_eq!(refused("south_pole"), Some("latitude"));
    assert_eq!(refused("spun"), Some("north"));
    assert!(matches!(
        read_map_settings(&content, "extra"),
        Err(DataError::Syntax { .. })
    ));
    // The settings file is not a map, nor read as a placed object.
    assert_eq!(list_maps(&content), ["yard"]);
    assert_eq!(read_map(&content, "yard").files.len(), 1);
}

#[test]
fn a_file_is_found_only_with_its_exact_case() {
    let content = content_for("exact_case", &[("Samples/crate.glb", "model")]);
    let found = path("Samples/crate.glb").locate(&content).unwrap();
    assert_eq!(fs::read_to_string(found).unwrap(), "model");
    assert_eq!(
        path("Samples/barrel.glb").locate(&content),
        Err(LocateError::Missing)
    );
    assert_eq!(
        path("Props/crate.glb").locate(&content),
        Err(LocateError::Missing)
    );
    // Windows would open both of these; Linux would not. Neither is used.
    assert_eq!(
        path("Samples/Crate.glb").locate(&content),
        Err(LocateError::CaseDiffers {
            written: "Crate.glb".to_owned(),
            found: "crate.glb".to_owned(),
        })
    );
    assert!(matches!(
        path("samples/crate.glb").locate(&content),
        Err(LocateError::CaseDiffers { .. })
    ));
}

#[test]
fn the_source_of_a_model_is_its_file_in_either_variant() {
    let content = content_for(
        "model_source",
        &[
            ("kit/crate.glb", ""),
            ("kit/wall.gltf", ""),
            ("kit/both.glb", ""),
            ("kit/both.gltf", ""),
        ],
    );
    assert_eq!(
        find_model_source(&content, &path("kit/crate")),
        Ok(path("kit/crate.glb"))
    );
    assert_eq!(
        find_model_source(&content, &path("kit/wall")),
        Ok(path("kit/wall.gltf"))
    );
    assert_eq!(
        find_model_source(&content, &path("kit/both")),
        Err(LocateError::TwoSources)
    );
    assert_eq!(
        find_model_source(&content, &path("kit/none")),
        Err(LocateError::Missing)
    );
    assert!(matches!(
        find_model_source(&content, &path("kit/Crate")),
        Err(LocateError::CaseDiffers { .. })
    ));
}

#[test]
fn files_are_listed_however_deep_in_the_order_of_their_paths() {
    let content = content_for(
        "listing",
        &[
            ("props/crate.glb", ""),
            ("props/kit/wall.gltf", ""),
            ("props/kit/wall.bin", ""),
            ("a.glb", ""),
            ("maps/test_ground/crate.ron", ""),
        ],
    );
    let models = list_model_sources(&content);
    assert_eq!(
        models.files,
        [
            path("a.glb"),
            path("props/crate.glb"),
            path("props/kit/wall.gltf")
        ]
    );
    assert!(models.problems.is_empty());
    let under = list_files(&content, Some(&path("props/kit")), &["bin"]);
    assert_eq!(under.files, [path("props/kit/wall.bin")]);
    // A folder that does not exist holds nothing, and that is no problem.
    let absent = list_files(&content, Some(&path("nowhere")), &["glb"]);
    assert!(absent.files.is_empty() && absent.problems.is_empty());
}

#[test]
fn a_map_is_a_folder_with_one_file_per_placed_object() {
    let content = content_for(
        "map",
        &[
            (
                "maps/test_ground/crate.ron",
                r#"(model: "samples/crate", position: (1.0, 2.0, 0.0))"#,
            ),
            (
                "maps/test_ground/yard/stairs.ron",
                r#"(model: "samples/stairs", position: (0, 0, 0), rotation: (0, 0, 90), scale: (2, 2, 2))"#,
            ),
            ("maps/test_ground/broken.ron", r#"(model: "samples/crate")"#),
            ("maps/test_ground/notes.txt", "not a placed object"),
            (
                "maps/district/lamp.ron",
                r#"(model: "samples/lamp", position: (0, 0, 0))"#,
            ),
        ],
    );
    let map = read_map(&content, "test_ground");
    assert!(map.problems.is_empty());
    let files: Vec<&str> = map.files.iter().map(|file| file.file.as_str()).collect();
    assert_eq!(
        files,
        [
            "maps/test_ground/broken.ron",
            "maps/test_ground/crate.ron",
            "maps/test_ground/yard/stairs.ron"
        ]
    );
    let object = |index: usize| match &map.files[index].entry {
        Ok(MapEntry::Object(object)) => object.clone(),
        other => panic!("{other:?}"),
    };
    assert!(matches!(map.files[0].entry, Err(DataError::Syntax { .. })));
    assert_eq!(object(1).model, "samples/crate");
    assert_eq!(object(2).scale, (2.0, 2.0, 2.0));

    // A scene without a folder has no placed object.
    assert!(read_map(&content, "nowhere").files.is_empty());
    assert_eq!(read_map(&content, "../outside").problems.len(), 1);
}

#[test]
fn a_map_reads_its_lights_and_its_objects_together() {
    let content = content_for(
        "map_lights",
        &[
            (
                "maps/yard/crate.ron",
                r#"(model: "samples/crate", position: (1.0, 2.0, 0.0))"#,
            ),
            (
                "maps/yard/lamp.ron",
                "// A lamp over the door.\n(\n    light: (\n        shape: Spot(inner_angle: 20.0, outer_angle: 40.0),\n        position: (0.0, 0.0, 3.0),\n        lumens: 1500.0,\n    ),\n)",
            ),
            (
                "maps/yard/bulb.ron",
                "/* A bulb. */ (light: (shape: Point, position: (2, 0, 2.5), lumens: -1.0))",
            ),
            (
                "maps/yard/glowing.ron",
                r#"(light: (shape: Point, position: (0, 0, 1), lumens: 10.0, glow: Some("M_Lamp")))"#,
            ),
        ],
    );
    let map = read_map(&content, "yard");
    assert!(map.problems.is_empty());
    let files: Vec<&str> = map.files.iter().map(|file| file.file.as_str()).collect();
    assert_eq!(
        files,
        [
            "maps/yard/bulb.ron",
            "maps/yard/crate.ron",
            "maps/yard/glowing.ron",
            "maps/yard/lamp.ron"
        ]
    );
    assert!(matches!(
        &map.files[0].entry,
        Err(DataError::OutOfRange {
            field: "light.lumens",
            ..
        })
    ));
    assert!(matches!(&map.files[1].entry, Ok(MapEntry::Object(_))));
    let lights: Vec<bool> = map.files.iter().map(|file| file.places_light).collect();
    assert_eq!(lights, [true, false, true, true]);
    // A light of a map has no model whose material could glow with it.
    assert!(matches!(
        &map.files[2].entry,
        Err(DataError::OutOfRange {
            field: "light.glow",
            ..
        })
    ));
    let Ok(MapEntry::Light(lamp)) = &map.files[3].entry else {
        panic!("{:?}", map.files[3].entry);
    };
    assert!((lamp.lumens - 1500.0).abs() < f32::EPSILON);
    assert_eq!(
        lamp.shape,
        LightShape::Spot {
            inner_angle: 20.0,
            outer_angle: 40.0
        }
    );
}

#[test]
fn a_fingerprint_follows_the_content_of_its_file() {
    let content = content_for("fingerprints", &[("crate.glb", "first")]);
    let file = path("crate.glb");
    let settings = path("crate.ron");
    let mut fingerprints = FileFingerprints::default();
    let first = fingerprints.of_content(&content, &file).unwrap();
    assert_eq!(first, Some(Fingerprint::of(b"first")));
    assert_eq!(fingerprints.of_content(&content, &settings), Ok(None));
    let dependencies = [
        Dependency {
            file: file.clone(),
            reading: DependencyReading::Whole,
            fingerprint: first,
        },
        Dependency {
            file: settings.clone(),
            reading: DependencyReading::Whole,
            fingerprint: None,
        },
    ];
    assert!(fingerprints.are_current(&content, &dependencies));

    // Another content of another length: noticed whatever the date says.
    fs::write(file.under(&content), "second version").unwrap();
    assert!(!fingerprints.are_current(&content, &dependencies));
    fs::write(file.under(&content), "first").unwrap();
    assert!(fingerprints.are_current(&content, &dependencies));
    // An optional file that appears is a change too.
    fs::write(settings.under(&content), "()").unwrap();
    assert!(!fingerprints.are_current(&content, &dependencies));

    // A settings file counts by what import reads in it.
    let read_by_import = |fingerprints: &mut FileFingerprints| {
        let fingerprint = fingerprints
            .of_content_read(&content, &settings, DependencyReading::ImportSettings)
            .unwrap();
        [
            dependencies[0].clone(),
            Dependency {
                fingerprint,
                reading: DependencyReading::ImportSettings,
                ..dependencies[1].clone()
            },
        ]
    };
    let imported = read_by_import(&mut fingerprints);
    assert!(fingerprints.are_current(&content, &imported));
    // No settings file is the default settings.
    fs::remove_file(settings.under(&content)).unwrap();
    assert!(fingerprints.are_current(&content, &imported));
    fs::write(
        settings.under(&content),
        "(detail: 2.0, lod_count: Some(2))",
    )
    .unwrap();
    assert!(fingerprints.are_current(&content, &imported));
    fs::write(settings.under(&content), "(reduction: 0.7)").unwrap();
    assert!(!fingerprints.are_current(&content, &imported));
    fs::remove_file(settings.under(&content)).unwrap();
    fs::remove_file(file.under(&content)).unwrap();
    assert!(!fingerprints.are_current(&content, &dependencies));
}

/// A material file that sets every field, with `{surface}` and
/// `{drawing}` to fill in.
const MATERIAL: &str = r#"(
    surface: "{surface}",
    sheet_thickness_cm: 2.0,
    mode: Cutout,
    base_colour: (texture: "textures/T_Crate_BaseColor.png", uv: 1, colour: (1.0, 1.0, 1.0)),
    normal: (texture: "textures/T_Crate_Normal.png", flip_green: true),
    orm: (texture: "textures/T_Crate_ORM.png", occlusion: 1.0, roughness: 0.8, metal: 0.0),
    {drawing}
    cutout_threshold: 0.5,
    two_sided: true,
)"#;

#[test]
fn what_a_material_draws_leaves_the_scenery_shared_with_the_server_unchanged() {
    // The server reads material files as every program does, for their
    // surface type and thickness alone.
    let scenery = |test: &str, surface: &str, drawing: &str| {
        let text = MATERIAL
            .replace("{surface}", surface)
            .replace("{drawing}", drawing);
        let content = content_for(test, &[("materials/M_Crate.ron", &text)]);
        let files = MaterialFiles::read(&content, ["M_Crate"]);
        let (_, read) = &files.materials[0];
        assert!(matches!(read, Ok(Some(_))), "{read:?}");
        scenery_fingerprint(&[], &files)
    };
    let wood = scenery(
        "material_drawn",
        "wood",
        r#"emissive: (texture: "textures/T_Crate_Emissive.png", colour: (1.0, 0.2, 0.1), nits: 800.0), tiling: (2.0, 2.0),"#,
    );
    let drawn_otherwise = scenery("material_drawn_otherwise", "wood", "tiling: (4.0, 1.0),");
    assert_eq!(wood, drawn_otherwise);
    assert_ne!(
        wood,
        scenery("material_of_metal", "metal", "tiling: (2.0, 2.0),")
    );
}
