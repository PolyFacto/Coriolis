//! Input that cannot be imported: each is an error that names its file,
//! none is a panic.

use std::fs;

use coriolis_core::content::LocateError;
use coriolis_import::{ImportError, ImportProblem, SourceProblem};

use crate::common::{
    GltfBuilder, LINES, Primitive, Project, SQUARE, TRIANGLES, VOLUME_HIGH, VOLUME_LOW, box_volume,
    exported, glb_of, path, square, two_material_model,
};

/// Imports a file that must be refused, and says why it was.
fn refusal(project: &Project, source: &str) -> SourceProblem {
    let ImportError { file, problem } = project.importer().import(&path(source)).unwrap_err();
    assert_eq!(file, source, "the error names the file");
    match problem {
        ImportProblem::Source(problem) => problem,
        other => panic!("{other}"),
    }
}

#[test]
fn a_file_cut_short_anywhere_is_refused_without_a_panic() {
    let project = Project::new("truncated");
    let glb = two_material_model().glb();
    let mut importer = project.importer();
    for length in 0..glb.len() {
        project.write("cut.glb", &glb[..length]);
        assert!(importer.import(&path("cut.glb")).is_err(), "{length}");
    }
    // Nothing was left in the cache by the attempts.
    assert!(!importer.drawing_file(&path("cut")).exists());
}

#[test]
fn a_file_with_altered_bytes_never_panics() {
    let project = Project::new("altered");
    let glb = two_material_model().glb();
    let mut importer = project.importer();
    for place in 0..glb.len() {
        for change in [0x01, 0x80] {
            let mut altered = glb.clone();
            altered[place] ^= change;
            project.write("altered.glb", &altered);
            // Either outcome is fine: what matters is coming back.
            let _ = importer.import(&path("altered.glb"));
        }
    }
}

#[test]
fn an_index_out_of_range_is_refused() {
    let project = Project::new("index");
    let mut gltf = GltfBuilder::default();
    let primitive = Primitive {
        positions: gltf.vec3s(&SQUARE.map(exported)),
        normals: None,
        uvs: None,
        indices: Some(gltf.indices(&[0, 1, 4])),
        material: None,
        mode: TRIANGLES,
        ..Primitive::default()
    };
    let mesh = gltf.mesh("Roof", &[primitive]);
    gltf.node("Object", mesh, "");
    project.write("index.glb", &gltf.glb());
    let problem = refusal(&project, "index.glb");
    assert!(
        matches!(&problem, SourceProblem::Data { mesh, what: "indices", .. } if mesh == "Roof"),
        "{problem}"
    );
}

