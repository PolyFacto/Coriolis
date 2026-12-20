//! Reading a glTF file into meshes, one per material.
//!
//! Nothing read here is trusted: a file that is cut short, names what it
//! does not hold or carries numbers that are not finite is an error, never
//! a panic.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use coriolis_core::content::{
    ContentPath, DEFAULT_CUTOUT_THRESHOLD, Dependency, DependencyReading, LocateError,
    SECOND_UV_SET, file_name_problem,
};
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::math::{Mat3, Mat4, Vec2, Vec3, Vec4};
use coriolis_core::mesh::{InvalidMesh, Mesh, UNPAINTED, Vertex};
use gltf::accessor::{Accessor, DataType, Dimensions};
use gltf::json::Value;
use gltf::mesh::{Mode, Primitive, Semantic};
use gltf::{Document, Gltf, Material, Node, buffer, image};
use thiserror::Error;

use crate::hull::Hull;
use crate::material::{AlphaMode, GltfMaterial, SourceTexture};
use crate::texture::{TextureError, decode_png};

/// Start of the name of a node that is a simple collision volume, not
/// something to draw: Unreal's convention for convex collision.
pub const COLLISION_PREFIX: &str = "UCX_";

/// The intensity, in nits (candelas per square metre), an emissive colour
/// of 1 stands for in a glTF file, whose emission has no unit. Blender's
/// exporter writes its Emission Strength into the colour, then into
/// `KHR_materials_emissive_strength` past 1. 100 nits, the reference white
/// of an ordinary screen, as Khronos means 1 to be the white of the display:
/// set with the owner on 2026-12-20 on the gallery, bright with a halo at
/// night and dull in full sun, as a screen is.
pub const GLTF_EMISSIVE_NITS: f32 = 100.0;

/// The glTF extension of a material that lets light straight through it,
/// tinted by its base colour: glass.
const TRANSMISSION_EXTENSION: &str = "KHR_materials_transmission";

/// The glTF extension of a material that lets light through it diffusely,
/// in a colour of its own: leaves.
const DIFFUSE_TRANSMISSION_EXTENSION: &str = "KHR_materials_diffuse_transmission";

/// The glTF extension of a material that gives the light that crosses a
/// thickness of it, which is not read.
const VOLUME_EXTENSION: &str = "KHR_materials_volume";

/// The diffuse transmission of a material whose extension leaves it out.
const DEFAULT_DIFFUSE_TRANSMISSION: f32 = 0.0;

/// The colour of the diffuse transmission of a material whose extension
/// leaves it out: white.
const DEFAULT_DIFFUSE_TRANSMISSION_COLOUR: [f32; 3] = [1.0, 1.0, 1.0];

/// The transmission of a material whose extension leaves it out.
const DEFAULT_TRANSMISSION: f32 = 0.0;

/// Name given to the material of triangles that have none.
pub const DEFAULT_MATERIAL: &str = "default";

/// Start of a reference that carries its data inside the text of the glTF
/// file: the "embedded" variant of the format.
const EMBEDDED_PREFIX: &str = "data:";

/// What introduces an encoded byte in a reference of a glTF file.
const PERCENT: char = '%';

/// What happens to a texture that cannot be used.
const UNUSABLE_CONSEQUENCE: &str =
    "a base colour shows the missing-texture pattern in its place, any other map is left out";

/// Number of corners of a triangle.
const TRIANGLE_CORNERS: usize = 3;

/// Takes glTF's axes, right-handed with Y up, to the engine's,
/// right-handed with Z up as in Blender: (x, y, z) becomes (x, -z, y).
/// Blender's exporter turns its Z up into Y up; this turns it back.
const ENGINE_FROM_GLTF: Mat4 = Mat4::from_cols_array(&[
    1.0, 0.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, -1.0, 0.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
]);

/// Reason a glTF file could not be imported.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SourceProblem {
    /// The file could not be found.
    #[error("{0}")]
    Locate(#[from] LocateError),
    /// The file could not be read.
    #[error("it could not be read: {0}")]
    Unreadable(String),
    /// The file is not glTF 2.0, or is cut short.
    #[error("it is not a usable glTF 2.0 file: {0}")]
    NotGltf(String),
    /// The file carries its buffers or its textures inside its text.
    #[error(
        "it is in the \"embedded\" variant of glTF, which is not read: export as \"glTF Binary \
         (.glb)\" or \"glTF Separate (.gltf + .bin + textures)\""
    )]
    Embedded,
    /// The file names a file outside the content folder.
    #[error("it names \"{0}\", which is not a file of the content folder")]
    OutsideContent(String),
    /// A buffer the file names is missing.
    #[error("its buffer {file} is missing or unreadable: {reason}")]
    MissingBuffer {
        /// The buffer, as its path in the content.
        file: String,
        /// Why it could not be read.
        reason: String,
    },
    /// A `.glb` file names its binary part and has none.
    #[error("it has no binary part")]
    NoBinaryPart,
    /// The file describes no scene.
    #[error("it holds no scene")]
    NoScene,
    /// The nodes of the file do not make a tree.
    #[error("its nodes do not make a tree: one of them is reached twice")]
    NotATree,
    /// A node flattens what it holds.
    #[error("the object \"{0}\" is scaled to nothing along an axis")]
    FlatNode(String),
    /// A mesh is not made of triangles.
    #[error("the mesh \"{0}\" holds points, lines, strips or fans: only triangles are read")]
    NotTriangles(String),
    /// A mesh has no positions.
    #[error("the mesh \"{0}\" has no positions")]
    NoPositions(String),
    /// Data of a mesh is not where the file says, or not of a kind that
    /// is read.
    #[error("the {what} of the mesh \"{mesh}\" cannot be read: {reason}")]
    Data {
        /// The mesh.
        mesh: String,
        /// What was being read.
        what: &'static str,
        /// What is wrong.
        reason: &'static str,
    },
    /// A mesh could not be put together.
    #[error("the mesh \"{mesh}\" is unusable: {reason}")]
    Mesh {
        /// The mesh.
        mesh: String,
        /// What is wrong.
        reason: InvalidMesh,
    },
    /// A material has a name that cannot be a file name.
    #[error(
        "the material \"{name}\" cannot keep that name, which names its file in the content \
         ({reason}): rename it in Blender"
    )]
    MaterialName {
        /// The name.
        name: String,
        /// Why it cannot be a file name.
        reason: &'static str,
    },
    /// Two materials of the file share a name.
    #[error("two of its materials are named \"{0}\": a material is recognised by its name")]
    DuplicateMaterial(String),
    /// A simple collision volume encloses nothing.
    #[error(
        "the collision volume \"{0}\" encloses nothing: it needs at least four points that are \
         not in one plane"
    )]
    FlatVolume(String),
    /// The file holds nothing to draw.
    #[error("it holds no triangle to draw")]
    NothingToDraw,
}

