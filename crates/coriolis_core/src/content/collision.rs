//! What a model is collided against, and the file of the cache it is
//! kept in.
//!
//! A model keeps two collisions, as in Unreal: a simple one, the convex
//! volumes its file names `UCX_`, and a complex one, the triangles that
//! are drawn. Its settings say, for each channel, whether the model blocks
//! or is ignored. A dedicated server reads nothing else of a model, but
//! whether it may stop being drawn when small and far, which is the same
//! for every player.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::bytes::{ByteError, ByteReader, ByteWriter};
use crate::content::{
    CacheKind, ContentFolders, ContentPath, ContentProblem, Dependency, Disappearance,
    FileFingerprints, LocateError, MapEntry, MaterialFiles, ModelSettings, find_model_source,
    read_cache_file, read_map,
};
use crate::fingerprint::Fingerprint;
use crate::math::{Mat4, Vec3};

/// The folder of the cache that mirrors the paths of the models.
pub const MODELS_DIRECTORY: &str = "models";

/// The extension of the collision file of a model in the cache.
pub const COLLISION_EXTENSION: &str = "collision";

/// The collision file of a model in the cache. The version changes
/// whenever what import produces does, which makes every model import
/// again.
pub const COLLISION_KIND: CacheKind = CacheKind {
    magic: *b"CORICOLL",
    version: 2,
};

/// Fewest points that enclose a volume.
pub const MIN_HULL_POINTS: usize = 4;

/// Number of corners of a triangle.
const TRIANGLE_CORNERS: usize = 3;

/// Bytes a point takes in a collision file.
const POINT_BYTES: usize = 3 * size_of::<f32>();

/// Bytes a triangle takes in a collision file.
const TRIANGLE_BYTES: usize = TRIANGLE_CORNERS * size_of::<u32>();

/// Fewest bytes a hull takes in a collision file: its count of points.
const HULL_MIN_BYTES: usize = size_of::<u64>();

/// Fewest bytes a run of triangles of one material takes in a collision
/// file: the length of the name and a count.
const MATERIAL_RUN_MIN_BYTES: usize = size_of::<u64>() + size_of::<u32>();

/// How a collision file says that a channel is blocked.
const RESPONSE_BLOCK: u8 = 0;

/// How a collision file says that a channel is ignored.
const RESPONSE_IGNORE: u8 = 1;

/// What a model does to what a channel moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub enum ChannelResponse {
    /// It stops it.
    #[default]
    Block,
    /// It lets it through, as if the model were not there.
    Ignore,
}

/// What a model does on each collision channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CollisionSettings {
    /// Characters. A model that blocks them does so with its `UCX_`
    /// volumes when it has some, else with the triangles that are drawn.
    #[serde(default)]
    pub movement: ChannelResponse,
    /// Projectiles. A model that blocks them does so with the triangles
    /// that are drawn.
    #[serde(default)]
    pub shots: ChannelResponse,
}

/// Reason the collision of a model does not fit together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum InvalidCollision {
    /// A triangle names a vertex the mesh does not have.
    #[error("a triangle names a vertex that does not exist")]
    UnknownVertex,
    /// The runs of triangles per material do not cover the triangles.
    #[error("the materials do not cover the triangles exactly")]
    MaterialsDoNotCover,
    /// A simple volume has too few points to enclose anything.
    #[error("a simple collision volume has fewer than four points")]
    HullTooSmall,
}

/// A run of triangles of a collision mesh that share a material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterialRun {
    /// The name of the material, as in Blender.
    pub material: String,
    /// How many triangles follow each other with that material.
    pub triangle_count: u32,
}

/// The triangles of a model, in its own space, each with its material.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CollisionMesh {
    vertices: Vec<Vec3>,
    triangles: Vec<[u32; TRIANGLE_CORNERS]>,
    materials: Vec<MaterialRun>,
}

