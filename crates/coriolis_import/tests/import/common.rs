//! Helpers shared by the import tests: glTF files built by the tests and
//! projects in Cargo's directory for test files.

use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use coriolis_core::content::{ContentFolders, ContentPath};
use coriolis_core::image::Image;
use coriolis_core::math::Vec3;
use coriolis_core::mesh::Vertex;
use coriolis_geometry::ClusteredMesh;
use coriolis_import::{ImportedModel, Importer};

/// glTF's code for a primitive made of triangles.
pub(crate) const TRIANGLES: u32 = 4;

/// glTF's code for a primitive made of lines.
pub(crate) const LINES: u32 = 1;

/// The name of the folders of the content that git ignores, for private
/// models.
const PRIVATE_FOLDER: &str = "local";

/// A point given in Blender's axes, as Blender's exporter writes it in
/// glTF's: Z up becomes Y up.
pub(crate) fn exported([x, y, z]: [f32; 3]) -> [f32; 3] {
    [x, z, -y]
}

/// A project of its own for each test: a content folder and a cache.
pub(crate) struct Project {
    root: PathBuf,
}

impl Project {
    /// An empty project named after the test that uses it.
    pub(crate) fn new(test: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("import")
            .join(test);
        if root.exists() {
            fs::remove_dir_all(&root).unwrap();
        }
        fs::create_dir_all(root.join("content")).unwrap();
        Self { root }
    }

    pub(crate) fn root(&self) -> &PathBuf {
        &self.root
    }

    pub(crate) fn folders(&self) -> ContentFolders {
        ContentFolders {
            content: self.root.join("content"),
            imported: self.root.join("imported"),
        }
    }

    pub(crate) fn importer(&self) -> Importer {
        Importer::new(self.folders())
    }

    /// Writes a file of the content.
    pub(crate) fn write(&self, file: &str, bytes: &[u8]) {
        let path = path(file).under(&self.folders().content);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    /// Copies the repository's content folder into the project, except
    /// the private `local` folders, so that a test reads what every
    /// machine has.
    pub(crate) fn copy_shipped_content(&self) {
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content");
        let mut folders = vec![shipped.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).unwrap() {
                let entry = entry.unwrap().path();
                if entry.is_dir() {
                    if entry.file_name() != Some(OsStr::new(PRIVATE_FOLDER)) {
                        folders.push(entry);
                    }
                    continue;
                }
                let relative = entry.strip_prefix(&shipped).unwrap();
                let relative = relative.to_str().unwrap().replace('\\', "/");
                self.write(&relative, &fs::read(&entry).unwrap());
            }
        }
    }

    /// Writes a model as a `.gltf` file with its buffer beside it.
    pub(crate) fn write_separate(&self, model: &str, gltf: &GltfBuilder) {
        let buffer = format!("{}.bin", model.rsplit('/').next().unwrap());
        self.write(
            &format!("{model}.gltf"),
            gltf.json(Some(&buffer)).as_bytes(),
        );
        self.write(&format!("{model}.bin"), &gltf.bin);
    }

    /// Imports a model and reads it back from the cache.
    pub(crate) fn import(&self, source: &str) -> ImportedModel {
        let mut importer = self.importer();
        let source = path(source);
        importer.import(&source).unwrap();
        importer.load(&source.without_extension()).unwrap()
    }
}

pub(crate) fn path(text: &str) -> ContentPath {
    ContentPath::new(text).unwrap()
}

/// One primitive of a glTF mesh, as places among the accessors.
#[derive(Clone, Copy, Default)]
pub(crate) struct Primitive {
    pub(crate) positions: usize,
    pub(crate) normals: Option<usize>,
    pub(crate) uvs: Option<usize>,
    pub(crate) tangents: Option<usize>,
    pub(crate) second_uvs: Option<usize>,
    pub(crate) colours: Option<usize>,
    pub(crate) indices: Option<usize>,
    pub(crate) material: Option<usize>,
    pub(crate) mode: u32,
}

