//! A model as the engine draws it, and the file of the cache it is kept
//! in.

use coriolis_core::bytes::{ByteError, ByteReader, ByteWriter};
use coriolis_core::content::CacheKind;
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::math::Vec3;
use coriolis_core::mesh::Mesh;
use coriolis_core::mesh::Vertex;
use coriolis_geometry::{
    Cluster, ClusteredMesh, ClusteredMeshParts, DetailedMesh, GeometryError, MAX_DETAIL_LEVELS,
    NormalCone, ReductionSettings, Sphere,
};
use thiserror::Error;

use crate::material::{GltfMaterial, SourceTexture};
use crate::source::SourcePart;

/// The drawing file of a model in the cache. The version changes whenever
/// what import produces does, which makes every model import again.
pub const DRAWING_KIND: CacheKind = CacheKind {
    magic: *b"CORIDRAW",
    version: 6,
};

/// Bytes a vertex takes in a drawing file: position, normal, texture
/// coordinates, tangent, second texture coordinates and colour as 32-bit
/// numbers.
const VERTEX_BYTES: usize = 18 * size_of::<f32>();

/// Bytes a triangle of a cluster takes in a drawing file.
const TRIANGLE_BYTES: usize = 3;

/// Bytes a cluster takes in a drawing file: four counts, a ball and a cone.
const CLUSTER_BYTES: usize = 4 * size_of::<u32>() + 11 * size_of::<f32>();

/// Fewest bytes a part takes in a drawing file.
const PART_MIN_BYTES: usize = size_of::<u64>();

/// Fewest bytes a level of a part takes in a drawing file: its count of
/// vertices.
const LEVEL_MIN_BYTES: usize = size_of::<u64>();

/// Fewest bytes a warning takes in a drawing file: its length.
const WARNING_MIN_BYTES: usize = size_of::<u64>();

/// What a drawing file says of the vertices of a part besides the vertices.
struct PartFlags {
    tangents_computed: bool,
    has_second_uvs: bool,
    has_colours: bool,
}

/// Reason the body of a drawing file cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DrawingError {
    /// The bytes are cut short or hold what a drawing file cannot.
    #[error("{0}")]
    Bytes(#[from] ByteError),
    /// A mesh no longer fits together.
    #[error("{0}")]
    Mesh(#[from] GeometryError),
}

/// The triangles of a model that share a material, with their levels of
/// detail, each cut into clusters.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelPart {
    /// The name of the material, as in Blender.
    pub material: String,
    /// The triangles, in the model's own space, and their lighter levels.
    pub mesh: DetailedMesh,
    /// The material as the glTF file describes it; the content's material
    /// file of the same name is laid over it.
    pub gltf: GltfMaterial,
    /// Whether the tangents of the part were worked out by the engine
    /// rather than exported: a normal map may then show seams.
    pub tangents_computed: bool,
    /// Whether the part has second texture coordinates of its own; without
    /// them a map asking for them reads the first ones.
    pub has_second_uvs: bool,
    /// Whether colours were painted on the vertices of the part; without
    /// them every vertex is white.
    pub has_colours: bool,
}

/// A model as the engine draws it: one part per material.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedModel {
    /// The parts, each drawn as one object.
    pub parts: Vec<ModelPart>,
    /// What did not prevent the import but will look wrong.
    pub warnings: Vec<String>,
}

impl ImportedModel {
    /// Makes the levels of detail of the parts of a model, and cuts each
    /// into clusters.
    pub(crate) fn build(
        parts: Vec<SourcePart>,
        warnings: Vec<String>,
        settings: ReductionSettings,
    ) -> Result<Self, (String, GeometryError)> {
        if parts.is_empty() {
            return Ok(Self {
                parts: Vec::new(),
                warnings,
            });
        }
        let meshes: Vec<Mesh> = parts.iter().map(|part| part.mesh.clone()).collect();
        let detailed = DetailedMesh::build_model(&meshes, settings).map_err(|(place, error)| {
            let material = parts
                .get(place)
                .map_or_else(String::new, |part| part.material.clone());
            (material, error)
        })?;
        let parts = parts
            .into_iter()
            .zip(detailed)
            .map(|(part, mesh)| ModelPart {
                material: part.material,
                mesh,
                gltf: part.gltf,
                tangents_computed: part.tangents_computed,
                has_second_uvs: part.has_second_uvs,
                has_colours: part.has_colours,
            })
            .collect();
        Ok(Self { parts, warnings })
    }

