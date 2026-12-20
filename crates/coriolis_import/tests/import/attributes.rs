//! What a vertex carries besides its position and normal: tangents,
//! second texture coordinates and colour, and the material of the glTF
//! file, all kept through the cache.

use coriolis_core::math::{Vec2, Vec3, Vec4};
use coriolis_core::mesh::UNPAINTED;
use coriolis_import::{AlphaMode, GltfMaterial, SourceTexture};

use crate::common::{
    GltfBuilder, Primitive, Project, SQUARE, SQUARE_INDICES, SQUARE_UVS, TRIANGLES, UP, exported,
    png_of, square, triangles_of,
};

const TOLERANCE: f32 = 1e-5;

/// Second texture coordinates of the square: a quarter of the image.
const SECOND_UVS: [[f32; 2]; 4] = [[0.0, 0.5], [0.5, 0.5], [0.5, 0.0], [0.0, 0.0]];

/// Colours painted on the corners of the square.
const COLOURS: [[f32; 4]; 4] = [
    [1.0, 0.0, 0.0, 1.0],
    [0.0, 1.0, 0.0, 1.0],
    [0.0, 0.0, 1.0, 0.5],
    [1.0, 1.0, 1.0, 0.0],
];

/// The tangent of the square, in Blender's axes, with its sign: along +X,
/// the top of the image towards +Y.
const TANGENT: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

/// A square with every attribute a vertex can carry, placed by
/// `placement`.
fn painted_square(placement: &str) -> GltfBuilder {
    let mut gltf = GltfBuilder::default();
    let [x, y, z, sign] = TANGENT;
    let [x, y, z] = exported([x, y, z]);
    let primitive = Primitive {
        positions: gltf.vec3s(&SQUARE.map(exported)),
        normals: Some(gltf.vec3s(&[exported(UP); 4])),
        uvs: Some(gltf.vec2s(&SQUARE_UVS)),
        tangents: Some(gltf.vec4s(&[[x, y, z, sign]; 4])),
        second_uvs: Some(gltf.vec2s(&SECOND_UVS)),
        colours: Some(gltf.vec4s(&COLOURS)),
        indices: Some(gltf.indices(&SQUARE_INDICES)),
        mode: TRIANGLES,
        ..Primitive::default()
    };
    let mesh = gltf.mesh("Mesh", &[primitive]);
    gltf.node("Object", mesh, placement);
    gltf
}

/// Whether two lists of numbers are the same to within the tolerance.
fn close(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < TOLERANCE)
}

/// The tangent of a vertex and its sign.
fn tangent_of(tangent: [f32; 4]) -> (Vec3, f32) {
    let [x, y, z, sign] = tangent;
    (Vec3::new(x, y, z), sign)
}

#[test]
fn exported_tangents_second_uvs_and_colours_are_kept_in_both_kinds_of_file() {
    let project = Project::new("attributes");
    let gltf = painted_square("");
    project.write("binary.glb", &gltf.glb());
    project.write_separate("separate", &gltf);
    for file in ["binary.glb", "separate.gltf"] {
        let model = project.import(file);
        let part = &model.parts[0];
        assert!(!part.tangents_computed, "{file}");
        assert!(part.has_second_uvs, "{file}");
        assert!(part.has_colours, "{file}");
        let mut seen = 0;
        for vertex in triangles_of(part.mesh.full()).iter().flatten() {
            let (tangent, sign) = tangent_of(vertex.tangent);
            assert!(tangent.abs_diff_eq(Vec3::X, TOLERANCE), "{file}: {tangent}");
            assert!((sign - 1.0).abs() < TOLERANCE, "{file}");
            let corner = SQUARE_UVS
                .iter()
                .position(|uv| Vec2::from_array(*uv).abs_diff_eq(vertex.uv.into(), TOLERANCE))
                .unwrap();
            assert!(close(&vertex.uv1, &SECOND_UVS[corner]), "{file}");
            assert!(close(&vertex.colour, &COLOURS[corner]), "{file}");
            seen += 1;
        }
        assert_eq!(seen, SQUARE_INDICES.len(), "{file}");
    }
}

