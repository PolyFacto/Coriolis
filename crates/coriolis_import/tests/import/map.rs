//! Reading a map again and again while its content changes.

use std::fs;

use coriolis_core::content::{
    DEFAULT_LAYER_SHARPNESS, Disappearance, MaterialFiles, load_map_collisions, scenery_fingerprint,
};
use coriolis_core::math::Vec3;
use coriolis_core::texture::TextureRole;
use coriolis_import::{DrawnMaterial, MapReader, MapUpdate, MaterialDrawing, TexturePace};

use crate::common::{GltfBuilder, Project, path, png_of, square, two_material_model};

/// Slack on positions, in metres, for the rounding of 32-bit floats.
const TOLERANCE: f32 = 1e-5;

fn reader(project: &Project) -> MapReader {
    MapReader::new(project.folders(), "yard", TexturePace::FastThenHigh)
}

/// Where each placed model has its origin, with its name.
fn origins(update: &MapUpdate) -> Vec<(&str, Vec3)> {
    update
        .placed
        .iter()
        .map(|placed| {
            (
                placed.model.as_str(),
                placed.world_from_local.transform_point3(Vec3::ZERO),
            )
        })
        .collect()
}

fn model_names(update: &MapUpdate) -> Vec<&str> {
    update
        .models
        .iter()
        .map(|(model, _)| model.as_str())
        .collect()
}

/// A square wearing the texture file `paint.png` beside it.
fn painted() -> GltfBuilder {
    let mut gltf = GltfBuilder::default();
    let texture = gltf.texture_file("paint.png");
    let material = gltf.material("paint", [1.0; 3], Some(texture));
    let primitive = square(&mut gltf, Some(material));
    let mesh = gltf.mesh("Mesh", &[primitive]);
    gltf.node("Object", mesh, "");
    gltf
}

#[test]
fn a_map_hands_over_each_model_and_texture_once() {
    let project = Project::new("map_once");
    project.write("props/crate.glb", &two_material_model().glb());
    project.write_separate("props/wall", &painted());
    project.write_separate("props/fence", &painted());
    project.write("props/paint.png", &png_of(2, 2, [255, 0, 0, 255]));
    project.write("props/unused.glb", &two_material_model().glb());
    project.write(
        "maps/yard/a.ron",
        r#"(model: "props/crate", position: (1, 0, 0))"#.as_bytes(),
    );
    project.write(
        "maps/yard/b.ron",
        r#"(model: "props/crate", position: (2, 0, 0))"#.as_bytes(),
    );
    project.write(
        "maps/yard/deep/c.ron",
        r#"(model: "props/wall", position: (3, 0, 0))"#.as_bytes(),
    );
    project.write(
        "maps/yard/deep/d.ron",
        r#"(model: "props/fence", position: (4, 0, 0))"#.as_bytes(),
    );
    project.write(
        "maps/elsewhere/e.ron",
        r#"(model: "props/unused", position: (9, 0, 0))"#.as_bytes(),
    );

    let mut reader = reader(&project);
    let first = reader.read();
    assert!(first.problems.is_empty(), "{:?}", first.problems);
    let mut names = model_names(&first);
    names.sort_unstable();
    // Placed twice, handed over once; what only another map places is not.
    assert_eq!(names, ["props/crate", "props/fence", "props/wall"]);
    // The two models wear the same file: one texture.
    assert_eq!(first.textures.len(), 1);
    assert_eq!(first.placed.len(), 4);
    assert_eq!(
        origins(&first)[3],
        ("props/fence", Vec3::new(4.0, 0.0, 0.0))
    );

    // Nothing changed: the same objects, and nothing to hand over again.
    let second = reader.read();
    assert!(second.models.is_empty() && second.textures.is_empty());
    assert_eq!(second.placed, first.placed);
}