    /// The fingerprints of the textures the model wears, each once.
    #[must_use]
    pub fn textures(&self) -> Vec<Fingerprint> {
        let mut textures: Vec<Fingerprint> = self
            .parts
            .iter()
            .flat_map(|part| part.gltf.textures())
            .filter_map(|texture| match texture {
                Some(SourceTexture::Image { image, .. }) => Some(image),
                Some(SourceTexture::Unusable) | None => None,
            })
            .collect();
        textures.sort_unstable();
        textures.dedup();
        textures
    }

    /// Number of triangles of the full model.
    #[must_use]
    pub fn triangle_count(&self) -> usize {
        self.parts
            .iter()
            .map(|part| part.mesh.full().triangle_count())
            .sum()
    }

    /// Number of levels of detail of the model, the full model included.
    #[must_use]
    pub fn level_count(&self) -> usize {
        self.parts
            .first()
            .map_or(0, |part| part.mesh.errors().len())
    }

    /// The body of the drawing file of the model.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut writer = ByteWriter::new();
        writer.count(self.parts.len());
        for part in &self.parts {
            writer.text(&part.material);
            part.gltf.write(&mut writer);
            writer.bool(part.tangents_computed);
            writer.bool(part.has_second_uvs);
            writer.bool(part.has_colours);
            writer.count(part.mesh.levels().len());
            for level in part.mesh.levels() {
                write_mesh(&mut writer, level);
            }
        }
        // Every part of a model shares its errors, its ball and its size.
        let (errors, bounds, size) = self
            .parts
            .first()
            .map_or((&[][..], NO_BALL, Vec3::ZERO), |part| {
                (part.mesh.errors(), part.mesh.bounds(), part.mesh.size())
            });
        writer.count(errors.len());
        for error in errors {
            writer.f32(*error);
        }
        write_sphere(&mut writer, bounds);
        writer.vec3(size);
        writer.count(self.warnings.len());
        for warning in &self.warnings {
            writer.text(warning);
        }
        writer.into_bytes()
    }

    /// Reads a model back from the body of a drawing file, checking that
    /// everything in it still fits together.
    ///
    /// # Errors
    ///
    /// Fails when the bytes are cut short, hold a number that is not
    /// finite, or describe a mesh whose parts do not fit together.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, DrawingError> {
        let mut reader = ByteReader::new(bytes);
        let part_count = reader.count(PART_MIN_BYTES)?;
        let mut read_parts = Vec::with_capacity(part_count);
        for _ in 0..part_count {
            let material = reader.text()?.to_owned();
            let gltf = GltfMaterial::read(&mut reader)?;
            let flags = PartFlags {
                tangents_computed: reader.bool()?,
                has_second_uvs: reader.bool()?,
                has_colours: reader.bool()?,
            };
            let level_count = reader.count(LEVEL_MIN_BYTES)?;
            if level_count > MAX_DETAIL_LEVELS {
                return Err(ByteError::Invalid("number of levels").into());
            }
            let mut levels = Vec::with_capacity(level_count);
            for _ in 0..level_count {
                levels.push(read_mesh(&mut reader)?);
            }
            read_parts.push((material, levels, gltf, flags));
        }
        let error_count = reader.count(size_of::<f32>())?;
        let mut errors = Vec::with_capacity(error_count);
        for _ in 0..error_count {
            errors.push(reader.f32()?);
        }
        let bounds = read_sphere(&mut reader)?;
        let size = reader.vec3()?;
        let mut parts = Vec::with_capacity(read_parts.len());
        for (material, levels, gltf, flags) in read_parts {
            parts.push(ModelPart {
                material,
                mesh: DetailedMesh::from_parts(levels, errors.clone(), bounds, size)?,
                gltf,
                tangents_computed: flags.tangents_computed,
                has_second_uvs: flags.has_second_uvs,
                has_colours: flags.has_colours,
            });
        }
        let warning_count = reader.count(WARNING_MIN_BYTES)?;
        let mut warnings = Vec::with_capacity(warning_count);
        for _ in 0..warning_count {
            warnings.push(reader.text()?.to_owned());
        }
        reader.finish()?;
        Ok(Self { parts, warnings })
    }
}