/// The triangles of a model that share a material.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SourcePart {
    /// The name of the material, as in Blender.
    pub(crate) material: String,
    pub(crate) mesh: Mesh,
    /// The material, as the file describes it.
    pub(crate) gltf: GltfMaterial,
    /// Whether the tangents of the part were worked out by the engine
    /// rather than exported.
    pub(crate) tangents_computed: bool,
    /// Whether the part has second texture coordinates of its own.
    pub(crate) has_second_uvs: bool,
    /// Whether colours were painted on the vertices of the part.
    pub(crate) has_colours: bool,
}

/// What a glTF file holds that the engine draws.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SourceModel {
    /// One part per material, in the order of the materials in the file.
    pub(crate) parts: Vec<SourcePart>,
    /// The simple collision volumes: the objects named `UCX_`, in the
    /// order of the file.
    pub(crate) hulls: Vec<Hull>,
    /// The PNG files the parts are textured with, each once.
    pub(crate) textures: Vec<(Fingerprint, Vec<u8>)>,
    /// Every file that was read, or looked for and not found.
    pub(crate) dependencies: Vec<Dependency>,
    /// What does not prevent the import but will look wrong.
    pub(crate) warnings: Vec<String>,
}

/// Reads the model of the content file `source`.
pub(crate) fn read_source(
    content: &Path,
    source: &ContentPath,
) -> Result<SourceModel, SourceProblem> {
    let bytes = fs::read(source.locate(content)?)
        .map_err(|error| SourceProblem::Unreadable(error.to_string()))?;
    let mut reading = Reading {
        content,
        source,
        dependencies: vec![Dependency {
            file: source.clone(),
            reading: DependencyReading::Whole,
            fingerprint: Some(Fingerprint::of(&bytes)),
        }],
        textures: Vec::new(),
        warnings: Vec::new(),
    };
    let (document, blob) = parse(&bytes)?;
    let buffers = reading.buffers(&document, blob.as_deref())?;
    // Parts come in the order of the materials in the file; triangles
    // without a material come last.
    let mut builders: BTreeMap<(bool, usize), PartBuilder> = BTreeMap::new();
    let mut hulls = Vec::new();
    for (node, world_from_node) in placed_nodes(&document)? {
        let Some(mesh) = node.mesh() else {
            continue;
        };
        let node_name = node.name().unwrap_or_default();
        let mesh_name = mesh.name().unwrap_or_default();
        let placement = Placement::new(world_from_node)
            .ok_or_else(|| SourceProblem::FlatNode(node_name.to_owned()))?;
        if node_name.starts_with(COLLISION_PREFIX) {
            let hull = collision_hull(&mesh, node_name, &buffers, &placement)?;
            if !hull.is_convex {
                reading.warnings.push(format!(
                    "the collision volume \"{node_name}\" is not convex: its convex hull is \
                     used instead (split it into several convex {COLLISION_PREFIX} objects to \
                     follow its shape)"
                ));
            }
            hulls.push(hull);
            continue;
        }
        for primitive in mesh.primitives() {
            let triangles = Triangles::read(&primitive, &buffers, mesh_name)?;
            let material = primitive.material().index();
            builders
                .entry((material.is_none(), material.unwrap_or_default()))
                .or_default()
                .push(&triangles, &placement)
                .map_err(|reason| SourceProblem::Mesh {
                    mesh: mesh_name.to_owned(),
                    reason,
                })?;
        }
    }

    let mut parts: Vec<SourcePart> = Vec::with_capacity(builders.len());
    let mut image_textures = BTreeMap::new();
    for ((has_no_material, material_index), builder) in builders {
        let material = (!has_no_material)
            .then(|| document.materials().nth(material_index))
            .flatten();
        let name = material_name(material.as_ref())?;
        if parts.iter().any(|part| part.material == name) {
            return Err(SourceProblem::DuplicateMaterial(name));
        }
        let gltf = match &material {
            Some(material) => {
                reading.material_of(material, &document, &buffers, &mut image_textures)?
            }
            None => GltfMaterial::default(),
        };
        let mut mesh = Mesh::from_parts(builder.vertices, builder.indices).map_err(|reason| {
            SourceProblem::Mesh {
                mesh: name.clone(),
                reason,
            }
        })?;
        if builder.lacks_tangents {
            mesh.compute_tangents();
        }
        parts.push(SourcePart {
            material: name,
            mesh,
            gltf,
            tangents_computed: builder.lacks_tangents,
            has_second_uvs: !builder.lacks_second_uvs,
            has_colours: !builder.lacks_colours,
        });
    }
    if parts.iter().all(|part| part.mesh.is_empty()) {
        return Err(SourceProblem::NothingToDraw);
    }
    parts.retain(|part| !part.mesh.is_empty());
    Ok(SourceModel {
        parts,
        hulls,
        textures: reading.textures,
        dependencies: reading.dependencies,
        warnings: reading.warnings,
    })
}