impl CollisionMesh {
    /// Puts a mesh together. `materials` gives the material of the
    /// triangles in their order, run after run.
    ///
    /// # Errors
    ///
    /// Fails when a triangle names a vertex that does not exist, or when
    /// the runs do not cover the triangles exactly.
    pub fn new(
        vertices: Vec<Vec3>,
        triangles: Vec<[u32; TRIANGLE_CORNERS]>,
        materials: Vec<MaterialRun>,
    ) -> Result<Self, InvalidCollision> {
        let names_known_vertices = triangles
            .iter()
            .flatten()
            .all(|index| (*index as usize) < vertices.len());
        if !names_known_vertices {
            return Err(InvalidCollision::UnknownVertex);
        }
        let covered: u64 = materials
            .iter()
            .map(|run| u64::from(run.triangle_count))
            .sum();
        if u64::try_from(triangles.len()) != Ok(covered) {
            return Err(InvalidCollision::MaterialsDoNotCover);
        }
        Ok(Self {
            vertices,
            triangles,
            materials,
        })
    }

    /// The corners of the triangles.
    #[must_use]
    pub fn vertices(&self) -> &[Vec3] {
        &self.vertices
    }

    /// The triangles, as places in [`CollisionMesh::vertices`].
    #[must_use]
    pub fn triangles(&self) -> &[[u32; TRIANGLE_CORNERS]] {
        &self.triangles
    }

    /// The material of the triangles in their order, run after run.
    #[must_use]
    pub fn materials(&self) -> &[MaterialRun] {
        &self.materials
    }

    /// The materials worn by a triangle with an edge no other triangle
    /// shares, each once, in the order of the names: the mesh is open
    /// there, a plane or a shell with a hole, and encloses nothing a
    /// thickness could be measured through. Corners at the same place
    /// count as one, however the triangles name them.
    #[must_use]
    pub fn open_materials(&self) -> Vec<&str> {
        let mut places: HashMap<[u32; 3], u32> = HashMap::new();
        let mut welded = |vertex: u32| {
            // Adding zero makes the two zeros one.
            let position = self
                .vertices
                .get(vertex as usize)
                .copied()
                .unwrap_or_default();
            let key = (position + Vec3::ZERO).to_array().map(f32::to_bits);
            let next = u32::try_from(places.len()).unwrap_or(u32::MAX);
            *places.entry(key).or_insert(next)
        };
        let corners: Vec<[u32; TRIANGLE_CORNERS]> = self
            .triangles
            .iter()
            .map(|triangle| triangle.map(&mut welded))
            .collect();
        let edges_of = |triangle: [u32; TRIANGLE_CORNERS]| {
            let [a, b, c] = triangle;
            [(a, b), (b, c), (c, a)]
                .into_iter()
                .filter(|(from, to)| from != to)
                .map(|(from, to)| (from.min(to), from.max(to)))
        };
        let mut uses: HashMap<(u32, u32), u32> = HashMap::new();
        for triangle in &corners {
            for edge in edges_of(*triangle) {
                *uses.entry(edge).or_default() += 1;
            }
        }
        let mut open = BTreeSet::new();
        let mut start = 0;
        for run in &self.materials {
            let end = start + run.triangle_count as usize;
            let worn = corners.get(start..end).unwrap_or_default();
            let is_open = worn
                .iter()
                .any(|triangle| edges_of(*triangle).any(|edge| uses.get(&edge) == Some(&1)));
            if is_open {
                open.insert(run.material.as_str());
            }
            start = end;
        }
        open.into_iter().collect()
    }

    /// Whether the mesh has no triangle.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }
}

/// What stops a character on a model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MovementShape<'a> {
    /// Nothing: characters walk through the model.
    Nothing,
    /// Its simple collision: convex volumes, each given by its points.
    Hulls(&'a [Vec<Vec3>]),
    /// Its complex collision, for want of a simple one.
    Triangles(&'a CollisionMesh),
}

/// Everything a model is collided against, in its own space.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModelCollision {
    hulls: Vec<Vec<Vec3>>,
    mesh: CollisionMesh,
    settings: CollisionSettings,
}