#[test]
fn a_bad_placed_object_file_keeps_the_previous_placement() {
    let project = Project::new("map_keeps_placement");
    project.write("crate.glb", &two_material_model().glb());
    project.write(
        "maps/yard/crate.ron",
        r#"(model: "crate", position: (1, 2, 3))"#.as_bytes(),
    );
    let mut reader = reader(&project);
    assert_eq!(
        origins(&reader.read()),
        [("crate", Vec3::new(1.0, 2.0, 3.0))]
    );

    for broken in [
        r#"(model: "crate", position: (1, 2"#,
        r#"(model: "crate", position: (5, 5, 5), scale: (0, 1, 1))"#,
        r#"(model: "crate", position: (5, inf, 5))"#,
    ] {
        project.write("maps/yard/crate.ron", broken.as_bytes());
        let update = reader.read();
        assert_eq!(
            origins(&update),
            [("crate", Vec3::new(1.0, 2.0, 3.0))],
            "{broken}"
        );
        assert_eq!(update.problems.len(), 1, "{:?}", update.problems);
        assert_eq!(update.problems[0].file, "maps/yard/crate.ron");
        assert!(update.problems[0].reason.contains("stays where it was"));
    }

    project.write(
        "maps/yard/crate.ron",
        r#"(model: "crate", position: (5, 5, 5), rotation: (0, 0, 90), scale: (2, 1, 1))"#
            .as_bytes(),
    );
    let moved = reader.read();
    assert!(moved.problems.is_empty());
    let corner = moved.placed[0].world_from_local.transform_point3(Vec3::X);
    assert!(
        corner.abs_diff_eq(Vec3::new(5.0, 7.0, 5.0), TOLERANCE),
        "{corner}"
    );

    // A file that was never readable places nothing, and says so.
    project.write("maps/yard/other.ron", b"(model: 3)");
    let update = reader.read();
    assert_eq!(update.placed.len(), 1);
    assert!(update.problems[0].reason.contains("it places nothing"));
}

#[test]
fn an_unknown_model_is_reported_with_the_file_that_places_it() {
    let project = Project::new("map_unknown_model");
    project.write("crate.glb", &two_material_model().glb());
    project.write(
        "maps/yard/good.ron",
        r#"(model: "crate", position: (0, 0, 0))"#.as_bytes(),
    );
    project.write(
        "maps/yard/bad.ron",
        r#"(model: "barrel", position: (0, 0, 0))"#.as_bytes(),
    );
    project.write(
        "maps/yard/case.ron",
        r#"(model: "Crate", position: (0, 0, 0))"#.as_bytes(),
    );
    let update = reader(&project).read();
    assert_eq!(origins(&update).len(), 1);
    let files: Vec<&str> = update
        .problems
        .iter()
        .map(|problem| problem.file.as_str())
        .collect();
    assert_eq!(files, ["maps/yard/bad.ron", "maps/yard/case.ron"]);
    assert!(update.problems[0].reason.contains("\"barrel\""));
}

#[test]
fn a_model_exported_again_is_handed_over_again() {
    let project = Project::new("map_reimport");
    let mut gltf = two_material_model();
    project.write("crate.glb", &gltf.glb());
    project.write(
        "maps/yard/crate.ron",
        r#"(model: "crate", position: (0, 0, 0))"#.as_bytes(),
    );
    let mut reader = reader(&project);
    assert_eq!(reader.read().models[0].1.triangle_count(), 3);

    let extra = [square(&mut gltf, None)];
    let mesh = gltf.mesh("Extra", &extra);
    gltf.node("Extra", mesh, "");
    let glb = gltf.glb();
    project.write("crate.glb", &glb);
    let update = reader.read();
    assert_eq!(model_names(&update), ["crate"]);
    assert_eq!(update.models[0].1.triangle_count(), 5);

    // Half an export: the model stays placed as it was, with the reason.
    project.write("crate.glb", &glb[..glb.len() / 2]);
    let broken = reader.read();
    assert!(broken.models.is_empty());
    assert_eq!(broken.placed.len(), 1);
    assert_eq!(broken.problems.len(), 1, "{:?}", broken.problems);
    assert_eq!(broken.problems[0].file, "crate.glb");

    // The export ends: nothing to redo, the cache still holds that version.
    project.write("crate.glb", &glb);
    let whole = reader.read();
    assert!(whole.problems.is_empty() && whole.models.is_empty());
    assert_eq!(whole.placed.len(), 1);

    // Its source deleted, the model stays as it last worked, and the file
    // that places it says what is wrong.
    fs::remove_file(path("crate.glb").under(&project.folders().content)).unwrap();
    let gone = reader.read();
    assert_eq!(gone.placed.len(), 1);
    assert_eq!(gone.problems[0].file, "maps/yard/crate.ron");
}