/// Reads the text of a glTF file and checks that everything it names
/// exists, so that nothing read from it afterwards can be missing.
fn parse(bytes: &[u8]) -> Result<(Document, Option<Vec<u8>>), SourceProblem> {
    let not_gltf = |error: gltf::Error| SourceProblem::NotGltf(error.to_string());
    let Gltf { document, blob } = Gltf::from_slice_without_validation(bytes).map_err(not_gltf)?;
    // The library's own checks read the positions of each mesh before
    // checking that they exist, and panic when they do not (gltf-json
    // 1.4.1): that one check is made here first.
    let root = document.as_json();
    let names_missing_data = root
        .meshes
        .iter()
        .flat_map(|mesh| &mesh.primitives)
        .flat_map(|primitive| primitive.attributes.values())
        .any(|accessor| accessor.value() >= root.accessors.len());
    if names_missing_data {
        return Err(SourceProblem::NotGltf(
            "a mesh names data the file does not hold".to_owned(),
        ));
    }
    let document = Document::from_json(document.into_json()).map_err(not_gltf)?;
    Ok((document, blob))
}

/// The name of a material in the engine: its name in Blender.
fn material_name(material: Option<&Material<'_>>) -> Result<String, SourceProblem> {
    let name = material
        .and_then(Material::name)
        .unwrap_or(DEFAULT_MATERIAL);
    match file_name_problem(name) {
        Some(reason) => Err(SourceProblem::MaterialName {
            name: name.to_owned(),
            reason,
        }),
        None => Ok(name.to_owned()),
    }
}

/// The texture a material slot reads, its set of texture coordinates and
/// whether it is moved, turned or scaled.
fn info(info: Option<gltf::texture::Info<'_>>) -> Option<(gltf::Texture<'_>, u32, bool)> {
    info.map(|info| {
        let is_moved = info.texture_transform().is_some();
        (info.texture(), info.tex_coord(), is_moved)
    })
}

/// A JSON value as a number, when it is one.
fn number(value: &Value) -> Option<f32> {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "glTF numbers are single precision"
    )]
    value.as_f64().map(|number| number as f32)
}

/// A number of the object of a glTF extension, when it holds one.
fn extension_number(extension: Option<&Value>, field: &str) -> Option<f32> {
    extension
        .and_then(|object| object.get(field))
        .and_then(number)
}

/// A colour of the object of a glTF extension, when it holds three
/// numbers.
fn extension_colour(extension: Option<&Value>, field: &str) -> Option<Vec3> {
    let channels: Vec<f32> = extension
        .and_then(|object| object.get(field))
        .and_then(Value::as_array)?
        .iter()
        .map(number)
        .collect::<Option<_>>()?;
    <[f32; 3]>::try_from(channels).ok().map(Vec3::from_array)
}

/// The texture the object of a glTF extension names in `field`, with its
/// set of texture coordinates: what `info` gives for a texture of the
/// format itself. None when it names none or a texture the file does not
/// hold.
fn extension_texture<'a>(
    document: &'a Document,
    extension: Option<&Value>,
    field: &str,
) -> Option<(gltf::Texture<'a>, u32, bool)> {
    let reference = extension.and_then(|object| object.get(field))?;
    let index = reference.get("index").and_then(Value::as_u64)?;
    let texture = document.textures().nth(usize::try_from(index).ok()?)?;
    let uv = reference
        .get("texCoord")
        .and_then(Value::as_u64)
        .and_then(|uv| u32::try_from(uv).ok())
        .unwrap_or_default();
    Some((texture, uv, false))
}

/// A colour whose every channel is finite, its negative channels raised
/// to zero; none when one is not finite.
fn finite_colour(colour: Vec4) -> Option<Vec4> {
    colour.is_finite().then(|| colour.max(Vec4::ZERO))
}

/// A number from 0 to 1, when it is given and finite.
fn finite_in_unit(value: Option<f32>) -> Option<f32> {
    value
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(0.0, 1.0))
}

/// The convex volume of a collision object of the file, in the engine's
/// space.
fn collision_hull(
    mesh: &gltf::Mesh<'_>,
    node_name: &str,
    buffers: &Buffers<'_>,
    placement: &Placement,
) -> Result<Hull, SourceProblem> {
    let mut corners = Vec::new();
    for primitive in mesh.primitives() {
        Triangles::read(&primitive, buffers, mesh.name().unwrap_or_default())?
            .placed_into(placement, &mut corners);
    }
    Hull::of(&corners).ok_or_else(|| SourceProblem::FlatVolume(node_name.to_owned()))
}