impl ModelCollision {
    /// Puts the collision of a model together: its simple volumes, each
    /// as the points its convex hull encloses, its triangles and its
    /// settings.
    ///
    /// # Errors
    ///
    /// Fails when a volume has fewer than four points.
    pub fn new(
        hulls: Vec<Vec<Vec3>>,
        mesh: CollisionMesh,
        settings: CollisionSettings,
    ) -> Result<Self, InvalidCollision> {
        if hulls.iter().any(|hull| hull.len() < MIN_HULL_POINTS) {
            return Err(InvalidCollision::HullTooSmall);
        }
        Ok(Self {
            hulls,
            mesh,
            settings,
        })
    }

    /// The simple collision volumes, each as the points it encloses.
    #[must_use]
    pub fn hulls(&self) -> &[Vec<Vec3>] {
        &self.hulls
    }

    /// The complex collision: the triangles that are drawn.
    #[must_use]
    pub fn mesh(&self) -> &CollisionMesh {
        &self.mesh
    }

    /// What the model does on each channel.
    #[must_use]
    pub fn settings(&self) -> CollisionSettings {
        self.settings
    }

    /// What stops a character on the model.
    #[must_use]
    pub fn movement_shape(&self) -> MovementShape<'_> {
        match self.settings.movement {
            ChannelResponse::Ignore => MovementShape::Nothing,
            ChannelResponse::Block if !self.hulls.is_empty() => MovementShape::Hulls(&self.hulls),
            ChannelResponse::Block if self.mesh.is_empty() => MovementShape::Nothing,
            ChannelResponse::Block => MovementShape::Triangles(&self.mesh),
        }
    }

    /// The triangles that stop a projectile on the model, when it stops
    /// any.
    #[must_use]
    pub fn shot_mesh(&self) -> Option<&CollisionMesh> {
        (self.settings.shots == ChannelResponse::Block && !self.mesh.is_empty())
            .then_some(&self.mesh)
    }

    /// The body of the collision file of the model.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut writer = ByteWriter::new();
        for response in [self.settings.movement, self.settings.shots] {
            writer.u8(match response {
                ChannelResponse::Block => RESPONSE_BLOCK,
                ChannelResponse::Ignore => RESPONSE_IGNORE,
            });
        }
        writer.count(self.hulls.len());
        for hull in &self.hulls {
            write_points(&mut writer, hull);
        }
        write_points(&mut writer, &self.mesh.vertices);
        writer.count(self.mesh.triangles.len());
        for index in self.mesh.triangles.iter().flatten() {
            writer.u32(*index);
        }
        writer.count(self.mesh.materials.len());
        for run in &self.mesh.materials {
            writer.text(&run.material);
            writer.u32(run.triangle_count);
        }
        writer.into_bytes()
    }

    /// Reads the collision of a model back from the body of a collision
    /// file, checking that everything in it still fits together.
    ///
    /// # Errors
    ///
    /// Fails when the bytes are cut short, hold a number that is not
    /// finite, or describe a collision whose parts do not fit together.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ByteError> {
        let mut reader = ByteReader::new(bytes);
        let mut response = || match reader.u8()? {
            RESPONSE_BLOCK => Ok(ChannelResponse::Block),
            RESPONSE_IGNORE => Ok(ChannelResponse::Ignore),
            _ => Err(ByteError::Invalid("channel response")),
        };
        let settings = CollisionSettings {
            movement: response()?,
            shots: response()?,
        };
        let hull_count = reader.count(HULL_MIN_BYTES)?;
        let mut hulls = Vec::with_capacity(hull_count);
        for _ in 0..hull_count {
            hulls.push(read_points(&mut reader)?);
        }
        let vertices = read_points(&mut reader)?;
        let triangle_count = reader.count(TRIANGLE_BYTES)?;
        let mut triangles = Vec::with_capacity(triangle_count);
        for _ in 0..triangle_count {
            triangles.push([reader.u32()?, reader.u32()?, reader.u32()?]);
        }
        let run_count = reader.count(MATERIAL_RUN_MIN_BYTES)?;
        let mut materials = Vec::with_capacity(run_count);
        for _ in 0..run_count {
            materials.push(MaterialRun {
                material: reader.text()?.to_owned(),
                triangle_count: reader.u32()?,
            });
        }
        reader.finish()?;
        let mesh = CollisionMesh::new(vertices, triangles, materials)
            .map_err(|_| ByteError::Invalid("collision mesh"))?;
        Self::new(hulls, mesh, settings).map_err(|_| ByteError::Invalid("collision volume"))
    }
}