#[test]
fn a_retouched_texture_reaches_the_models_that_wear_it() {
    let project = Project::new("map_texture");
    project.write_separate("wall", &painted());
    project.write("paint.png", &png_of(2, 2, [255, 0, 0, 255]));
    project.write(
        "maps/yard/wall.ron",
        r#"(model: "wall", position: (0, 0, 0))"#.as_bytes(),
    );
    let mut reader = reader(&project);
    let first = reader.read();
    project.write("paint.png", &png_of(2, 2, [0, 0, 255, 255]));
    let second = reader.read();
    assert_eq!(model_names(&second), ["wall"]);
    assert_eq!(second.textures.len(), 1);
    assert_ne!(second.textures[0].0, first.textures[0].0);
    // Back to the first picture: its texture was let go of, so it comes
    // again.
    project.write("paint.png", &png_of(2, 2, [255, 0, 0, 255]));
    let third = reader.read();
    assert_eq!(third.textures[0].0, first.textures[0].0);
}

#[test]
fn an_object_taken_off_the_map_is_let_go_of() {
    let project = Project::new("map_removed");
    project.write("crate.glb", &two_material_model().glb());
    let placed = path("maps/yard/crate.ron").under(&project.folders().content);
    project.write(
        "maps/yard/crate.ron",
        r#"(model: "crate", position: (0, 0, 0))"#.as_bytes(),
    );
    let mut reader = reader(&project);
    assert_eq!(reader.read().models.len(), 1);
    fs::remove_file(&placed).unwrap();
    let emptied = reader.read();
    assert!(emptied.placed.is_empty() && emptied.problems.is_empty());
    // Placed again, it is handed over again: whoever draws it let go of it.
    project.write(
        "maps/yard/crate.ron",
        r#"(model: "crate", position: (0, 0, 0))"#.as_bytes(),
    );
    assert_eq!(reader.read().models.len(), 1);

    // A map without a folder places nothing and is no problem.
    let update = MapReader::new(project.folders(), "nowhere", TexturePace::FastThenHigh).read();
    assert!(update.placed.is_empty() && update.problems.is_empty());
}

#[test]
fn a_placed_copy_takes_the_level_settings_of_its_model_unless_it_has_its_own() {
    let project = Project::new("map_level_settings");
    project.write("crate.glb", &two_material_model().glb());
    project.write(
        "maps/yard/a.ron",
        r#"(model: "crate", position: (1, 0, 0))"#.as_bytes(),
    );
    project.write(
        "maps/yard/b.ron",
        r#"(model: "crate", position: (2, 0, 0), detail: Some(3.0), lod_count: Some(1))"#
            .as_bytes(),
    );
    let mut reader = reader(&project);
    let settings = |update: &MapUpdate| -> Vec<(f32, Option<u32>)> {
        update
            .placed
            .iter()
            .map(|placed| (placed.detail, placed.lod_count))
            .collect()
    };
    assert_eq!(settings(&reader.read()), [(1.0, None), (3.0, Some(1))]);

    project.write("crate.ron", b"(detail: 2.0, lod_count: Some(4))");
    let update = reader.read();
    assert_eq!(settings(&update), [(2.0, Some(4)), (3.0, Some(1))]);
    // Nothing was imported again for it.
    assert!(update.models.is_empty());

    // A settings file that cannot be read keeps what it gave.
    project.write("crate.ron", b"(detail: -1.0)");
    let update = reader.read();
    assert_eq!(settings(&update), [(2.0, Some(4)), (3.0, Some(1))]);
    assert!(!update.problems.is_empty());
}

#[test]
fn a_placed_copy_takes_the_fade_and_the_disappearance_of_its_model_unless_it_has_its_own() {
    let project = Project::new("map_fade_and_disappearance");
    project.write("crate.glb", &two_material_model().glb());
    project.write(
        "maps/yard/a.ron",
        r#"(model: "crate", position: (1, 0, 0))"#.as_bytes(),
    );
    project.write(
        "maps/yard/b.ron",
        r#"(model: "crate", position: (2, 0, 0), fade: Some(true), disappears: Some(Never))"#
            .as_bytes(),
    );
    let mut reader = reader(&project);
    let settings = |update: &MapUpdate| -> Vec<(bool, Disappearance, Disappearance)> {
        update
            .placed
            .iter()
            .zip(&update.collisions)
            .map(|(placed, collision)| (placed.fade, placed.disappears, collision.disappears))
            .collect()
    };
    let auto = Disappearance::Auto;
    let never = Disappearance::Never;
    let allowed = Disappearance::Allowed;
    let first = reader.read();
    assert_eq!(settings(&first), [(true, auto, auto), (true, never, never)]);

    project.write("crate.ron", b"(fade: false, disappears: Allowed)");
    let update = reader.read();
    assert_eq!(
        settings(&update),
        [(false, allowed, allowed), (true, never, never)]
    );
    // Nothing was imported again for it, but what may be left out of the
    // picture is part of what every program must agree on.
    assert!(update.models.is_empty());
    let no_materials = MaterialFiles::default();
    assert_ne!(
        scenery_fingerprint(&first.collisions, &no_materials),
        scenery_fingerprint(&update.collisions, &no_materials)
    );

    // A server reads the same from the cache and the content.
    let server = load_map_collisions(&project.folders(), "yard").unwrap();
    let read: Vec<Disappearance> = server.iter().map(|placed| placed.disappears).collect();
    assert_eq!(read, [allowed, never]);
}