/// Every node of the scene of a file with what takes its own space to the
/// engine's.
fn placed_nodes(document: &Document) -> Result<Vec<(Node<'_>, Mat4)>, SourceProblem> {
    let scene = document
        .default_scene()
        .or_else(|| document.scenes().next())
        .ok_or(SourceProblem::NoScene)?;
    let node_count = document.nodes().len();
    let mut placed = Vec::with_capacity(node_count);
    let mut to_visit: Vec<(Node<'_>, Mat4)> =
        scene.nodes().map(|node| (node, ENGINE_FROM_GLTF)).collect();
    while let Some((node, world_from_parent)) = to_visit.pop() {
        // In a tree every node is reached once. Reaching more nodes than
        // there are means a loop or a shared child, which would never end
        // or would grow without bound.
        if placed.len() >= node_count {
            return Err(SourceProblem::NotATree);
        }
        let world_from_node =
            world_from_parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        to_visit.extend(node.children().map(|child| (child, world_from_node)));
        placed.push((node, world_from_node));
    }
    // Nodes were taken from the end of the list: put them back in the
    // order of the file, so that importing twice gives the same model.
    placed.sort_by_key(|(node, _)| node.index());
    Ok(placed)
}

/// How the vertices of a node are taken to the engine's space.
struct Placement {
    world_from_node: Mat4,
    /// Takes normals along: the inverse transpose, so that they stay
    /// perpendicular to surfaces that are stretched.
    normal_matrix: Mat3,
    /// Whether the node mirrors what it holds, which turns triangles
    /// inside out unless their corners are swapped back.
    is_mirrored: bool,
}

impl Placement {
    /// None when the node flattens what it holds, or is placed by numbers
    /// that are not finite.
    fn new(world_from_node: Mat4) -> Option<Self> {
        let linear = Mat3::from_mat4(world_from_node);
        let determinant = linear.determinant();
        (world_from_node.is_finite() && determinant.is_normal()).then(|| Self {
            world_from_node,
            normal_matrix: linear.inverse().transpose(),
            is_mirrored: determinant < 0.0,
        })
    }
}

/// The triangles of one primitive of a glTF mesh, as the file gives them.
struct Triangles {
    positions: Vec<Vec3>,
    /// One per position, when the file has them.
    normals: Option<Vec<Vec3>>,
    /// One per position, when the file has them.
    uvs: Option<Vec<Vec2>>,
    /// One per position, when the file has them: the direction along the
    /// surface, then the sign of the third axis.
    tangents: Option<Vec<Vec4>>,
    /// The second texture coordinates, one per position, when the file has
    /// them.
    second_uvs: Option<Vec<Vec2>>,
    /// The colour painted on the vertices, linear with its alpha, when the
    /// file has one.
    colours: Option<Vec<Vec4>>,
    /// Triplets of places in `positions`.
    indices: Vec<u32>,
}

impl Triangles {
    fn read(
        primitive: &Primitive<'_>,
        buffers: &Buffers<'_>,
        mesh: &str,
    ) -> Result<Self, SourceProblem> {
        let problem = |what: &'static str| {
            move |reason: &'static str| SourceProblem::Data {
                mesh: mesh.to_owned(),
                what,
                reason,
            }
        };
        if primitive.mode() != Mode::Triangles {
            return Err(SourceProblem::NotTriangles(mesh.to_owned()));
        }
        let positions_accessor = primitive
            .get(&Semantic::Positions)
            .ok_or_else(|| SourceProblem::NoPositions(mesh.to_owned()))?;
        let positions: Vec<Vec3> = buffers
            .vectors(&positions_accessor)
            .map_err(problem("positions"))?;
        let normals = primitive
            .get(&Semantic::Normals)
            .map(|accessor| buffers.vectors::<3, Vec3>(&accessor))
            .transpose()
            .map_err(problem("normals"))?;
        let uvs = primitive
            .get(&Semantic::TexCoords(0))
            .map(|accessor| buffers.vectors::<2, Vec2>(&accessor))
            .transpose()
            .map_err(problem("texture coordinates"))?;
        let tangents = primitive
            .get(&Semantic::Tangents)
            .map(|accessor| buffers.vectors::<4, Vec4>(&accessor))
            .transpose()
            .map_err(problem("tangents"))?;
        let second_uvs = primitive
            .get(&Semantic::TexCoords(SECOND_UV_SET))
            .map(|accessor| buffers.vectors::<2, Vec2>(&accessor))
            .transpose()
            .map_err(problem("second texture coordinates"))?;
        let colours = primitive
            .get(&Semantic::Colors(0))
            .map(|accessor| match accessor.dimensions() {
                Dimensions::Vec3 => buffers.vectors::<3, Vec3>(&accessor).map(|colours| {
                    colours
                        .into_iter()
                        .map(|colour| colour.extend(1.0))
                        .collect()
                }),
                _ => buffers.vectors::<4, Vec4>(&accessor),
            })
            .transpose()
            .map_err(problem("vertex colours"))?;
        let has_one_per_position =
            |count: Option<usize>| count.is_none_or(|count| count == positions.len());
        for (what, count) in [
            ("normals", normals.as_ref().map(Vec::len)),
            ("texture coordinates", uvs.as_ref().map(Vec::len)),
            ("tangents", tangents.as_ref().map(Vec::len)),
            (
                "second texture coordinates",
                second_uvs.as_ref().map(Vec::len),
            ),
            ("vertex colours", colours.as_ref().map(Vec::len)),
        ] {
            if !has_one_per_position(count) {
                return Err(problem(what)("there is not one per position"));
            }
        }
        let position_count = u32::try_from(positions.len())
            .map_err(|_| problem("positions")("there are too many"))?;
        let indices = match primitive.indices() {
            Some(accessor) => buffers.indices(&accessor).map_err(problem("indices"))?,
            None => (0..position_count).collect(),
        };
        if !indices.len().is_multiple_of(TRIANGLE_CORNERS) {
            return Err(problem("indices")("they do not make whole triangles"));
        }
        if indices.iter().any(|index| *index >= position_count) {
            return Err(problem("indices")(
                "one names a vertex the mesh does not have",
            ));
        }
        Ok(Self {
            positions,
            normals,
            uvs,
            tangents,
            second_uvs,
            colours,
            indices,
        })
    }

    /// Adds the corners of each triangle, placed in the engine's space.
    fn placed_into(&self, placement: &Placement, corners: &mut Vec<[Vec3; TRIANGLE_CORNERS]>) {
        let placed = |index: &u32| {
            self.positions
                .get(*index as usize)
                .map(|position| placement.world_from_node.transform_point3(*position))
        };
        corners.extend(
            self.indices
                .chunks_exact(TRIANGLE_CORNERS)
                .filter_map(|triangle| {
                    Some([
                        placed(triangle.first()?)?,
                        placed(triangle.get(1)?)?,
                        placed(triangle.get(2)?)?,
                    ])
                }),
        );
    }
}