#[test]
fn tangents_a_file_lacks_are_worked_out_and_said_so() {
    let project = Project::new("worked_out_tangents");
    let mut gltf = GltfBuilder::default();
    let primitive = square(&mut gltf, None);
    let mesh = gltf.mesh("Mesh", &[primitive]);
    gltf.node("Object", mesh, "");
    project.write("plain.glb", &gltf.glb());
    let model = project.import("plain.glb");
    let part = &model.parts[0];
    assert!(part.tangents_computed);
    assert!(!part.has_second_uvs);
    assert!(!part.has_colours);
    for vertex in triangles_of(part.mesh.full()).iter().flatten() {
        let (tangent, sign) = tangent_of(vertex.tangent);
        // The same frame as the one Blender exports for this square.
        assert!(tangent.abs_diff_eq(Vec3::X, TOLERANCE), "{tangent}");
        assert!((sign - 1.0).abs() < TOLERANCE);
        // Without second texture coordinates the first ones stand in.
        assert!(close(&vertex.uv1, &vertex.uv));
        assert!(close(&vertex.colour, &UNPAINTED));
    }
}

#[test]
fn a_mirrored_object_turns_the_third_axis_of_its_tangents_around() {
    let project = Project::new("mirrored_tangents");
    project.write(
        "mirrored.glb",
        &painted_square(r#","scale":[-1,1,1]"#).glb(),
    );
    let model = project.import("mirrored.glb");
    for vertex in triangles_of(model.parts[0].mesh.full()).iter().flatten() {
        let (tangent, sign) = tangent_of(vertex.tangent);
        // The mirror turns the tangent with the texture it follows; the
        // top of the image stays towards +Y, so the sign turns.
        assert!(tangent.abs_diff_eq(-Vec3::X, TOLERANCE), "{tangent}");
        assert!((sign + 1.0).abs() < TOLERANCE);
        let normal = Vec3::from_array(vertex.normal);
        let towards_top = normal.cross(tangent) * sign;
        assert!(towards_top.abs_diff_eq(Vec3::Y, TOLERANCE), "{towards_top}");
    }
}

#[test]
fn every_value_of_a_gltf_material_is_read() {
    let project = Project::new("full_material");
    let mut gltf = GltfBuilder::default();
    let png = png_of(2, 2, [255; 4]);
    let texture = gltf.texture_in_buffer(&png, "image/png");
    let material = gltf.material_json(&format!(
        r#"{{"name":"lamp","pbrMetallicRoughness":{{"baseColorFactor":[0.5,0.25,1,0.75],
        "baseColorTexture":{{"index":{texture}}},"metallicFactor":0.25,"roughnessFactor":0.5,
        "metallicRoughnessTexture":{{"index":{texture},"texCoord":1}}}},
        "normalTexture":{{"index":{texture},"scale":0.5}},
        "occlusionTexture":{{"index":{texture},"strength":0.75,"texCoord":1}},
        "emissiveTexture":{{"index":{texture}}},"emissiveFactor":[1,0.5,0],
        "extensions":{{"KHR_materials_emissive_strength":{{"emissiveStrength":4}}}},
        "alphaMode":"MASK","alphaCutoff":0.25,"doubleSided":true}}"#
    ));
    let primitive = square(&mut gltf, Some(material));
    let mesh = gltf.mesh("Mesh", &[primitive]);
    gltf.node("Object", mesh, "");
    project.write("lamp.glb", &gltf.glb());
    let model = project.import("lamp.glb");
    assert!(model.warnings.is_empty(), "{:?}", model.warnings);
    let image = coriolis_core::fingerprint::Fingerprint::of(&png);
    let first = Some(SourceTexture::Image { image, uv: 0 });
    let second = Some(SourceTexture::Image { image, uv: 1 });
    assert_eq!(
        model.parts[0].gltf,
        GltfMaterial {
            base_colour: Vec4::new(0.5, 0.25, 1.0, 0.75),
            base_colour_texture: first,
            normal_texture: first,
            normal_scale: 0.5,
            occlusion_texture: second,
            occlusion_strength: 0.75,
            metal_roughness_texture: second,
            metal: 0.25,
            roughness: 0.5,
            emissive_texture: first,
            emissive: Vec3::new(4.0, 2.0, 0.0),
            alpha: AlphaMode::Mask(0.25),
            double_sided: true,
            transmission: 0.0,
            diffuse_transmission: 0.0,
            diffuse_transmission_colour: Vec3::ONE,
            diffuse_transmission_texture: None,
        }
    );
    assert_eq!(model.textures(), [image]);
}

