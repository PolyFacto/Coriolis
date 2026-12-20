//! What import reads from a glTF file.

use coriolis_core::math::Vec3;
use coriolis_import::DEFAULT_MATERIAL;

use crate::common::{
    GltfBuilder, Primitive, Project, SQUARE, TOWARDS_VIEWER, TRIANGLE, TRIANGLES, UP, exported,
    facing, square, triangle, triangles_of, two_material_model,
};

/// Slack on positions, in metres, for the rounding of 32-bit floats.
const TOLERANCE: f32 = 1e-5;

#[test]
fn both_variants_of_a_model_import_to_the_same_thing() {
    let project = Project::new("variants");
    let gltf = two_material_model();
    project.write("binary/crate.glb", &gltf.glb());
    project.write_separate("separate/crate", &gltf);
    let binary = project.import("binary/crate.glb");
    assert_eq!(binary, project.import("separate/crate.gltf"));
    assert_eq!(binary.triangle_count(), 3);
}

#[test]
fn a_buffer_with_a_space_in_its_name_is_found() {
    let project = Project::new("encoded_names");
    let gltf = two_material_model();
    project.write(
        "kit/crate.gltf",
        gltf.json(Some("crate%20data.bin")).as_bytes(),
    );
    project.write("kit/crate data.bin", &gltf.bin);
    assert_eq!(project.import("kit/crate.gltf").triangle_count(), 3);
}

#[test]
fn a_model_sits_in_the_engine_as_it_does_in_blender() {
    let project = Project::new("axes");
    let mut gltf = GltfBuilder::default();
    let primitive = triangle(&mut gltf, None);
    let mesh = gltf.mesh("Mesh", &[primitive]);
    // Moved by (10, 20, 30) in Blender, which glTF writes as (10, 30, -20).
    gltf.node("Object", mesh, r#","translation":[10,30,-20]"#);
    project.write("axes.glb", &gltf.glb());

    let model = project.import("axes.glb");
    let [found] = triangles_of(model.parts[0].mesh.full())[..] else {
        panic!("one triangle expected");
    };
    let offset = Vec3::new(10.0, 20.0, 30.0);
    for (corner, expected) in found.iter().zip(TRIANGLE) {
        let expected = Vec3::from_array(expected) + offset;
        assert!(Vec3::from_array(corner.position).abs_diff_eq(expected, TOLERANCE));
        assert!(Vec3::from_array(corner.normal).abs_diff_eq(TOWARDS_VIEWER.into(), TOLERANCE));
    }
    // Seen from where its normals point, the triangle is counter-clockwise.
    assert!(facing(&found).abs_diff_eq(TOWARDS_VIEWER.into(), TOLERANCE));
}

#[test]
fn the_transforms_of_parents_reach_their_children() {
    let project = Project::new("hierarchy");
    let mut gltf = GltfBuilder::default();
    let primitive = square(&mut gltf, None);
    let mesh = gltf.mesh("Mesh", &[primitive]);
    gltf.node("Child", mesh, r#","translation":[1,0,0]"#);
    let mut json = gltf.json(None);
    // A parent, twice as large and moved up by 5 in Blender, takes the
    // child out of the scene's own nodes.
    json = json.replace(
        r#""nodes":[{"#,
        r#""nodes":[{"name":"Parent","children":[1],"scale":[2,2,2],"translation":[0,5,0]},{"#,
    );
    project.write("hierarchy.glb", &crate::common::glb_of(&json, &gltf.bin));

    let model = project.import("hierarchy.glb");
    let low = model.parts[0]
        .mesh
        .full()
        .vertices()
        .iter()
        .map(|vertex| Vec3::from_array(vertex.position))
        .fold(Vec3::splat(f32::INFINITY), Vec3::min);
    // The square's corner at (-1, -1, 0), moved by 1 along X, doubled, then
    // lifted by 5.
    assert!(
        low.abs_diff_eq(Vec3::new(0.0, -2.0, 5.0), TOLERANCE),
        "{low}"
    );
}

#[test]
fn a_mirrored_or_stretched_object_keeps_its_triangles_facing_out() {
    let project = Project::new("mirrored");
    for (name, placement) in [
        ("mirrored", r#","scale":[-1,1,1]"#),
        (
            "stretched",
            r#","scale":[4,1,0.5],"rotation":[0,0,0.258819,0.9659258]"#,
        ),
    ] {
        let mut gltf = GltfBuilder::default();
        let primitives = [square(&mut gltf, None), triangle(&mut gltf, None)];
        let mesh = gltf.mesh("Mesh", &primitives);
        gltf.node("Object", mesh, placement);
        let file = format!("{name}.glb");
        project.write(&file, &gltf.glb());
        let model = project.import(&file);
        let triangles = triangles_of(model.parts[0].mesh.full());
        assert_eq!(triangles.len(), 3);
        for found in triangles {
            for corner in found {
                let normal = Vec3::from_array(corner.normal);
                assert!((normal.length() - 1.0).abs() < TOLERANCE, "{name}");
                // Normals stay perpendicular to the surface, on the side
                // the corners turn counter-clockwise around.
                assert!(normal.dot(facing(&found)) > 1.0 - TOLERANCE, "{name}");
            }
        }
    }
}

#[test]
fn a_mesh_without_normals_is_shaded_flat() {
    let project = Project::new("flat");
    let mut gltf = GltfBuilder::default();
    let primitive = Primitive {
        positions: gltf.vec3s(&SQUARE.map(exported)),
        normals: None,
        uvs: None,
        indices: Some(gltf.indices(&[0, 1, 2, 0, 2, 3])),
        material: None,
        mode: TRIANGLES,
        ..Primitive::default()
    };
    let mesh = gltf.mesh("Mesh", &[primitive]);
    gltf.node("Object", mesh, "");
    project.write("flat.glb", &gltf.glb());
    let model = project.import("flat.glb");
    let triangles = triangles_of(model.parts[0].mesh.full());
    assert_eq!(triangles.len(), 2);
    for corner in triangles.iter().flatten() {
        assert!(Vec3::from_array(corner.normal).abs_diff_eq(UP.into(), TOLERANCE));
    }
}

#[test]
fn a_model_is_cut_into_one_part_per_material() {
    let project = Project::new("parts");
    let mut gltf = two_material_model();
    // More triangles for a material that already has some, in another
    // mesh, and triangles without any material.
    let extra = [triangle(&mut gltf, Some(0)), triangle(&mut gltf, None)];
    let mesh = gltf.mesh("Extra", &extra);
    gltf.node("Extra", mesh, "");
    project.write("parts.glb", &gltf.glb());

    let model = project.import("parts.glb");
    let parts: Vec<(&str, usize)> = model
        .parts
        .iter()
        .map(|part| (part.material.as_str(), part.mesh.full().triangle_count()))
        .collect();
    // Every drawn triangle is in exactly one part; the collision volume is
    // in none.
    assert_eq!(parts, [("wood", 3), ("metal", 1), (DEFAULT_MATERIAL, 1)]);
    assert_eq!(model.triangle_count(), 5);
    // Each part keeps the base colour of its material.
    let colour = |place: usize| model.parts[place].gltf.base_colour.truncate();
    assert_eq!(colour(0), Vec3::new(0.5, 0.25, 0.125));
    assert_eq!(colour(1), Vec3::new(1.0, 0.0, 0.0));
    assert_eq!(colour(2), Vec3::ONE);
    assert!(
        model
            .parts
            .iter()
            .all(|part| part.gltf.textures().iter().all(Option::is_none))
    );
    assert!(model.warnings.is_empty());
}