fn write_points(writer: &mut ByteWriter, points: &[Vec3]) {
    writer.count(points.len());
    for point in points {
        writer.vec3(*point);
    }
}

fn read_points(reader: &mut ByteReader<'_>) -> Result<Vec<Vec3>, ByteError> {
    let count = reader.count(POINT_BYTES)?;
    let mut points = Vec::with_capacity(count);
    for _ in 0..count {
        points.push(reader.vec3()?);
    }
    Ok(points)
}

/// Reason the cache cannot give the collision of a model.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CollisionUnavailable {
    /// The model was never imported.
    #[error("it was never imported")]
    NotImported,
    /// A file the model is made from changed since it was imported.
    #[error("its source changed since it was imported")]
    OutOfDate,
    /// The file of the cache cannot be used.
    #[error("its imported collision cannot be used: {0}")]
    Unusable(String),
}

/// The collision of a model as the cache holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedCollision {
    /// The collision.
    pub collision: ModelCollision,
    /// What tells this version of it from any other: the fingerprint of
    /// its file.
    pub identity: Fingerprint,
    /// The files of the content it was made from.
    pub dependencies: Vec<Dependency>,
}

impl ContentFolders {
    /// Where the collision file of a model is in the cache.
    #[must_use]
    pub fn collision_file(&self, model: &ContentPath) -> PathBuf {
        model
            .with_extension(COLLISION_EXTENSION)
            .under(&self.imported.join(MODELS_DIRECTORY))
    }

    /// Reads the collision of a model from the cache, whatever became of
    /// its source since.
    ///
    /// # Errors
    ///
    /// Fails when the cache does not hold it or holds a file that cannot
    /// be used.
    pub fn cached_collision(
        &self,
        model: &ContentPath,
    ) -> Result<CachedCollision, CollisionUnavailable> {
        let bytes = match fs::read(self.collision_file(model)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(CollisionUnavailable::NotImported);
            }
            Err(error) => return Err(CollisionUnavailable::Unusable(error.to_string())),
        };
        let unusable = |error: &dyn ToString| CollisionUnavailable::Unusable(error.to_string());
        let cached = read_cache_file(&bytes, COLLISION_KIND).map_err(|error| unusable(&error))?;
        Ok(CachedCollision {
            collision: ModelCollision::from_bytes(cached.body).map_err(|error| unusable(&error))?,
            identity: Fingerprint::of(&bytes),
            dependencies: cached.dependencies,
        })
    }

    /// Reads the collision of a model from the cache and checks that it
    /// was imported from the content as it is now. When the content holds
    /// no source at all for the model, as in a delivery, the cache is
    /// trusted.
    ///
    /// # Errors
    ///
    /// Fails when the model was never imported, when its source changed
    /// since, or when the file of the cache cannot be used.
    pub fn current_collision(
        &self,
        model: &ContentPath,
        fingerprints: &mut FileFingerprints,
    ) -> Result<CachedCollision, CollisionUnavailable> {
        let has_source = !matches!(
            find_model_source(&self.content, model),
            Err(LocateError::Missing)
        );
        let cached = match self.cached_collision(model) {
            Err(CollisionUnavailable::Unusable(_)) if has_source => {
                // A file of another version of the engine, or a damaged
                // one, is put right by importing again.
                return Err(CollisionUnavailable::OutOfDate);
            }
            other => other?,
        };
        if has_source && !fingerprints.are_current(&self.content, &cached.dependencies) {
            return Err(CollisionUnavailable::OutOfDate);
        }
        Ok(cached)
    }
}

/// The collision of one model placed in the world.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedCollision {
    /// The model, as its path in the content without extension.
    pub model: ContentPath,
    /// Takes the model's own space to the world.
    pub world_from_local: Mat4,
    /// What the model is collided against.
    pub collision: Arc<ModelCollision>,
    /// What tells this version of the collision from any other.
    pub identity: Fingerprint,
    /// Whether it may stop being drawn when it looks small and far. It
    /// collides all the same, but what each player sees must be the same.
    pub disappears: Disappearance,
}