/// The triangles gathered so far for one material.
#[derive(Default)]
struct PartBuilder {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    /// Whether some of the triangles came without tangents, which are then
    /// worked out for the whole part.
    lacks_tangents: bool,
    /// Whether some of the triangles came without second texture
    /// coordinates, which then repeat the first.
    lacks_second_uvs: bool,
    /// Whether some of the triangles came without colours, which are then
    /// white.
    lacks_colours: bool,
}

impl PartBuilder {
    /// Adds triangles, placed in the engine's space.
    fn push(&mut self, triangles: &Triangles, placement: &Placement) -> Result<(), InvalidMesh> {
        let place = |index: u32| triangles.positions.get(index as usize).copied();
        let moved = |position: Vec3| placement.world_from_node.transform_point3(position);
        let of = |values: &Option<Vec<Vec2>>, index: u32| {
            values
                .as_ref()
                .and_then(|values| values.get(index as usize).copied())
        };
        let uv_of = |index: u32| of(&triangles.uvs, index).unwrap_or(Vec2::ZERO);
        let corner = |position: Vec3, normal: Vec3, index: u32| {
            let uv = uv_of(index);
            let tangent = triangles
                .tangents
                .as_ref()
                .and_then(|tangents| tangents.get(index as usize))
                .map_or(Vec4::ZERO, |tangent| {
                    // A tangent goes along the surface: it is stretched as
                    // positions are. A mirror turns the third axis around.
                    let along = placement
                        .world_from_node
                        .transform_vector3(tangent.truncate())
                        .normalize_or_zero();
                    let sign = if placement.is_mirrored {
                        -tangent.w
                    } else {
                        tangent.w
                    };
                    along.extend(sign)
                });
            Vertex {
                uv1: of(&triangles.second_uvs, index).unwrap_or(uv).to_array(),
                colour: triangles
                    .colours
                    .as_ref()
                    .and_then(|colours| colours.get(index as usize))
                    .map_or(UNPAINTED, Vec4::to_array),
                ..Vertex::new(position, normal, uv, tangent)
            }
        };
        self.lacks_second_uvs |= triangles.second_uvs.is_none();
        self.lacks_colours |= triangles.colours.is_none();
        let corners = triangles
            .indices
            .chunks_exact(TRIANGLE_CORNERS)
            .map(|corners| {
                if placement.is_mirrored {
                    [corners[0], corners[2], corners[1]]
                } else {
                    [corners[0], corners[1], corners[2]]
                }
            });
        let Some(normals) = &triangles.normals else {
            // Without normals the format asks for flat shading, and for
            // the tangents to be worked out: each triangle gets corners of
            // its own, facing the way it does.
            self.lacks_tangents = true;
            for [a, b, c] in corners {
                let (Some(a_at), Some(b_at), Some(c_at)) = (place(a), place(b), place(c)) else {
                    return Err(InvalidMesh::UnknownVertex);
                };
                let (a_at, b_at, c_at) = (moved(a_at), moved(b_at), moved(c_at));
                let normal = (b_at - a_at).cross(c_at - a_at).normalize_or_zero();
                let first = self.next_index()?;
                for (position, index) in [(a_at, a), (b_at, b), (c_at, c)] {
                    self.vertices.push(corner(position, normal, index));
                }
                self.next_index()?;
                self.indices.extend([first, first + 1, first + 2]);
            }
            return Ok(());
        };
        self.lacks_tangents |= triangles.tangents.is_none();
        let first = self.next_index()?;
        for ((position, normal), index) in triangles.positions.iter().zip(normals).zip(0..) {
            let normal = (placement.normal_matrix * *normal).normalize_or_zero();
            self.vertices.push(corner(moved(*position), normal, index));
        }
        self.next_index()?;
        self.indices
            .extend(corners.flatten().map(|index| first + index));
        Ok(())
    }

    /// The index the next vertex will have.
    fn next_index(&self) -> Result<u32, InvalidMesh> {
        u32::try_from(self.vertices.len()).map_err(|_| InvalidMesh::TooLarge)
    }
}

/// The bytes of every buffer of a glTF file.
struct Buffers<'a>(Vec<Cow<'a, [u8]>>);