#[test]
fn a_map_hands_over_its_own_lights_and_those_each_copy_brings() {
    let project = Project::new("map_lights");
    project.write("lamp.glb", &two_material_model().glb());
    project.write(
        "lamp.ron",
        br#"(lights: [
            (name: Some("bulb"), shape: Point, position: (0, 0, 2), lumens: 800.0,
                glow: Some("M_Bulb")),
            (shape: Spot(inner_angle: 10.0, outer_angle: 30.0), position: (0, 0, 4),
                lumens: 5000.0, switch: Some("street_lamps")),
        ])"#,
    );
    project.write(
        "maps/yard/a.ron",
        r#"(model: "lamp", position: (10, 0, 0))"#.as_bytes(),
    );
    project.write(
        "maps/yard/b.ron",
        r#"(model: "lamp", position: (20, 0, 0), scale: (2, 2, 2),
            lights: [(light: Name("bulb"), on: Some(false)), (light: Index(1), lumens: Some(100.0))])"#
            .as_bytes(),
    );
    project.write(
        "maps/yard/porch.ron",
        b"(light: (shape: Point, position: (1, 2, 3), lumens: 400.0, colour: Temperature(2700.0)))",
    );
    let mut reader = reader(&project);
    let update = reader.read();
    assert!(update.problems.is_empty(), "{:?}", update.problems);
    assert_eq!(update.lights.len(), 1);
    assert!(
        update.lights[0]
            .position
            .abs_diff_eq(Vec3::new(1.0, 2.0, 3.0), TOLERANCE)
    );
    let no_materials = MaterialFiles::default();
    let scenery = scenery_fingerprint(&update.collisions, &no_materials);
    let [a, b] = [&update.placed[0], &update.placed[1]];
    assert_eq!((a.lights.len(), b.lights.len()), (2, 2));
    assert!(a.lights[0].settings.on && !b.lights[0].settings.on);
    assert_eq!(a.lights[0].settings.glow.as_deref(), Some("M_Bulb"));
    assert!((b.lights[1].settings.lumens - 100.0).abs() < f32::EPSILON);
    assert!(
        b.lights[1]
            .position
            .abs_diff_eq(Vec3::new(20.0, 0.0, 8.0), TOLERANCE)
    );
    // The lights are read when the map is: nothing was imported for them.
    project.write(
        "lamp.ron",
        br#"(lights: [(name: Some("bulb"), shape: Point, position: (0, 0, 2), lumens: 900.0)])"#,
    );
    let update = reader.read();
    assert!(update.models.is_empty());
    // Lights change nothing of what is collided against.
    assert_eq!(
        scenery_fingerprint(&update.collisions, &no_materials),
        scenery
    );
    // The second copy overrides a light the model no longer has: it says
    // so, and brings no light; the first brings the one left.
    assert_eq!(update.placed[0].lights.len(), 1);
    assert!(update.placed[1].lights.is_empty());
    assert_eq!(update.problems.len(), 1);
    assert_eq!(update.problems[0].file, "maps/yard/b.ron");
    assert!(
        update.problems[0].reason.contains("lights[1].light"),
        "{}",
        update.problems[0].reason
    );
    // A light file that breaks keeps the light as it was, and says so.
    project.write("maps/yard/porch.ron", b"(light: (shape: Point))");
    let update = reader.read();
    assert_eq!(update.lights.len(), 1);
    assert!(
        update
            .problems
            .iter()
            .any(|problem| problem.file == "maps/yard/porch.ron"),
        "{:?}",
        update.problems
    );
    // The server collides against the model alone.
    let server = load_map_collisions(&project.folders(), "yard").unwrap();
    assert_eq!(server.len(), 2);
}