/// One fingerprint for everything a map adds to what is collided against:
/// it changes when a model is placed, moved or removed, when the
/// collision of a placed model changes, when whether a placed model may
/// stop being drawn changes, and when the file of one of
/// `materials`, those the placed models wear, names another surface type
/// or another thickness. Two programs that find the same one collide
/// against the same thing, and their rounds cross the same matter.
#[must_use]
pub fn scenery_fingerprint(placed: &[PlacedCollision], materials: &MaterialFiles) -> Fingerprint {
    let mut objects: Vec<Fingerprint> = placed
        .iter()
        .map(|object| {
            let mut writer = ByteWriter::new();
            writer.text(object.model.as_str());
            for value in object.world_from_local.to_cols_array() {
                writer.f32(value);
            }
            writer.u64(object.identity.number());
            writer.u8(object.disappears.number());
            Fingerprint::of(writer.as_slice())
        })
        .collect();
    // The order of the files of a map says nothing about the world.
    objects.sort_unstable();
    // A material without a file that can be used has the default type and
    // is solid, whatever the reason: it adds nothing.
    let set = materials.materials.iter().filter_map(|(name, read)| {
        let settings = read.as_ref().ok()?.as_ref()?;
        let mut writer = ByteWriter::new();
        writer.text(name);
        writer.text(&settings.surface);
        writer.bool(settings.sheet_thickness_cm.is_some());
        writer.f32(settings.sheet_thickness_cm.unwrap_or_default());
        Some(Fingerprint::of(writer.as_slice()))
    });
    objects.extend(set);
    Fingerprint::of_all(objects)
}