/// Builds a glTF file piece by piece.
#[derive(Default, Clone)]
pub(crate) struct GltfBuilder {
    pub(crate) bin: Vec<u8>,
    views: Vec<String>,
    accessors: Vec<String>,
    materials: Vec<String>,
    images: Vec<String>,
    textures: Vec<String>,
    meshes: Vec<String>,
    nodes: Vec<String>,
}

impl GltfBuilder {
    fn view(&mut self, bytes: &[u8]) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        self.views.push(format!(
            r#"{{"buffer":0,"byteOffset":{},"byteLength":{}}}"#,
            self.bin.len(),
            bytes.len()
        ));
        self.bin.extend_from_slice(bytes);
        self.views.len() - 1
    }

    fn accessor(
        &mut self,
        view: usize,
        count: usize,
        kind: &str,
        component: u32,
        bounds: &str,
    ) -> usize {
        self.accessors.push(format!(
            r#"{{"bufferView":{view},"componentType":{component},"count":{count},"type":"{kind}"{bounds}}}"#
        ));
        self.accessors.len() - 1
    }

    /// Three numbers per vertex, already in glTF's axes.
    pub(crate) fn vec3s(&mut self, values: &[[f32; 3]]) -> usize {
        let bytes: Vec<u8> = values
            .iter()
            .flatten()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let view = self.view(&bytes);
        let bound = |pick: fn(f32, f32) -> f32, start: f32| {
            (0..3)
                .map(|axis| {
                    values
                        .iter()
                        .map(|value| value[axis])
                        .fold(start, pick)
                        .to_string()
                })
                .collect::<Vec<_>>()
                .join(",")
        };
        let bounds = format!(
            r#","min":[{}],"max":[{}]"#,
            bound(f32::min, f32::MAX),
            bound(f32::max, f32::MIN)
        );
        self.accessor(view, values.len(), "VEC3", 5126, &bounds)
    }

    pub(crate) fn vec2s(&mut self, values: &[[f32; 2]]) -> usize {
        let bytes: Vec<u8> = values
            .iter()
            .flatten()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let view = self.view(&bytes);
        self.accessor(view, values.len(), "VEC2", 5126, "")
    }

    pub(crate) fn vec4s(&mut self, values: &[[f32; 4]]) -> usize {
        let bytes: Vec<u8> = values
            .iter()
            .flatten()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let view = self.view(&bytes);
        self.accessor(view, values.len(), "VEC4", 5126, "")
    }

    pub(crate) fn indices(&mut self, values: &[u16]) -> usize {
        let bytes: Vec<u8> = values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let view = self.view(&bytes);
        self.accessor(view, values.len(), "SCALAR", 5123, "")
    }

    /// A texture whose PNG file sits in the buffer.
    pub(crate) fn texture_in_buffer(&mut self, png: &[u8], mime_type: &str) -> usize {
        let view = self.view(png);
        self.images.push(format!(
            r#"{{"bufferView":{view},"mimeType":"{mime_type}"}}"#
        ));
        self.textures
            .push(format!(r#"{{"source":{}}}"#, self.images.len() - 1));
        self.textures.len() - 1
    }

    /// A texture whose image is a file beside the model.
    pub(crate) fn texture_file(&mut self, uri: &str) -> usize {
        self.images.push(format!(r#"{{"uri":"{uri}"}}"#));
        self.textures
            .push(format!(r#"{{"source":{}}}"#, self.images.len() - 1));
        self.textures.len() - 1
    }

    pub(crate) fn material(
        &mut self,
        name: &str,
        color: [f32; 3],
        texture: Option<usize>,
    ) -> usize {
        let [red, green, blue] = color;
        let texture = texture.map_or_else(String::new, |texture| {
            format!(r#","baseColorTexture":{{"index":{texture}}}"#)
        });
        self.materials.push(format!(
            r#"{{"name":"{name}","pbrMetallicRoughness":{{"baseColorFactor":[{red},{green},{blue},1]{texture}}}}}"#
        ));
        self.materials.len() - 1
    }

    /// A material written out in full, as JSON.
    pub(crate) fn material_json(&mut self, json: &str) -> usize {
        self.materials.push(json.to_owned());
        self.materials.len() - 1
    }

    pub(crate) fn mesh(&mut self, name: &str, primitives: &[Primitive]) -> usize {
        let primitives: Vec<String> = primitives
            .iter()
            .map(|primitive| {
                let mut text = format!(r#"{{"attributes":{{"POSITION":{}"#, primitive.positions);
                if let Some(normals) = primitive.normals {
                    write!(text, r#","NORMAL":{normals}"#).unwrap();
                }
                for (attribute, accessor) in [
                    ("TEXCOORD_0", primitive.uvs),
                    ("TANGENT", primitive.tangents),
                    ("TEXCOORD_1", primitive.second_uvs),
                    ("COLOR_0", primitive.colours),
                ] {
                    if let Some(accessor) = accessor {
                        write!(text, r#","{attribute}":{accessor}"#).unwrap();
                    }
                }
                write!(text, r#"}},"mode":{}"#, primitive.mode).unwrap();
                if let Some(indices) = primitive.indices {
                    write!(text, r#","indices":{indices}"#).unwrap();
                }
                if let Some(material) = primitive.material {
                    write!(text, r#","material":{material}"#).unwrap();
                }
                text + "}"
            })
            .collect();
        self.meshes.push(format!(
            r#"{{"name":"{name}","primitives":[{}]}}"#,
            primitives.join(",")
        ));
        self.meshes.len() - 1
    }

    /// A node of the scene. `placement` is extra JSON such as
    /// `,"scale":[-1,1,1]`.
    pub(crate) fn node(&mut self, name: &str, mesh: usize, placement: &str) -> usize {
        self.nodes
            .push(format!(r#"{{"name":"{name}","mesh":{mesh}{placement}}}"#));
        self.nodes.len() - 1
    }

    /// The text of the glTF file. Its buffer is the binary part of a
    /// `.glb`, or the file `buffer_uri` names.
    pub(crate) fn json(&self, buffer_uri: Option<&str>) -> String {
        let uri = buffer_uri.map_or_else(String::new, |uri| format!(r#","uri":"{uri}""#));
        let scene_nodes: Vec<String> = (0..self.nodes.len()).map(|node| node.to_string()).collect();
        let list = |name: &str, entries: &[String]| {
            if entries.is_empty() {
                String::new()
            } else {
                format!(r#","{name}":[{}]"#, entries.join(","))
            }
        };
        format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[{}]}}],"buffers":[{{"byteLength":{}{uri}}}]{}{}{}{}{}{}{}}}"#,
            scene_nodes.join(","),
            self.bin.len(),
            list("nodes", &self.nodes),
            list("meshes", &self.meshes),
            list("materials", &self.materials),
            list("textures", &self.textures),
            list("images", &self.images),
            list("accessors", &self.accessors),
            list("bufferViews", &self.views),
        )
    }

    /// The bytes of the model as one `.glb` file.
    pub(crate) fn glb(&self) -> Vec<u8> {
        glb_of(&self.json(None), &self.bin)
    }
}

/// Packs the text and the buffer of a model in one `.glb` file.
pub(crate) fn glb_of(json: &str, bin: &[u8]) -> Vec<u8> {
    let padded = |bytes: &[u8], filler: u8| {
        let mut bytes = bytes.to_vec();
        while !bytes.len().is_multiple_of(4) {
            bytes.push(filler);
        }
        bytes
    };
    let (json, bin) = (padded(json.as_bytes(), b' '), padded(bin, 0));
    let length = |bytes: &[u8]| u32::try_from(bytes.len()).unwrap().to_le_bytes();
    let mut glb = b"glTF".to_vec();
    glb.extend(2_u32.to_le_bytes());
    glb.extend(
        u32::try_from(12 + 8 + json.len() + 8 + bin.len())
            .unwrap()
            .to_le_bytes(),
    );
    glb.extend(length(&json));
    glb.extend(b"JSON");
    glb.extend(&json);
    glb.extend(length(&bin));
    glb.extend(b"BIN\0");
    glb.extend(&bin);
    glb
}

/// A PNG file of one colour.
pub(crate) fn png_of(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    coriolis_import::encode_png(&Image::plain(width, height, color)).unwrap()
}

/// The corners of a square of side 2 lying on Blender's ground, with its
/// normals, its texture coordinates and its two triangles facing up.
pub(crate) const SQUARE: [[f32; 3]; 4] = [
    [-1.0, -1.0, 0.0],
    [1.0, -1.0, 0.0],
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
];
pub(crate) const SQUARE_UVS: [[f32; 2]; 4] = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
pub(crate) const SQUARE_INDICES: [u16; 6] = [0, 1, 2, 0, 2, 3];
pub(crate) const UP: [f32; 3] = [0.0, 0.0, 1.0];

/// A triangle standing on Blender's ground, facing -Y.
pub(crate) const TRIANGLE: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
pub(crate) const TOWARDS_VIEWER: [f32; 3] = [0.0, -1.0, 0.0];

/// Adds a square primitive wearing `material` to a builder.
pub(crate) fn square(gltf: &mut GltfBuilder, material: Option<usize>) -> Primitive {
    Primitive {
        positions: gltf.vec3s(&SQUARE.map(exported)),
        normals: Some(gltf.vec3s(&[exported(UP); 4])),
        uvs: Some(gltf.vec2s(&SQUARE_UVS)),
        indices: Some(gltf.indices(&SQUARE_INDICES)),
        material,
        mode: TRIANGLES,
        ..Primitive::default()
    }
}

/// Quads along each side of the wavy grid of the tests: about seven
/// thousand triangles, enough for several levels of detail.
const WAVY_QUADS: u16 = 60;

/// Distance between two neighbouring vertices of the wavy grid, and the
/// height and span of its waves, in metres.
const WAVY_STEP: f32 = 0.05;
const WAVY_HEIGHT: f32 = 0.2;
const WAVY_SPAN: f32 = 0.4;

/// Adds a wavy square grid wearing `material` to a builder: a model with
/// enough triangles to have levels of detail.
pub(crate) fn wavy_grid(gltf: &mut GltfBuilder, material: Option<usize>) -> Primitive {
    let side = WAVY_QUADS + 1;
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    for row in 0..side {
        for column in 0..side {
            let (x, y) = (f32::from(column) * WAVY_STEP, f32::from(row) * WAVY_STEP);
            let (along_x, along_y) = (x / WAVY_SPAN, y / WAVY_SPAN);
            let height = WAVY_HEIGHT * along_x.sin() * along_y.cos();
            positions.push(exported([x, y, height]));
            // The slopes of the waves along X and Y give the normal.
            let slope_x = WAVY_HEIGHT / WAVY_SPAN * along_x.cos() * along_y.cos();
            let slope_y = -WAVY_HEIGHT / WAVY_SPAN * along_x.sin() * along_y.sin();
            let normal = Vec3::new(-slope_x, -slope_y, 1.0).normalize();
            normals.push(exported(normal.to_array()));
            uvs.push([x, y]);
        }
    }
    let mut indices = Vec::new();
    for row in 0..WAVY_QUADS {
        for column in 0..WAVY_QUADS {
            let corner = row * side + column;
            indices.extend([
                corner,
                corner + 1,
                corner + side + 1,
                corner,
                corner + side + 1,
                corner + side,
            ]);
        }
    }
    Primitive {
        positions: gltf.vec3s(&positions),
        normals: Some(gltf.vec3s(&normals)),
        uvs: Some(gltf.vec2s(&uvs)),
        indices: Some(gltf.indices(&indices)),
        material,
        mode: TRIANGLES,
        ..Primitive::default()
    }
}

/// A model of one wavy grid wearing one material.
pub(crate) fn wavy_model() -> GltfBuilder {
    let mut gltf = GltfBuilder::default();
    let material = gltf.material("ground", [1.0; 3], None);
    let primitive = wavy_grid(&mut gltf, Some(material));
    let mesh = gltf.mesh("Ground", &[primitive]);
    gltf.node("Ground", mesh, "");
    gltf
}

/// Adds a triangle primitive wearing `material` to a builder.
pub(crate) fn triangle(gltf: &mut GltfBuilder, material: Option<usize>) -> Primitive {
    Primitive {
        positions: gltf.vec3s(&TRIANGLE.map(exported)),
        normals: Some(gltf.vec3s(&[exported(TOWARDS_VIEWER); 3])),
        uvs: None,
        indices: None,
        material,
        mode: TRIANGLES,
        ..Primitive::default()
    }
}

/// The corners of the collision volume of the test models, in Blender's
/// axes: a box standing on the square, as high as the triangle.
pub(crate) const VOLUME_LOW: [f32; 3] = [-1.0, -1.0, 0.0];
pub(crate) const VOLUME_HIGH: [f32; 3] = [1.0, 1.0, 1.0];

/// The triangles of a box, as places among its corners: corner `n` is at
/// the high end of X when bit 0 of `n` is set, of Y for bit 1, of Z for
/// bit 2.
const BOX_INDICES: [u16; 36] = [
    0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3,
    5, 3, 7, 5,
];

/// Adds a box primitive between two corners to a builder: what a simple
/// collision volume is made of.
pub(crate) fn box_volume(gltf: &mut GltfBuilder, low: [f32; 3], high: [f32; 3]) -> Primitive {
    let corners: Vec<[f32; 3]> = (0..8)
        .map(|corner| {
            let pick = |axis: usize| {
                if corner >> axis & 1 == 1 {
                    high[axis]
                } else {
                    low[axis]
                }
            };
            exported([pick(0), pick(1), pick(2)])
        })
        .collect();
    Primitive {
        positions: gltf.vec3s(&corners),
        normals: None,
        uvs: None,
        indices: Some(gltf.indices(&BOX_INDICES)),
        material: None,
        mode: TRIANGLES,
        ..Primitive::default()
    }
}

/// A model of two materials: a wooden square and a metal triangle, with a
/// collision volume that must not be drawn.
pub(crate) fn two_material_model() -> GltfBuilder {
    let mut gltf = GltfBuilder::default();
    let wood = gltf.material("wood", [0.5, 0.25, 0.125], None);
    let metal = gltf.material("metal", [1.0, 0.0, 0.0], None);
    let primitives = [
        square(&mut gltf, Some(wood)),
        triangle(&mut gltf, Some(metal)),
    ];
    let body = gltf.mesh("Body", &primitives);
    gltf.node("Crate", body, "");
    let volume = [box_volume(&mut gltf, VOLUME_LOW, VOLUME_HIGH)];
    let hull = gltf.mesh("Hull", &volume);
    gltf.node("UCX_Crate", hull, "");
    gltf
}

/// The triangles of a clustered mesh, each as its three corners.
pub(crate) fn triangles_of(mesh: &ClusteredMesh) -> Vec<[Vertex; 3]> {
    let place = |index: u32| usize::try_from(index).unwrap();
    mesh.clusters()
        .iter()
        .flat_map(|cluster| {
            let vertices = &mesh.cluster_vertices()[place(cluster.first_vertex)..]
                [..place(cluster.vertex_count)];
            mesh.cluster_triangles()[place(cluster.first_triangle)..]
                [..place(cluster.triangle_count)]
                .iter()
                .map(|triangle| {
                    triangle.map(|corner| mesh.vertices()[place(vertices[usize::from(corner)])])
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The way a triangle faces, from the order of its corners.
pub(crate) fn facing(triangle: &[Vertex; 3]) -> Vec3 {
    let [a, b, c] = triangle.map(|vertex| Vec3::from_array(vertex.position));
    (b - a).cross(c - a).normalize()
}