/// How the material of that name is drawn in an update.
fn drawing<'a>(update: &'a MapUpdate, name: &str) -> &'a MaterialDrawing {
    &update
        .materials
        .iter()
        .find(|(known, _)| known == name)
        .unwrap()
        .1
}

/// The material of that name in an update, which is not layered.
fn material<'a>(update: &'a MapUpdate, name: &str) -> &'a DrawnMaterial {
    match drawing(update, name) {
        MaterialDrawing::Standard(material) => material,
        MaterialDrawing::Layered(_) => panic!("{name} is layered"),
    }
}

#[test]
fn a_material_file_names_textures_and_saving_it_or_them_shows_at_once() {
    let project = Project::new("map_material_file");
    project.write("crate.glb", &two_material_model().glb());
    project.write(
        "maps/yard/crate.ron",
        r#"(model: "crate", position: (0, 0, 0))"#.as_bytes(),
    );
    project.write("textures/wood.png", &png_of(2, 2, [200, 150, 100, 255]));
    project.write("textures/wood_orm.png", &png_of(2, 2, [255, 200, 0, 255]));
    project.write(
        "materials/wood.ron",
        br#"(surface: "wood", base_colour: (texture: "textures/wood.png"),
            orm: (texture: "textures/wood_orm.png"), tiling: (2.0, 2.0))"#,
    );
    let mut reader = reader(&project);
    let first = reader.read();
    assert!(first.problems.is_empty(), "{:?}", first.problems);
    let wood = material(&first, "wood");
    let base = wood.base_colour_map.unwrap().texture.unwrap();
    assert_eq!(base.role, TextureRole::BaseColour);
    assert_eq!(wood.occlusion_map, wood.roughness_metal_map);
    let mut roles: Vec<TextureRole> = first.textures.iter().map(|(key, _)| key.role).collect();
    roles.sort_by_key(|role| TextureRole::ALL.iter().position(|known| known == role));
    assert_eq!(roles, [TextureRole::BaseColour, TextureRole::Data]);
    // Every texture comes with all its smaller versions.
    assert!(
        first
            .textures
            .iter()
            .all(|(_, texture)| texture.levels().len() == 2)
    );
    // The other material has no file: it is the glTF's.
    assert!(material(&first, "metal").base_colour_map.is_none());

    // A texture painted again is handed over again; the old one goes.
    project.write("textures/wood.png", &png_of(4, 4, [90, 60, 30, 255]));
    let repainted = reader.read();
    assert_eq!(repainted.textures.len(), 1);
    let new_base = material(&repainted, "wood")
        .base_colour_map
        .unwrap()
        .texture
        .unwrap();
    assert_ne!(new_base, base);
    assert!(repainted.models.is_empty());

    // A file that names no texture any more leaves the glTF's material.
    project.write("materials/wood.ron", br#"(surface: "wood")"#);
    let plain = reader.read();
    assert!(plain.textures.is_empty());
    assert!(material(&plain, "wood").base_colour_map.is_none());
    // And naming the texture again hands it over again.
    project.write(
        "materials/wood.ron",
        br#"(surface: "wood", base_colour: (texture: "textures/wood.png"))"#,
    );
    assert_eq!(reader.read().textures.len(), 1);
}