/// Reads what the map named `map` adds to what is collided against,
/// from the cache alone: nothing is converted.
///
/// # Errors
///
/// Fails with everything that is wrong when a file of the map cannot be
/// read, or when the cache does not hold a model the map places as the
/// content has it now.
pub fn load_map_collisions(
    folders: &ContentFolders,
    map: &str,
) -> Result<Vec<PlacedCollision>, Vec<ContentProblem>> {
    let files = read_map(&folders.content, map);
    let mut problems = files.problems;
    let mut fingerprints = FileFingerprints::default();
    let mut models: HashMap<ContentPath, Option<(Arc<ModelCollision>, Fingerprint)>> =
        HashMap::new();
    let mut settings: HashMap<ContentPath, Option<ModelSettings>> = HashMap::new();
    let mut placed = Vec::with_capacity(files.files.len());
    // A light collides with nothing, whether its file can be read or not.
    for file in files.files.into_iter().filter(|file| !file.places_light) {
        let object = match file.entry {
            Ok(MapEntry::Object(object)) => object,
            Ok(MapEntry::Light(_)) => continue,
            Err(error) => {
                problems.push(ContentProblem::new(file.file.as_str(), &error));
                continue;
            }
        };
        let model = match object.model_path() {
            Ok(model) => model,
            Err(error) => {
                problems.push(ContentProblem::new(file.file.as_str(), &error));
                continue;
            }
        };
        let loaded = models.entry(model.clone()).or_insert_with(|| {
            match folders.current_collision(&model, &mut fingerprints) {
                Ok(cached) => Some((Arc::new(cached.collision), cached.identity)),
                Err(error) => {
                    problems.push(ContentProblem::new(model.as_str(), &error));
                    None
                }
            }
        });
        if let Some((collision, identity)) = loaded {
            let model_settings = settings
                .entry(model.clone())
                .or_insert_with(|| ModelSettings::read(&folders.content, &model));
            placed.push(PlacedCollision {
                disappears: object.disappearance(model_settings.as_ref()),
                model,
                world_from_local: object.world_from_local(),
                collision: Arc::clone(collision),
                identity: *identity,
            });
        }
    }
    if problems.is_empty() {
        Ok(placed)
    } else {
        problems.sort();
        problems.dedup();
        Err(problems)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::MaterialSettings;

    fn tetrahedron() -> Vec<Vec3> {
        vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z]
    }

    fn mesh() -> CollisionMesh {
        let run = |material: &str, triangle_count| MaterialRun {
            material: material.to_owned(),
            triangle_count,
        };
        CollisionMesh::new(
            tetrahedron(),
            vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
            vec![run("wood", 3), run("metal", 1)],
        )
        .unwrap()
    }

    fn collision(settings: CollisionSettings) -> ModelCollision {
        ModelCollision::new(vec![tetrahedron()], mesh(), settings).unwrap()
    }

    #[test]
    fn channels_choose_what_each_one_meets() {
        let both = collision(CollisionSettings::default());
        assert!(matches!(both.movement_shape(), MovementShape::Hulls(hulls) if hulls.len() == 1));
        assert!(both.shot_mesh().is_some());

        let without_volume =
            ModelCollision::new(Vec::new(), mesh(), CollisionSettings::default()).unwrap();
        assert!(matches!(
            without_volume.movement_shape(),
            MovementShape::Triangles(_)
        ));

        let ignored = collision(CollisionSettings {
            movement: ChannelResponse::Ignore,
            shots: ChannelResponse::Ignore,
        });
        assert_eq!(ignored.movement_shape(), MovementShape::Nothing);
        assert!(ignored.shot_mesh().is_none());
    }

    #[test]
    fn what_does_not_fit_together_is_refused() {
        let run = |triangle_count| {
            vec![MaterialRun {
                material: "wood".to_owned(),
                triangle_count,
            }]
        };
        assert_eq!(
            CollisionMesh::new(tetrahedron(), vec![[0, 1, 4]], run(1)).err(),
            Some(InvalidCollision::UnknownVertex)
        );
        assert_eq!(
            CollisionMesh::new(tetrahedron(), vec![[0, 1, 2]], run(2)).err(),
            Some(InvalidCollision::MaterialsDoNotCover)
        );
        assert_eq!(
            ModelCollision::new(
                vec![vec![Vec3::ZERO, Vec3::X, Vec3::Y]],
                mesh(),
                CollisionSettings::default()
            )
            .err(),
            Some(InvalidCollision::HullTooSmall)
        );
    }

    #[test]
    fn a_collision_is_read_back_and_a_cut_one_is_refused() {
        let written = collision(CollisionSettings {
            movement: ChannelResponse::Block,
            shots: ChannelResponse::Ignore,
        });
        let bytes = written.to_bytes();
        assert_eq!(ModelCollision::from_bytes(&bytes).unwrap(), written);
        for length in 0..bytes.len() {
            assert!(
                ModelCollision::from_bytes(&bytes[..length]).is_err(),
                "{length}"
            );
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(ModelCollision::from_bytes(&longer).is_err());
        // The first byte is the response of the movement channel.
        let mut unknown_response = bytes;
        unknown_response[0] = 7;
        assert!(ModelCollision::from_bytes(&unknown_response).is_err());
    }

    #[test]
    fn the_materials_of_an_open_mesh_are_those_with_an_edge_nothing_shares() {
        // A tetrahedron whose faces each name corners of their own, as an
        // exported model does: twelve vertices at four places.
        let places = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
        let faces = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]];
        let vertices: Vec<Vec3> = faces.iter().flatten().map(|place| places[*place]).collect();
        let triangles: Vec<[u32; 3]> = (0..4)
            .map(|face| [0, 1, 2].map(|corner| face * 3 + corner))
            .collect();
        let run = |material: &str, triangle_count: u32| MaterialRun {
            material: material.to_owned(),
            triangle_count,
        };
        let closed = CollisionMesh::new(
            vertices.clone(),
            triangles.clone(),
            vec![run("M_Stone", 3), run("M_Base", 1)],
        )
        .unwrap();
        assert!(closed.open_materials().is_empty());

        // Without its base, the three other faces each have an edge left
        // alone; with a plane beside it, the plane is open and it is not.
        let without_base = CollisionMesh::new(
            vertices.clone(),
            triangles[..3].to_vec(),
            vec![run("M_Stone", 3)],
        )
        .unwrap();
        assert_eq!(without_base.open_materials(), ["M_Stone"]);
        let mut with_plane = vertices;
        with_plane.extend([
            Vec3::splat(5.0),
            Vec3::new(6.0, 5.0, 5.0),
            Vec3::new(5.0, 6.0, 5.0),
        ]);
        let mut all = triangles;
        all.push([12, 13, 14]);
        let beside_a_plane = CollisionMesh::new(
            with_plane,
            all,
            vec![run("M_Stone", 3), run("M_Base", 1), run("M_Plane", 1)],
        )
        .unwrap();
        assert_eq!(beside_a_plane.open_materials(), ["M_Plane"]);
    }

    #[test]
    fn the_fingerprint_of_a_scenery_follows_what_is_placed() {
        let object = |x: f32, identity: &[u8]| PlacedCollision {
            model: ContentPath::new("samples/crate").unwrap(),
            world_from_local: Mat4::from_translation(Vec3::new(x, 0.0, 0.0)),
            collision: Arc::new(collision(CollisionSettings::default())),
            identity: Fingerprint::of(identity),
            disappears: Disappearance::Auto,
        };
        let of =
            |placed: &[PlacedCollision]| scenery_fingerprint(placed, &MaterialFiles::default());
        let scenery = [object(1.0, b"a"), object(2.0, b"a")];
        let same_in_another_order = [object(2.0, b"a"), object(1.0, b"a")];
        assert_eq!(of(&scenery), of(&same_in_another_order));
        let moved = [object(1.0, b"a"), object(2.5, b"a")];
        assert_ne!(of(&scenery), of(&moved));
        let exported_again = [object(1.0, b"a"), object(2.0, b"b")];
        assert_ne!(of(&scenery), of(&exported_again));
        assert_ne!(of(&scenery), of(&scenery[..1]));
        assert_ne!(of(&scenery), of(&[]));
        // What may be left out of the picture must be the same for all.
        for disappears in [Disappearance::Never, Disappearance::Allowed] {
            let taken_over = [
                object(1.0, b"a"),
                PlacedCollision {
                    disappears,
                    ..object(2.0, b"a")
                },
            ];
            assert_ne!(of(&scenery), of(&taken_over));
        }
    }

    #[test]
    fn the_fingerprint_of_a_scenery_follows_what_its_materials_are() {
        use crate::content::{ColourMap, Compression};

        let files = |surface: &str, sheet_thickness_cm: Option<f32>| MaterialFiles {
            materials: vec![
                (
                    "M_Crate".to_owned(),
                    Ok(Some(MaterialSettings {
                        sheet_thickness_cm,
                        ..MaterialSettings::of_surface(surface)
                    })),
                ),
                ("M_Unset".to_owned(), Ok(None)),
            ],
        };
        let of = |materials: &MaterialFiles| scenery_fingerprint(&[], materials);
        let solid_wood = of(&files("wood", None));
        assert_eq!(solid_wood, of(&files("wood", None)));
        // A material that becomes a sheet, a sheet of another thickness
        // and a material of another type are each another scenery.
        let sheet = of(&files("wood", Some(2.0)));
        assert_ne!(solid_wood, sheet);
        assert_ne!(sheet, of(&files("wood", Some(3.0))));
        assert_ne!(solid_wood, of(&files("metal", None)));
        // How a material is drawn is not what is collided against: keeping
        // its texture uncompressed changes nothing.
        let mut uncompressed = files("wood", None);
        if let Ok(Some(settings)) = &mut uncompressed.materials[0].1 {
            settings.base_colour = Some(ColourMap {
                compression: Compression::Uncompressed,
                ..ColourMap::default()
            });
        }
        assert_eq!(solid_wood, of(&uncompressed));
        // A material without a file is what it is with no material at all.
        let unset = MaterialFiles {
            materials: vec![("M_Unset".to_owned(), Ok(None))],
        };
        assert_eq!(of(&unset), of(&MaterialFiles::default()));
        assert_ne!(solid_wood, of(&unset));
    }
}