/// The ball a drawing file holds for a model without parts.
const NO_BALL: Sphere = Sphere {
    center: Vec3::ZERO,
    radius: 0.0,
};

fn write_sphere(writer: &mut ByteWriter, sphere: Sphere) {
    writer.vec3(sphere.center);
    writer.f32(sphere.radius);
}

fn read_sphere(reader: &mut ByteReader<'_>) -> Result<Sphere, ByteError> {
    Ok(Sphere {
        center: reader.vec3()?,
        radius: reader.f32()?,
    })
}

fn write_mesh(writer: &mut ByteWriter, mesh: &ClusteredMesh) {
    writer.count(mesh.vertices().len());
    for vertex in mesh.vertices() {
        for value in vertex
            .position
            .iter()
            .chain(&vertex.normal)
            .chain(&vertex.uv)
            .chain(&vertex.tangent)
            .chain(&vertex.uv1)
            .chain(&vertex.colour)
        {
            writer.f32(*value);
        }
    }
    writer.count(mesh.cluster_vertices().len());
    for vertex in mesh.cluster_vertices() {
        writer.u32(*vertex);
    }
    writer.count(mesh.cluster_triangles().len());
    for triangle in mesh.cluster_triangles() {
        writer.raw(triangle);
    }
    writer.count(mesh.clusters().len());
    for cluster in mesh.clusters() {
        writer.u32(cluster.first_vertex);
        writer.u32(cluster.vertex_count);
        writer.u32(cluster.first_triangle);
        writer.u32(cluster.triangle_count);
        write_sphere(writer, cluster.bounds);
        writer.vec3(cluster.cone.apex);
        writer.vec3(cluster.cone.axis);
        writer.f32(cluster.cone.cutoff);
    }
    write_sphere(writer, mesh.bounds());
}

fn read_mesh(reader: &mut ByteReader<'_>) -> Result<ClusteredMesh, DrawingError> {
    let vertex_count = reader.count(VERTEX_BYTES)?;
    let mut vertices = Vec::with_capacity(vertex_count);
    for _ in 0..vertex_count {
        vertices.push(Vertex {
            position: reader.vec3()?.to_array(),
            normal: reader.vec3()?.to_array(),
            uv: [reader.f32()?, reader.f32()?],
            tangent: [reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?],
            uv1: [reader.f32()?, reader.f32()?],
            colour: [reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?],
        });
    }
    let cluster_vertex_count = reader.count(size_of::<u32>())?;
    let mut cluster_vertices = Vec::with_capacity(cluster_vertex_count);
    for _ in 0..cluster_vertex_count {
        cluster_vertices.push(reader.u32()?);
    }
    let triangle_count = reader.count(TRIANGLE_BYTES)?;
    let mut cluster_triangles = Vec::with_capacity(triangle_count);
    for _ in 0..triangle_count {
        cluster_triangles.push([reader.u8()?, reader.u8()?, reader.u8()?]);
    }
    let cluster_count = reader.count(CLUSTER_BYTES)?;
    let mut clusters = Vec::with_capacity(cluster_count);
    for _ in 0..cluster_count {
        clusters.push(Cluster {
            first_vertex: reader.u32()?,
            vertex_count: reader.u32()?,
            first_triangle: reader.u32()?,
            triangle_count: reader.u32()?,
            bounds: read_sphere(reader)?,
            cone: NormalCone {
                apex: reader.vec3()?,
                axis: reader.vec3()?,
                cutoff: reader.f32()?,
            },
        });
    }
    let bounds = read_sphere(reader)?;
    Ok(ClusteredMesh::from_parts(ClusteredMeshParts {
        vertices,
        cluster_vertices,
        cluster_triangles,
        clusters,
        bounds,
    })?)
}