impl Buffers<'_> {
    /// The bytes of a buffer view.
    fn view(&self, view: &buffer::View<'_>) -> Result<&[u8], &'static str> {
        let buffer = self
            .0
            .get(view.buffer().index())
            .ok_or("it names a buffer the file does not have")?;
        view.offset()
            .checked_add(view.length())
            .and_then(|end| buffer.get(view.offset()..end))
            .ok_or("it lies outside its buffer")
    }

    /// The bytes of each element of an accessor.
    fn elements(&self, accessor: &Accessor<'_>) -> Result<Vec<&[u8]>, &'static str> {
        if accessor.sparse().is_some() {
            return Err("sparse data is not read");
        }
        let view = accessor.view().ok_or("it has no data")?;
        let bytes = self.view(&view)?;
        let size = accessor.size();
        let stride = view.stride().unwrap_or(size);
        if stride < size || size == 0 {
            return Err("its elements overlap");
        }
        (0..accessor.count())
            .map(|place| {
                let start = place.checked_mul(stride)?.checked_add(accessor.offset())?;
                bytes.get(start..start.checked_add(size)?)
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("it lies outside its buffer")
    }

    /// The elements of an accessor as vectors of `N` finite numbers.
    /// Texture coordinates and colours may be stored as whole numbers that
    /// stand for zero to one.
    fn vectors<const N: usize, V: From<[f32; N]>>(
        &self,
        accessor: &Accessor<'_>,
    ) -> Result<Vec<V>, &'static str> {
        let dimensions = match N {
            2 => Dimensions::Vec2,
            3 => Dimensions::Vec3,
            _ => Dimensions::Vec4,
        };
        if accessor.dimensions() != dimensions {
            return Err("it does not hold vectors of the expected size");
        }
        let component: fn(&[u8]) -> Option<f32> =
            match (accessor.data_type(), accessor.normalized()) {
                (DataType::F32, _) => |bytes| Some(f32::from_le_bytes(bytes.try_into().ok()?)),
                (DataType::U8, true) => {
                    |bytes| Some(f32::from(*bytes.first()?) / f32::from(u8::MAX))
                }
                (DataType::U16, true) => |bytes| {
                    Some(
                        f32::from(u16::from_le_bytes(bytes.try_into().ok()?)) / f32::from(u16::MAX),
                    )
                },
                _ => return Err("its numbers are of a kind that is not read"),
            };
        let component_size = accessor.size() / N;
        self.elements(accessor)?
            .into_iter()
            .map(|element| {
                let mut vector = [0.0; N];
                for (value, bytes) in vector.iter_mut().zip(element.chunks_exact(component_size)) {
                    *value = component(bytes).filter(|value| value.is_finite())?;
                }
                Some(V::from(vector))
            })
            .collect::<Option<Vec<V>>>()
            .ok_or("it holds a number that is not finite")
    }

    /// The elements of an accessor as indices.
    fn indices(&self, accessor: &Accessor<'_>) -> Result<Vec<u32>, &'static str> {
        if accessor.dimensions() != Dimensions::Scalar {
            return Err("they are not single numbers");
        }
        let index: fn(&[u8]) -> Option<u32> = match accessor.data_type() {
            DataType::U8 => |bytes| bytes.first().copied().map(u32::from),
            DataType::U16 => |bytes| Some(u32::from(u16::from_le_bytes(bytes.try_into().ok()?))),
            DataType::U32 => |bytes| Some(u32::from_le_bytes(bytes.try_into().ok()?)),
            _ => return Err("they are of a kind that is not read"),
        };
        self.elements(accessor)?
            .into_iter()
            .map(index)
            .collect::<Option<Vec<u32>>>()
            .ok_or("they are cut short")
    }
}

/// What reading a glTF file gathers besides its triangles.
struct Reading<'a> {
    content: &'a Path,
    source: &'a ContentPath,
    dependencies: Vec<Dependency>,
    textures: Vec<(Fingerprint, Vec<u8>)>,
    warnings: Vec<String>,
}

impl Reading<'_> {
    /// The file of the content a glTF file refers to, by a reference
    /// relative to itself in which special characters may be encoded.
    fn referred(&self, reference: &str) -> Result<ContentPath, SourceProblem> {
        if reference.starts_with(EMBEDDED_PREFIX) {
            return Err(SourceProblem::Embedded);
        }
        let outside = || SourceProblem::OutsideContent(reference.to_owned());
        let decoded = percent_decoded(reference).ok_or_else(outside)?;
        self.source.sibling(&decoded).map_err(|_| outside())
    }

    /// Reads a file of the content a glTF file refers to, and notes that
    /// the model depends on it. None when the content holds no such file.
    fn read_referred(&mut self, file: &ContentPath) -> Result<Option<Vec<u8>>, String> {
        let bytes = match file.locate(self.content) {
            Ok(path) => Some(fs::read(path).map_err(|error| error.to_string())?),
            Err(LocateError::Missing) => None,
            Err(error) => return Err(error.to_string()),
        };
        if !self.dependencies.iter().any(|known| known.file == *file) {
            self.dependencies.push(Dependency {
                file: file.clone(),
                reading: DependencyReading::Whole,
                fingerprint: bytes.as_deref().map(Fingerprint::of),
            });
        }
        Ok(bytes)
    }

    /// Reads every buffer of the file: the binary part of a `.glb`, or
    /// the files a `.gltf` names.
    fn buffers<'b>(
        &mut self,
        document: &Document,
        blob: Option<&'b [u8]>,
    ) -> Result<Buffers<'b>, SourceProblem> {
        let mut buffers = Vec::new();
        for buffer in document.buffers() {
            let bytes = match buffer.source() {
                buffer::Source::Bin => Cow::Borrowed(blob.ok_or(SourceProblem::NoBinaryPart)?),
                buffer::Source::Uri(reference) => {
                    let file = self.referred(reference)?;
                    let missing = |reason: String| SourceProblem::MissingBuffer {
                        file: file.to_string(),
                        reason,
                    };
                    let bytes = self
                        .read_referred(&file)
                        .map_err(missing)?
                        .ok_or_else(|| missing(LocateError::Missing.to_string()))?;
                    Cow::Owned(bytes)
                }
            };
            if bytes.len() < buffer.length() {
                return Err(SourceProblem::NotGltf(
                    "a buffer is shorter than the file says".to_owned(),
                ));
            }
            buffers.push(bytes);
        }
        Ok(Buffers(buffers))
    }

    /// The material as the file describes it. `known` remembers the
    /// images already looked at, so that each is read and reported once.
    fn material_of(
        &mut self,
        material: &Material<'_>,
        document: &Document,
        buffers: &Buffers<'_>,
        known: &mut BTreeMap<usize, Fingerprint>,
    ) -> Result<GltfMaterial, SourceProblem> {
        let name = material.name().unwrap_or(DEFAULT_MATERIAL);
        let pbr = material.pbr_metallic_roughness();
        let extensions = material.extensions();
        let extension = |extension: &str| extensions.and_then(|all| all.get(extension));
        let transmission = extension(TRANSMISSION_EXTENSION);
        let diffuse_transmission = extension(DIFFUSE_TRANSMISSION_EXTENSION);
        self.note_unread_extensions(
            name,
            transmission,
            diffuse_transmission,
            extension(VOLUME_EXTENSION),
        );
        let diffuse_transmission_info =
            self.diffuse_transmission_map(name, document, diffuse_transmission);
        let mut slot = |texture: Option<(gltf::Texture<'_>, u32, bool)>, map: &str| {
            texture
                .map(|(texture, uv, is_moved)| {
                    if is_moved {
                        self.warnings.push(format!(
                            "the material \"{name}\" moves, turns or scales its {map} (a \
                             Mapping node in Blender), which is not read: the texture shows as \
                             its UV map places it"
                        ));
                    }
                    self.image_of(&texture, uv, name, map, buffers, known)
                })
                .transpose()
        };
        let base_colour_texture = slot(info(pbr.base_color_texture()), "base colour")?;
        let metal_roughness_texture = slot(
            info(pbr.metallic_roughness_texture()),
            "metal and roughness map",
        )?;
        let normal = material.normal_texture();
        let normal_texture = slot(
            normal
                .as_ref()
                .map(|normal| (normal.texture(), normal.tex_coord(), false)),
            "normal map",
        )?;
        let occlusion = material.occlusion_texture();
        let occlusion_texture = slot(
            occlusion
                .as_ref()
                .map(|occlusion| (occlusion.texture(), occlusion.tex_coord(), false)),
            "occlusion map",
        )?;
        let emissive_texture = slot(info(material.emissive_texture()), "emissive map")?;
        let diffuse_transmission_texture =
            slot(diffuse_transmission_info, "diffuse transmission map")?;
        let strength = material.emissive_strength().unwrap_or(1.0);
        let alpha = match material.alpha_mode() {
            gltf::material::AlphaMode::Opaque => AlphaMode::Opaque,
            gltf::material::AlphaMode::Mask => AlphaMode::Mask(
                finite_in_unit(material.alpha_cutoff()).unwrap_or(DEFAULT_CUTOUT_THRESHOLD),
            ),
            gltf::material::AlphaMode::Blend => AlphaMode::Blend,
        };
        let defaults = GltfMaterial::default();
        Ok(GltfMaterial {
            base_colour: finite_colour(Vec4::from_array(pbr.base_color_factor()))
                .unwrap_or(defaults.base_colour),
            base_colour_texture,
            normal_texture,
            normal_scale: normal
                .map(|normal| normal.scale())
                .filter(|scale| scale.is_finite())
                .unwrap_or(defaults.normal_scale),
            occlusion_texture,
            occlusion_strength: finite_in_unit(occlusion.map(|occlusion| occlusion.strength()))
                .unwrap_or(defaults.occlusion_strength),
            metal_roughness_texture,
            metal: finite_in_unit(Some(pbr.metallic_factor())).unwrap_or(defaults.metal),
            roughness: finite_in_unit(Some(pbr.roughness_factor())).unwrap_or(defaults.roughness),
            emissive_texture,
            emissive: finite_colour(
                (Vec3::from_array(material.emissive_factor()) * strength).extend(1.0),
            )
            .map_or(defaults.emissive, Vec4::truncate),
            alpha,
            double_sided: material.double_sided(),
            transmission: finite_in_unit(extension_number(transmission, "transmissionFactor"))
                .unwrap_or(DEFAULT_TRANSMISSION),
            diffuse_transmission: finite_in_unit(extension_number(
                diffuse_transmission,
                "diffuseTransmissionFactor",
            ))
            .unwrap_or(DEFAULT_DIFFUSE_TRANSMISSION),
            diffuse_transmission_colour: finite_colour(
                extension_colour(diffuse_transmission, "diffuseTransmissionColorFactor")
                    .unwrap_or(Vec3::from_array(DEFAULT_DIFFUSE_TRANSMISSION_COLOUR))
                    .extend(1.0),
            )
            .map_or(defaults.diffuse_transmission_colour, Vec4::truncate),
            diffuse_transmission_texture,
        })
    }

    /// Warns of what the light-through extensions of a material hold and
    /// the engine does not read: maps of transmission and a volume.
    fn note_unread_extensions(
        &mut self,
        name: &str,
        transmission: Option<&Value>,
        diffuse_transmission: Option<&Value>,
        volume: Option<&Value>,
    ) {
        for (unread, what) in [
            (
                transmission.and_then(|object| object.get("transmissionTexture")),
                "its transmission from a map, which is not read: its transmission factor \
                 applies everywhere",
            ),
            (
                diffuse_transmission.and_then(|object| object.get("diffuseTransmissionTexture")),
                "its diffuse transmission from a map, which is not read: its factor applies \
                 everywhere",
            ),
            (
                volume,
                "a volume, which is not read: the glass is drawn as a thin pane, without the \
                 colour it takes through its thickness",
            ),
        ] {
            if unread.is_some() {
                self.warnings
                    .push(format!("the material \"{name}\" is exported with {what}"));
            }
        }
    }

    /// The map of the colour of the light a material lets through its
    /// leaves, with a warning when the file names one it does not hold.
    fn diffuse_transmission_map<'a>(
        &mut self,
        name: &str,
        document: &'a Document,
        diffuse_transmission: Option<&Value>,
    ) -> Option<(gltf::Texture<'a>, u32, bool)> {
        const FIELD: &str = "diffuseTransmissionColorTexture";
        let map = extension_texture(document, diffuse_transmission, FIELD);
        let is_named = diffuse_transmission
            .and_then(|object| object.get(FIELD))
            .is_some();
        if is_named && map.is_none() {
            self.warnings.push(format!(
                "the material \"{name}\" names a diffuse transmission map the file does not \
                 hold: {UNUSABLE_CONSEQUENCE}"
            ));
        }
        map
    }

    /// The image a texture of a material reads through the set of texture
    /// coordinates `uv`, reading it the first time it is met.
    fn image_of(
        &mut self,
        texture: &gltf::Texture<'_>,
        uv: u32,
        material: &str,
        map: &str,
        buffers: &Buffers<'_>,
        known: &mut BTreeMap<usize, Fingerprint>,
    ) -> Result<SourceTexture, SourceProblem> {
        if uv > SECOND_UV_SET {
            self.warnings.push(format!(
                "the material \"{material}\" reads its {map} through UV map {uv}, but only the \
                 first two are read: {UNUSABLE_CONSEQUENCE}"
            ));
            return Ok(SourceTexture::Unusable);
        }
        let image = texture.source();
        if let Some(fingerprint) = known.get(&image.index()) {
            return Ok(SourceTexture::Image {
                image: *fingerprint,
                uv,
            });
        }
        let (label, bytes) = match image.source() {
            image::Source::View { view, .. } => (
                format!("the texture \"{}\"", image.name().unwrap_or_default()),
                buffers
                    .view(&view)
                    .map(<[u8]>::to_vec)
                    .map_err(str::to_owned),
            ),
            image::Source::Uri { uri, .. } => {
                let file = self.referred(uri)?;
                let bytes = self
                    .read_referred(&file)
                    .and_then(|bytes| bytes.ok_or_else(|| LocateError::Missing.to_string()));
                (format!("the texture {file}"), bytes)
            }
        };
        let decoded = bytes.and_then(|bytes| match decode_png(&bytes) {
            Ok(_) => Ok(bytes),
            Err(error @ TextureError::NotPng) => Err(format!(
                "{error}: in Blender's glTF export, set Material > Images to \"Automatic\" \
                 with a PNG image, or convert the image to PNG"
            )),
            Err(error) => Err(error.to_string()),
        });
        match decoded {
            Ok(bytes) => {
                let fingerprint = Fingerprint::of(&bytes);
                if !self.textures.iter().any(|(known, _)| *known == fingerprint) {
                    self.textures.push((fingerprint, bytes));
                }
                known.insert(image.index(), fingerprint);
                Ok(SourceTexture::Image {
                    image: fingerprint,
                    uv,
                })
            }
            Err(reason) => {
                self.warnings.push(format!(
                    "{label} cannot be used ({reason}): {UNUSABLE_CONSEQUENCE}"
                ));
                Ok(SourceTexture::Unusable)
            }
        }
    }
}