#[test]
fn two_models_that_export_one_material_differently_are_named() {
    let project = Project::new("map_material_conflict");
    let coloured = |colour: [f32; 3]| {
        let mut gltf = GltfBuilder::default();
        let material = gltf.material("paint", colour, None);
        let primitive = square(&mut gltf, Some(material));
        let mesh = gltf.mesh("Mesh", &[primitive]);
        gltf.node("Object", mesh, "");
        gltf
    };
    project.write("a_red.glb", &coloured([1.0, 0.0, 0.0]).glb());
    project.write("b_blue.glb", &coloured([0.0, 0.0, 1.0]).glb());
    project.write("c_red_again.glb", &coloured([1.0, 0.0, 0.0]).glb());
    for (file, model) in [("a", "a_red"), ("b", "b_blue"), ("c", "c_red_again")] {
        project.write(
            &format!("maps/yard/{file}.ron"),
            format!(r#"(model: "{model}", position: (0, 0, 0))"#).as_bytes(),
        );
    }
    let update = reader(&project).read();
    // The first in the order of the paths wins; the one that differs is
    // named, the one that agrees is not.
    assert_eq!(material(&update, "paint").base_colour, Vec3::X);
    assert_eq!(update.problems.len(), 1, "{:?}", update.problems);
    assert_eq!(update.problems[0].file, "b_blue");
    assert!(update.problems[0].reason.contains("a_red"));
}

#[test]
fn a_layered_material_draws_its_layers_and_names_a_model_without_paint() {
    let project = Project::new("map_layered");
    let model = |painted: bool| {
        let mut gltf = GltfBuilder::default();
        let material = gltf.material("wall", [1.0; 3], None);
        let mut primitive = square(&mut gltf, Some(material));
        if painted {
            primitive.colours = Some(gltf.vec4s(&[[1.0, 0.0, 0.0, 1.0]; 4]));
        }
        let mesh = gltf.mesh("Mesh", &[primitive]);
        gltf.node("Object", mesh, "");
        gltf
    };
    project.write("painted.glb", &model(true).glb());
    project.write("bare.glb", &model(false).glb());
    for name in ["painted", "bare"] {
        project.write(
            &format!("maps/yard/{name}.ron"),
            format!(r#"(model: "{name}", position: (0, 0, 0))"#).as_bytes(),
        );
    }
    project.write("textures/joints.png", &png_of(2, 2, [64, 64, 64, 255]));
    project.write(
        "materials/wall.ron",
        br#"(surface: "concrete", layers: (materials: ("brick", "plaster", "dirt")))"#,
    );
    project.write(
        "materials/brick.ron",
        br#"(surface: "concrete", height: (texture: "textures/joints.png"))"#,
    );
    project.write("materials/plaster.ron", br#"(surface: "concrete")"#);
    project.write("materials/dirt.ron", br#"(surface: "earth")"#);
    let mut reader = reader(&project);
    let update = reader.read();
    let MaterialDrawing::Layered(layered) = drawing(&update, "wall") else {
        panic!("{:?}", drawing(&update, "wall"));
    };
    assert!((layered.sharpness - DEFAULT_LAYER_SHARPNESS).abs() < f32::EPSILON);
    let height = layered.layers[0].height_map.and_then(|map| map.texture);
    assert_eq!(height.map(|key| key.role), Some(TextureRole::Height));
    assert!(layered.layers[1].height_map.is_none());
    assert_eq!(update.textures.len(), 1);
    // The bare model shows its third layer: the panel says why.
    assert_eq!(update.problems.len(), 1, "{:?}", update.problems);
    assert_eq!(update.problems[0].file, "bare");
    assert!(update.problems[0].reason.contains("no vertex colour"));

    // A layer that goes missing shows the missing pattern and is named.
    fs::remove_file(project.root().join("content/materials/dirt.ron")).unwrap();
    let update = reader.read();
    assert!(matches!(
        drawing(&update, "wall"),
        MaterialDrawing::Standard(_)
    ));
    assert!(
        update
            .problems
            .iter()
            .any(|problem| problem.file == "materials/wall.ron"
                && problem.reason.contains("\"dirt\""))
    );
}

#[test]
fn a_normal_map_over_tangents_the_export_left_out_is_said() {
    let project = Project::new("map_missing_tangents");
    project.write("crate.glb", &two_material_model().glb());
    project.write(
        "maps/yard/crate.ron",
        r#"(model: "crate", position: (0, 0, 0))"#.as_bytes(),
    );
    project.write("textures/bumps.png", &png_of(2, 2, [128, 128, 255, 255]));
    project.write(
        "materials/wood.ron",
        br#"(surface: "wood", normal: (texture: "textures/bumps.png"),
            base_colour: (texture: "textures/missing.png", uv: 1))"#,
    );
    let update = reader(&project).read();
    let reasons: Vec<&str> = update
        .problems
        .iter()
        .map(|problem| problem.reason.as_str())
        .collect();
    assert_eq!(reasons.len(), 3, "{reasons:?}");
    assert!(reasons.iter().any(|reason| reason.contains("Tangents")));
    assert!(
        reasons
            .iter()
            .any(|reason| reason.contains("second UV map"))
    );
    assert!(
        update
            .problems
            .iter()
            .any(|problem| problem.file == "materials/wood.ron"
                && problem.reason.contains("textures/missing.png"))
    );
}