#[test]
fn the_light_through_glass_and_leaves_is_read_from_its_extensions() {
    let project = Project::new("transmission");
    let mut gltf = GltfBuilder::default();
    let png = png_of(2, 2, [255; 4]);
    let texture = gltf.texture_in_buffer(&png, "image/png");
    let glass = gltf.material_json(
        r#"{"name":"glass","extensions":{"KHR_materials_transmission":{"transmissionFactor":0.9},
        "KHR_materials_volume":{"thicknessFactor":0.01}}}"#,
    );
    let leaves = gltf.material_json(&format!(
        r#"{{"name":"leaves","alphaMode":"MASK","extensions":{{
        "KHR_materials_diffuse_transmission":{{"diffuseTransmissionFactor":0.25,
        "diffuseTransmissionColorFactor":[1,0.5,0],
        "diffuseTransmissionColorTexture":{{"index":{texture},"texCoord":1}}}}}}}}"#
    ));
    let primitives = [
        square(&mut gltf, Some(glass)),
        square(&mut gltf, Some(leaves)),
    ];
    let mesh = gltf.mesh("Mesh", &primitives);
    gltf.node("Object", mesh, "");
    project.write("window.glb", &gltf.glb());
    let model = project.import("window.glb");
    // The volume is not read, which is said.
    assert_eq!(model.warnings.len(), 1, "{:?}", model.warnings);
    assert!(model.warnings[0].contains("volume"), "{:?}", model.warnings);
    let part = |name: &str| {
        &model
            .parts
            .iter()
            .find(|part| part.material == name)
            .unwrap()
            .gltf
    };
    let glass = part("glass");
    assert!(close(&[glass.transmission], &[0.9]));
    assert!(close(&[glass.diffuse_transmission], &[0.0]));
    let leaves = part("leaves");
    assert!(close(&[leaves.transmission], &[0.0]));
    assert!(close(&[leaves.diffuse_transmission], &[0.25]));
    assert_eq!(leaves.diffuse_transmission_colour, Vec3::new(1.0, 0.5, 0.0));
    assert_eq!(
        leaves.diffuse_transmission_texture,
        Some(SourceTexture::Image {
            image: coriolis_core::fingerprint::Fingerprint::of(&png),
            uv: 1
        })
    );
}

#[test]
fn triangles_without_material_are_white_rough_and_not_metallic() {
    let project = Project::new("no_material");
    let mut gltf = GltfBuilder::default();
    let primitive = square(&mut gltf, None);
    let mesh = gltf.mesh("Mesh", &[primitive]);
    gltf.node("Object", mesh, "");
    project.write("bare.glb", &gltf.glb());
    let gltf = &project.import("bare.glb").parts[0].gltf;
    assert_eq!(*gltf, GltfMaterial::default());
    assert!(close(&[gltf.metal, gltf.roughness], &[0.0, 1.0]));
}

#[test]
fn a_blended_material_is_read_and_a_third_uv_map_is_left_out_and_said_so() {
    let project = Project::new("unsupported_material");
    let mut gltf = GltfBuilder::default();
    let texture = gltf.texture_in_buffer(&png_of(2, 2, [255; 4]), "image/png");
    let material = gltf.material_json(&format!(
        r#"{{"name":"glass","alphaMode":"BLEND",
        "normalTexture":{{"index":{texture},"texCoord":2}}}}"#
    ));
    let primitive = square(&mut gltf, Some(material));
    let mesh = gltf.mesh("Mesh", &[primitive]);
    gltf.node("Object", mesh, "");
    project.write("glass.glb", &gltf.glb());
    let model = project.import("glass.glb");
    assert_eq!(model.parts[0].gltf.alpha, AlphaMode::Blend);
    assert_eq!(
        model.parts[0].gltf.normal_texture,
        Some(SourceTexture::Unusable)
    );
    assert_eq!(model.warnings.len(), 1, "{:?}", model.warnings);
    assert!(
        model.warnings[0].contains("UV map 2"),
        "{:?}",
        model.warnings
    );
}