/// A reference of a glTF file with its encoded bytes decoded: `%20`
/// becomes a space. None when the result is not text.
fn percent_decoded(reference: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(reference.len());
    let mut rest = reference.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        let encoded = (char::from(*first) == PERCENT)
            .then(|| after.get(..2))
            .flatten()
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        if let Some(byte) = encoded {
            bytes.push(byte);
            rest = &after[2..];
        } else {
            bytes.push(*first);
            rest = after;
        }
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoded_characters_of_a_reference_are_decoded() {
        assert_eq!(
            percent_decoded("wall%2001.bin").as_deref(),
            Some("wall 01.bin")
        );
        assert_eq!(
            percent_decoded("b%C3%A9ton.png").as_deref(),
            Some("béton.png")
        );
        assert_eq!(percent_decoded("100%.png").as_deref(), Some("100%.png"));
        assert_eq!(percent_decoded("%zz.png").as_deref(), Some("%zz.png"));
        assert_eq!(percent_decoded("%ff.png"), None);
    }

    #[test]
    fn gltf_axes_become_the_axes_of_blender() {
        // Blender exports its +Z, up, as glTF's +Y, and its +Y, forward, as
        // glTF's -Z.
        let up = ENGINE_FROM_GLTF.transform_point3(Vec3::Y);
        let forward = ENGINE_FROM_GLTF.transform_point3(Vec3::NEG_Z);
        assert_eq!((up, forward), (Vec3::Z, Vec3::Y));
        assert_eq!(ENGINE_FROM_GLTF.transform_point3(Vec3::X), Vec3::X);
        // A turn, not a mirror: triangles keep facing out.
        assert!(Mat3::from_mat4(ENGINE_FROM_GLTF).determinant() > 0.0);
    }
}