#[test]
fn data_that_lies_outside_its_buffer_is_refused() {
    let project = Project::new("outside_buffer");
    let gltf = two_material_model();
    // The file claims twice as many positions as the buffer holds.
    let json = gltf
        .json(None)
        .replacen(r#""count":4"#, r#""count":4000"#, 1);
    project.write("outside.glb", &glb_of(&json, &gltf.bin));
    assert!(matches!(
        refusal(&project, "outside.glb"),
        SourceProblem::Data { .. } | SourceProblem::NotGltf(_)
    ));
}

#[test]
fn a_number_that_is_not_finite_is_refused() {
    let project = Project::new("not_finite");
    let mut gltf = GltfBuilder::default();
    let mut corners = SQUARE.map(exported);
    corners[2][1] = f32::NAN;
    let primitive = Primitive {
        positions: gltf.vec3s(&SQUARE.map(exported)),
        normals: Some(gltf.vec3s(&corners)),
        uvs: None,
        indices: None,
        material: None,
        mode: TRIANGLES,
        ..Primitive::default()
    };
    let mesh = gltf.mesh("Mesh", &[primitive]);
    gltf.node("Object", mesh, "");
    let json = gltf.json(None).replace("NaN", "0");
    project.write("nan.glb", &glb_of(&json, &gltf.bin));
    assert!(matches!(
        refusal(&project, "nan.glb"),
        SourceProblem::Data {
            what: "normals",
            ..
        }
    ));
}

#[test]
fn a_missing_buffer_is_refused_and_named() {
    let project = Project::new("missing_buffer");
    let gltf = two_material_model();
    project.write("crate.gltf", gltf.json(Some("crate.bin")).as_bytes());
    let problem = refusal(&project, "crate.gltf");
    assert!(
        matches!(&problem, SourceProblem::MissingBuffer { file, .. } if file == "crate.bin"),
        "{problem}"
    );
}

#[test]
fn a_buffer_found_only_by_ignoring_case_is_refused_on_every_platform() {
    let project = Project::new("buffer_case");
    let gltf = two_material_model();
    project.write("crate.gltf", gltf.json(Some("Crate.bin")).as_bytes());
    project.write("crate.bin", &gltf.bin);
    let problem = refusal(&project, "crate.gltf");
    assert!(
        matches!(&problem, SourceProblem::MissingBuffer { reason, .. } if reason.contains("case")),
        "{problem}"
    );
}

#[test]
fn a_path_that_leaves_the_content_folder_is_refused() {
    let project = Project::new("leaves_content");
    let gltf = two_material_model();
    // The buffer exists, outside the content folder.
    fs::write(project.root().join("secret.bin"), &gltf.bin).unwrap();
    for reference in [
        "../secret.bin",
        "kit/../../secret.bin",
        "C:/secret.bin",
        "/secret.bin",
    ] {
        project.write("crate.gltf", gltf.json(Some(reference)).as_bytes());
        let problem = refusal(&project, "crate.gltf");
        assert!(
            matches!(&problem, SourceProblem::OutsideContent(named) if named == reference),
            "{reference}: {problem}"
        );
    }
}

#[test]
fn the_embedded_variant_is_refused_with_what_to_export_instead() {
    let project = Project::new("embedded");
    let gltf = two_material_model();
    let reference = "data:application/octet-stream;base64,AAAA";
    project.write("crate.gltf", gltf.json(Some(reference)).as_bytes());
    let problem = refusal(&project, "crate.gltf");
    assert_eq!(problem, SourceProblem::Embedded);
    assert!(problem.to_string().contains("glTF Binary"));
}

#[test]
fn a_primitive_that_is_not_triangles_is_refused_and_its_mesh_named() {
    let project = Project::new("lines");
    let mut gltf = GltfBuilder::default();
    let primitive = Primitive {
        mode: LINES,
        ..square(&mut gltf, None)
    };
    let mesh = gltf.mesh("Wires", &[primitive]);
    gltf.node("Object", mesh, "");
    project.write("lines.glb", &gltf.glb());
    assert_eq!(
        refusal(&project, "lines.glb"),
        SourceProblem::NotTriangles("Wires".to_owned())
    );
}

#[test]
fn nodes_that_loop_are_refused() {
    let project = Project::new("loop");
    let gltf = two_material_model();
    let json = gltf
        .json(None)
        .replace(r#"{"name":"Crate","#, r#"{"name":"Crate","children":[0],"#);
    project.write("loop.glb", &glb_of(&json, &gltf.bin));
    assert!(matches!(
        refusal(&project, "loop.glb"),
        SourceProblem::NotATree | SourceProblem::NotGltf(_)
    ));
}

#[test]
fn a_material_whose_name_cannot_be_a_file_name_is_refused() {
    let project = Project::new("material_name");
    let mut gltf = GltfBuilder::default();
    let material = gltf.material("wall/brick", [1.0; 3], None);
    let primitive = square(&mut gltf, Some(material));
    let mesh = gltf.mesh("Mesh", &[primitive]);
    gltf.node("Object", mesh, "");
    project.write("named.glb", &gltf.glb());
    let problem = refusal(&project, "named.glb");
    assert!(
        matches!(&problem, SourceProblem::MaterialName { name, .. } if name == "wall/brick"),
        "{problem}"
    );
    assert!(problem.to_string().contains("rename it in Blender"));
}

#[test]
fn a_model_with_nothing_to_draw_or_no_source_is_refused() {
    let project = Project::new("nothing");
    let mut gltf = GltfBuilder::default();
    let primitive = box_volume(&mut gltf, VOLUME_LOW, VOLUME_HIGH);
    let mesh = gltf.mesh("Hull", &[primitive]);
    gltf.node("UCX_only", mesh, "");
    project.write("hull.glb", &gltf.glb());
    assert_eq!(refusal(&project, "hull.glb"), SourceProblem::NothingToDraw);
    assert_eq!(
        refusal(&project, "absent.glb"),
        SourceProblem::Locate(LocateError::Missing)
    );
    // Found on Windows by ignoring case, refused everywhere.
    assert!(matches!(
        refusal(&project, "Hull.glb"),
        SourceProblem::Locate(LocateError::CaseDiffers { .. })
    ));
}
