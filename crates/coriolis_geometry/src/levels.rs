//! Levels of detail: lighter versions of a mesh, for when it is far enough
//! that the difference no longer shows.
//!
//! A model is made of parts, one per material. Each part is reduced on its
//! own with its border locked, which keeps both the borders between
//! materials and the open borders of the model where they are: nothing of
//! one material spreads over another, a plane does not shrink, and no gap
//! opens between two pieces that touch. All the parts of a model change
//! level together; a part that cannot be reduced any further stays on its
//! last level while the others go on.

use std::mem::{offset_of, size_of};

use coriolis_core::content::{self, DEFAULT_REDUCTION};
use coriolis_core::mesh::{Mesh, UNPAINTED, Vertex};
use meshopt::{
    SimplifyOptions, VertexDataAdapter, simplify_with_attributes_and_locks, typed_to_bytes,
};

use coriolis_core::math::Vec3;

use crate::clusters::{ClusteredMesh, GeometryError, Sphere, bounds_of, size_of_vertices};
use crate::distance::farthest_distance;

/// Most levels a mesh has, the full mesh included: the number of colours
/// of the view that shows them.
pub const MAX_DETAIL_LEVELS: usize = content::MAX_DETAIL_LEVELS as usize;

/// No level is made from a level of fewer triangles: below it, the gain
/// is not worth a level.
pub const MIN_LEVEL_TRIANGLES: usize = 256;

/// Share of the reduction asked for that a level must at least achieve to
/// be kept: with a reduction to half, a level that keeps more than three
/// quarters of the triangles of the one before is not worth having.
pub const MIN_SHARE_OF_REDUCTION: f32 = 0.5;

/// Largest distance between a level and the full model, as a share of the
/// radius of the model, beyond which the level is deformed too grossly to
/// be shown at any distance: the reduction stops there.
const MAX_RELATIVE_ERROR: f32 = 0.05;

/// Weight of the normals in the error the simplifier weighs: how much a
/// change of shading counts against a change of shape.
const NORMAL_WEIGHT: f32 = 0.5;

/// Weight of each set of texture coordinates in the same error.
const UV_WEIGHT: f32 = 0.5;

/// Weight of the colour painted on the vertices in the same error: the
/// layers it blends must not slide over the surface.
const COLOUR_WEIGHT: f32 = 0.5;

/// Weights of the values per vertex the simplifier always weighs besides
/// its position: the normal and the first set of texture coordinates. The
/// tangent follows the normal and the texture coordinates it is made from.
const BASE_WEIGHTS: [f32; 5] = [
    NORMAL_WEIGHT,
    NORMAL_WEIGHT,
    NORMAL_WEIGHT,
    UV_WEIGHT,
    UV_WEIGHT,
];

/// Weights of the second set of texture coordinates, weighed only when a
/// mesh has one of its own: a copy of the first would only slow the
/// simplifier down.
const SECOND_UV_WEIGHTS: [f32; 2] = [UV_WEIGHT, UV_WEIGHT];

/// Weights of the colour, weighed only when a mesh is painted.
const COLOUR_WEIGHTS: [f32; 4] = [COLOUR_WEIGHT; 4];

/// Whether two lists of values are the very same numbers: a copy, not a
/// close value.
fn same_bits(first: &[f32], second: &[f32]) -> bool {
    first
        .iter()
        .zip(second)
        .all(|(first, second)| first.to_bits() == second.to_bits())
}

/// Which values of a vertex the simplifier weighs for one mesh.
struct WeighedValues {
    second_uv: bool,
    colour: bool,
}

impl WeighedValues {
    /// Weighs the second set of texture coordinates and the colour only
    /// where some vertex of the mesh carries one.
    fn of(vertices: &[Vertex]) -> Self {
        Self {
            second_uv: vertices
                .iter()
                .any(|vertex| !same_bits(&vertex.uv1, &vertex.uv)),
            colour: vertices
                .iter()
                .any(|vertex| !same_bits(&vertex.colour, &UNPAINTED)),
        }
    }

    /// The weights of the values, in the order `values` gives them.
    fn weights(&self) -> Vec<f32> {
        let mut weights = BASE_WEIGHTS.to_vec();
        if self.second_uv {
            weights.extend(SECOND_UV_WEIGHTS);
        }
        if self.colour {
            weights.extend(COLOUR_WEIGHTS);
        }
        weights
    }

    /// The values of one vertex the simplifier weighs.
    fn values(&self, vertex: &Vertex, into: &mut Vec<f32>) {
        into.extend(vertex.normal);
        into.extend(vertex.uv);
        if self.second_uv {
            into.extend(vertex.uv1);
        }
        if self.colour {
            into.extend(vertex.colour);
        }
    }
}

/// The first level whose seams may melt when a model allows it: the two
/// nearest keep them whatever the model says.
pub const FIRST_PERMISSIVE_LEVEL: usize = 2;

/// Number of corners of a triangle.
const TRIANGLE_CORNERS: usize = 3;

/// How the levels of a model are made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReductionSettings {
    /// Share of the triangles of a level that the next one keeps, between
    /// 0 and 1.
    pub reduction: f32,
    /// Whether the seams of the texture and the hard edges are kept at
    /// every level. When not, they may melt from the third level on.
    pub keep_seams: bool,
}

impl Default for ReductionSettings {
    fn default() -> Self {
        Self {
            reduction: DEFAULT_REDUCTION,
            keep_seams: true,
        }
    }
}

impl ReductionSettings {
    /// Most a level may keep of the triangles of the one before, as a
    /// share, to be worth having.
    #[must_use]
    pub fn kept_at_most(self) -> f32 {
        self.reduction + (1.0 - self.reduction) * (1.0 - MIN_SHARE_OF_REDUCTION)
    }
}

/// One part of a model with its levels of detail, and what tells when
/// each level may be shown.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailedMesh {
    /// The levels of the part, the full mesh first.
    levels: Vec<ClusteredMesh>,
    /// For each level of the whole model, the largest distance in metres
    /// between its surface and the full model, as the simplifier measured
    /// it. Never fewer than the levels of the part: a part with fewer
    /// levels than its model stays on its last.
    errors: Vec<f32>,
    /// A ball that contains the whole model: every part chooses its level
    /// from the same one, so that they all change together.
    bounds: Sphere,
    /// The size of the box around the whole model along its own axes, in
    /// metres: whether it may hide a character is judged on it.
    size: Vec3,
}

impl DetailedMesh {
    /// A mesh with no lighter level: it is always drawn whole.
    ///
    /// # Errors
    ///
    /// Fails when the mesh cannot be cut into clusters.
    pub fn whole(mesh: &Mesh) -> Result<Self, GeometryError> {
        let clustered = ClusteredMesh::build(mesh)?;
        Ok(Self {
            bounds: clustered.bounds(),
            size: size_of_vertices(mesh.vertices()),
            levels: vec![clustered],
            errors: vec![0.0],
        })
    }

    /// Makes the levels of a model of a single part, as [`reduce_model`]
    /// does, and cuts each into clusters.
    ///
    /// # Errors
    ///
    /// Fails when the mesh cannot be reduced or cut into clusters.
    pub fn build(mesh: &Mesh, settings: ReductionSettings) -> Result<Self, GeometryError> {
        Self::build_model(std::slice::from_ref(mesh), settings)
            .map_err(|(_, error)| error)?
            .pop()
            .ok_or(GeometryError::EmptyMesh)
    }

    /// Makes the levels of a model of one or more parts, as
    /// [`reduce_model`] does, and cuts each into clusters. The parts come
    /// back in the order they were given.
    ///
    /// # Errors
    ///
    /// Fails when there is no part, or when a part cannot be reduced or
    /// cut into clusters; the error then names the place of the part.
    pub fn build_model(
        parts: &[Mesh],
        settings: ReductionSettings,
    ) -> Result<Vec<Self>, (usize, GeometryError)> {
        let reduced = reduce_model(parts, settings)?;
        reduced
            .levels
            .into_iter()
            .enumerate()
            .map(|(place, levels)| {
                let levels = levels
                    .iter()
                    .map(ClusteredMesh::build)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|error| (place, error))?;
                Ok(Self {
                    levels,
                    errors: reduced.errors.clone(),
                    bounds: reduced.bounds,
                    size: reduced.size,
                })
            })
            .collect()
    }

    /// Puts back together a part stored earlier, checking that what it
    /// holds still makes sense: stored data is never trusted.
    ///
    /// # Errors
    ///
    /// Fails when there is no level, when there are more errors than a
    /// model has levels or fewer than the part has, when the errors are
    /// not distances that start at zero and never shrink, or when the ball
    /// or the size of the model are not those of a model.
    pub fn from_parts(
        levels: Vec<ClusteredMesh>,
        errors: Vec<f32>,
        bounds: Sphere,
        size: Vec3,
    ) -> Result<Self, GeometryError> {
        if levels.is_empty() {
            return Err(GeometryError::EmptyMesh);
        }
        if errors.len() > MAX_DETAIL_LEVELS || errors.len() < levels.len() {
            return Err(GeometryError::Stored(
                "the levels do not match their errors",
            ));
        }
        let starts_whole = errors.first() == Some(&0.0);
        let grows = errors
            .windows(2)
            .all(|pair| pair[0] <= pair[1] && pair[1].is_finite());
        let is_ball =
            bounds.radius.is_finite() && bounds.radius >= 0.0 && bounds.center.is_finite();
        let is_size = size.is_finite() && size.min_element() >= 0.0;
        if !(starts_whole && grows && is_ball && is_size) {
            return Err(GeometryError::Stored(
                "the errors of the levels make no sense",
            ));
        }
        Ok(Self {
            levels,
            errors,
            bounds,
            size,
        })
    }

    /// The levels of the part, the full mesh first.
    #[must_use]
    pub fn levels(&self) -> &[ClusteredMesh] {
        &self.levels
    }

    /// For each level of the whole model, the largest distance in metres
    /// between its surface and the full model. The first is zero.
    #[must_use]
    pub fn errors(&self) -> &[f32] {
        &self.errors
    }

    /// A ball that contains the whole model the part belongs to.
    #[must_use]
    pub fn bounds(&self) -> Sphere {
        self.bounds
    }

    /// The size of the box around the whole model the part belongs to,
    /// along its own axes, in metres.
    #[must_use]
    pub fn size(&self) -> Vec3 {
        self.size
    }

    /// The full mesh.
    #[must_use]
    pub fn full(&self) -> &ClusteredMesh {
        // Every way to make a detailed mesh checks that it has a level.
        &self.levels[0]
    }

    /// Number of triangles of every level together: what the part takes
    /// in memory, against the triangles of its full mesh.
    #[must_use]
    pub fn stored_triangle_count(&self) -> usize {
        self.levels.iter().map(ClusteredMesh::triangle_count).sum()
    }
}

/// The levels of a model before they are cut into clusters.
#[derive(Debug, Clone, PartialEq)]
pub struct ReducedModel {
    /// For each part, in the order given, its levels, the full mesh first.
    pub levels: Vec<Vec<Mesh>>,
    /// For each level of the model, a bound of the distance in metres
    /// between its surface and the full model; zero for the full model.
    pub errors: Vec<f32>,
    /// A ball that contains the whole model.
    pub bounds: Sphere,
    /// The size of the box around the whole model along its own axes.
    pub size: Vec3,
}

/// Makes the levels of a model of one or more parts.
///
/// Each level keeps about the share of the triangles of the one before
/// that the settings ask for. Making levels stops when one would keep too
/// many of the triangles of the one before, which is also what a mesh that
/// cannot be reduced without being deformed grossly gives, when the level
/// before has fewer than [`MIN_LEVEL_TRIANGLES`], or at
/// [`MAX_DETAIL_LEVELS`]. The same parts always give the same levels.
///
/// # Errors
///
/// Fails when there is no part, when a part has no triangle, or when one
/// names a vertex it does not have; the error then names the place of the
/// part.
pub fn reduce_model(
    parts: &[Mesh],
    settings: ReductionSettings,
) -> Result<ReducedModel, (usize, GeometryError)> {
    if parts.is_empty() {
        return Err((0, GeometryError::EmptyMesh));
    }
    for (place, part) in parts.iter().enumerate() {
        if part.is_empty() {
            return Err((place, GeometryError::EmptyMesh));
        }
        let vertex_count = part.vertices().len();
        if part
            .indices()
            .iter()
            .any(|index| usize::try_from(*index).map_or(true, |index| index >= vertex_count))
        {
            return Err((place, GeometryError::UnknownVertex));
        }
    }
    let all_vertices: Vec<Vertex> = parts
        .iter()
        .flat_map(|part| part.vertices().iter().copied())
        .collect();
    let bounds = bounds_of(&all_vertices);
    let size = size_of_vertices(&all_vertices);
    let max_error = MAX_RELATIVE_ERROR * bounds.radius;
    let kept_at_most = settings.kept_at_most();

    let mut levels: Vec<Vec<Mesh>> = parts.iter().map(|part| vec![part.clone()]).collect();
    // The error of the last level of each part, and whether it can still
    // be reduced.
    let mut part_errors = vec![0.0_f32; parts.len()];
    let mut reducible = vec![true; parts.len()];
    let mut errors = vec![0.0_f32];
    while errors.len() < MAX_DETAIL_LEVELS {
        let level = errors.len();
        let previous_counts: Vec<usize> = levels
            .iter()
            .map(|part| last_level(part).triangle_count())
            .collect();
        let previous_total: usize = previous_counts.iter().sum();
        if previous_total < MIN_LEVEL_TRIANGLES {
            break;
        }
        let permissive = !settings.keep_seams && level >= FIRST_PERMISSIVE_LEVEL;
        let mut candidates = Vec::with_capacity(parts.len());
        for (place, part) in parts.iter().enumerate() {
            if !reducible[place] {
                candidates.push(None);
                continue;
            }
            let previous = previous_counts[place];
            let target = share_of(previous, settings.reduction);
            let (reduced, error) =
                simplify(part, target, max_error, permissive).map_err(|error| (place, error))?;
            let is_reduced = !reduced.is_empty()
                && count_as_f32(reduced.triangle_count()) <= count_as_f32(previous) * kept_at_most;
            candidates.push(is_reduced.then_some((reduced, error)));
        }
        let total: usize = candidates
            .iter()
            .zip(&previous_counts)
            .map(|(candidate, previous)| {
                candidate
                    .as_ref()
                    .map_or(*previous, |(reduced, _)| reduced.triangle_count())
            })
            .sum();
        if count_as_f32(total) > count_as_f32(previous_total) * kept_at_most {
            break;
        }
        for (place, candidate) in candidates.into_iter().enumerate() {
            match candidate {
                Some((reduced, error)) => {
                    levels[place].push(reduced);
                    part_errors[place] = part_errors[place].max(error);
                }
                // A part that stops being reduced stays on its last level
                // for good: the levels of a part follow those of its model.
                None => reducible[place] = false,
            }
        }
        let error = part_errors
            .iter()
            .copied()
            .fold(errors[level - 1], f32::max);
        errors.push(error);
    }
    Ok(ReducedModel {
        levels,
        errors,
        bounds,
        size,
    })
}

/// The last level made of a part.
fn last_level(levels: &[Mesh]) -> &Mesh {
    // Every part starts with its full mesh.
    &levels[levels.len() - 1]
}

/// A count of triangles as a number to compare shares of.
fn count_as_f32(count: usize) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "counts of triangles are compared as shares; a rounding of a few parts in ten \
                  million does not change a comparison that matters"
    )]
    let count = count as f32;
    count
}

/// A share of a number of triangles, rounded down.
fn share_of(count: usize, share: f32) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the share is between 0 and 1, so the result is a positive count no larger \
                  than the one given"
    )]
    let part = (count_as_f32(count) * share) as usize;
    part
}

/// Reduces a mesh towards a number of triangles with its border locked,
/// and says how far the result is from it, in metres. The result keeps
/// only the vertices it uses.
fn simplify(
    mesh: &Mesh,
    target_triangles: usize,
    max_error: f32,
    permissive: bool,
) -> Result<(Mesh, f32), GeometryError> {
    let vertices = mesh.vertices();
    let adapter = VertexDataAdapter::new(
        typed_to_bytes(vertices),
        size_of::<Vertex>(),
        offset_of!(Vertex, position),
    )
    .map_err(|error| GeometryError::Clustering(error.to_string()))?;
    let weighed = WeighedValues::of(vertices);
    let weights = weighed.weights();
    let mut attributes = Vec::with_capacity(vertices.len() * weights.len());
    for vertex in vertices {
        weighed.values(vertex, &mut attributes);
    }
    let locks = vec![false; vertices.len()];
    let mut options = SimplifyOptions::LockBorder | SimplifyOptions::ErrorAbsolute;
    if permissive {
        options |= SimplifyOptions::Permissive;
    }
    let mut error = 0.0;
    let indices = simplify_with_attributes_and_locks(
        mesh.indices(),
        &adapter,
        &attributes,
        &weights,
        weights.len() * size_of::<f32>(),
        &locks,
        target_triangles * TRIANGLE_CORNERS,
        max_error,
        options,
        Some(&mut error),
    );
    let reduced = compact(vertices, &indices)?;
    // The simplifier measures how far a level is from the planes of the
    // full mesh around each vertex it removes, which can fall short of the
    // distance between the two surfaces where the mesh is curved: the
    // distance is measured too, and the larger kept, so that a level is
    // never shown where it differs from the full mesh more than allowed.
    let error = farthest_distance(mesh, &reduced, error);
    Ok((reduced, error))
}

/// A mesh of the triangles `indices` names among `vertices`, with only
/// the vertices they use, in the order they are first used.
fn compact(vertices: &[Vertex], indices: &[u32]) -> Result<Mesh, GeometryError> {
    let mut places = vec![u32::MAX; vertices.len()];
    let mut kept = Vec::new();
    let mut remapped = Vec::with_capacity(indices.len());
    for index in indices {
        let index = usize::try_from(*index).map_err(|_| GeometryError::UnknownVertex)?;
        let place = places.get_mut(index).ok_or(GeometryError::UnknownVertex)?;
        if *place == u32::MAX {
            *place = u32::try_from(kept.len()).map_err(|_| GeometryError::UnknownVertex)?;
            kept.push(vertices[index]);
        }
        remapped.push(*place);
    }
    Mesh::from_parts(kept, remapped).map_err(|_| GeometryError::UnknownVertex)
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use coriolis_core::math::{Aabb, Vec2, Vec3, Vec4};

    use super::*;
    use crate::distance::distance_to_triangle;

    /// Quads along each side of the grids of the tests: about thirty
    /// thousand triangles, enough for several levels.
    const GRID_QUADS: u16 = 120;

    /// Distance between two neighbouring vertices of a grid, in metres.
    const GRID_STEP: f32 = 0.02;

    /// Height of the waves of a grid, in metres, and the distance one
    /// wave spans: a flat grid would reduce to two triangles.
    const WAVE_HEIGHT: f32 = 0.1;
    const WAVE_SPAN: f32 = 0.3;

    /// Number of quads along each side of one island of texture of the
    /// grid with many islands.
    const ISLAND_QUADS: u16 = 4;

    /// Number of points of the full mesh whose distance to a level is
    /// measured.
    const SAMPLED_POINTS: usize = 200;

    /// Slack on distances, in metres, for the rounding of 32-bit floats.
    const TOLERANCE: f32 = 1e-5;

    fn height(x: f32, y: f32) -> f32 {
        WAVE_HEIGHT * (x / WAVE_SPAN).sin() * (y / WAVE_SPAN).cos()
    }

    fn normal(x: f32, y: f32) -> Vec3 {
        let (dx, dy) = (TOLERANCE, TOLERANCE);
        let along_x = Vec3::new(2.0 * dx, 0.0, height(x + dx, y) - height(x - dx, y));
        let along_y = Vec3::new(0.0, 2.0 * dy, height(x, y + dy) - height(x, y - dy));
        along_x.cross(along_y).normalize()
    }

    /// A wavy grid of quads from `from` to `to` along X, open on its four
    /// sides. With `island`, the texture is cut into square islands of that
    /// many quads, each with vertices of its own.
    fn grid(from: u16, to: u16, island: Option<u16>) -> Mesh {
        grid_of_rows(GRID_QUADS, from, to, island)
    }

    /// The same grid with §rows§ rows of quads.
    fn grid_of_rows(rows: u16, from: u16, to: u16, island: Option<u16>) -> Mesh {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let mut places: HashMap<(u16, u16, u16, u16), u32> = HashMap::new();
        let mut corner = |column: u16, row: u16, island_of: (u16, u16)| -> u32 {
            let key = (column, row, island_of.0, island_of.1);
            *places.entry(key).or_insert_with(|| {
                let (x, y) = (f32::from(column) * GRID_STEP, f32::from(row) * GRID_STEP);
                let uv = match island {
                    // Each island takes the texture from its own corner.
                    Some(side) => {
                        Vec2::new(
                            f32::from(column - island_of.0 * side),
                            f32::from(row - island_of.1 * side),
                        ) + Vec2::splat(f32::from(island_of.0 + island_of.1))
                    }
                    None => Vec2::new(x, y),
                };
                // The second texture coordinates and the colour vary
                // too, so that a level that kept them wrong would show.
                vertices.push(Vertex {
                    uv1: (uv * 0.5).to_array(),
                    colour: [x.fract(), y.fract(), 0.5, 1.0],
                    ..Vertex::new(Vec3::new(x, y, height(x, y)), normal(x, y), uv, Vec4::X)
                });
                u32::try_from(vertices.len() - 1).unwrap()
            })
        };
        for row in 0..rows {
            for column in from..to {
                let island_of = island.map_or((0, 0), |side| (column / side, row / side));
                let [a, b, c, d] = [(0, 0), (1, 0), (1, 1), (0, 1)]
                    .map(|(right, up)| corner(column + right, row + up, island_of));
                indices.extend([a, b, c, a, c, d]);
            }
        }
        Mesh::from_parts(vertices, indices).unwrap()
    }

    fn reduce(parts: &[Mesh]) -> ReducedModel {
        reduce_model(parts, ReductionSettings::default()).unwrap()
    }

    fn key(position: [f32; 3]) -> [u32; 3] {
        position.map(f32::to_bits)
    }

    /// Number of values a vertex holds.
    const VERTEX_VALUES: usize = 18;

    /// Everything a vertex holds, as bits to compare exactly.
    fn bits(vertex: &Vertex) -> [u32; VERTEX_VALUES] {
        let mut bits = [0; VERTEX_VALUES];
        let values = vertex
            .position
            .iter()
            .chain(&vertex.normal)
            .chain(&vertex.uv)
            .chain(&vertex.tangent)
            .chain(&vertex.uv1)
            .chain(&vertex.colour);
        for (slot, value) in bits.iter_mut().zip(values) {
            *slot = value.to_bits();
        }
        bits
    }

    /// The positions on the open border of a mesh: on an edge only one
    /// triangle has, corners at the same place counting as one.
    fn border_positions(mesh: &Mesh) -> HashSet<[u32; 3]> {
        let position = |index: u32| key(mesh.vertices()[usize::try_from(index).unwrap()].position);
        let mut uses: HashMap<([u32; 3], [u32; 3]), u32> = HashMap::new();
        for triangle in mesh.indices().chunks_exact(3) {
            for (from, to) in [(0, 1), (1, 2), (2, 0)] {
                let (from, to) = (position(triangle[from]), position(triangle[to]));
                *uses.entry((from.min(to), from.max(to))).or_default() += 1;
            }
        }
        uses.into_iter()
            .filter(|(_, count)| *count == 1)
            .flat_map(|((from, to), _)| [from, to])
            .collect()
    }

    /// The positions of a mesh where corners meet with different normals
    /// or texture coordinates, each with those corners: its seams and hard
    /// edges.
    fn seams(mesh: &Mesh) -> HashMap<[u32; 3], Vec<[u32; VERTEX_VALUES]>> {
        let mut variants: HashMap<[u32; 3], Vec<[u32; VERTEX_VALUES]>> = HashMap::new();
        for vertex in mesh.vertices() {
            let bits = bits(vertex);
            let found = variants.entry(key(vertex.position)).or_default();
            if !found.contains(&bits) {
                found.push(bits);
            }
        }
        variants.retain(|_, found| found.len() > 1);
        for found in variants.values_mut() {
            found.sort_unstable();
        }
        variants
    }

    fn triangles(mesh: &Mesh) -> Vec<[Vec3; 3]> {
        mesh.indices()
            .chunks_exact(3)
            .map(|triangle| {
                [triangle[0], triangle[1], triangle[2]].map(|index| {
                    Vec3::from_array(mesh.vertices()[usize::try_from(index).unwrap()].position)
                })
            })
            .collect()
    }

    #[test]
    fn each_level_keeps_about_the_share_asked_for_of_the_one_before() {
        for reduction in [0.5, 0.7] {
            let settings = ReductionSettings {
                reduction,
                keep_seams: true,
            };
            let reduced = reduce_model(&[grid(0, GRID_QUADS, None)], settings).unwrap();
            let counts: Vec<usize> = reduced.levels[0].iter().map(Mesh::triangle_count).collect();
            assert!(counts.len() >= 4, "{reduction}: {counts:?}");
            assert_eq!(counts.len(), reduced.errors.len());
            for pair in counts.windows(2) {
                let (before, after) = (count_as_f32(pair[0]), count_as_f32(pair[1]));
                assert!(after < before, "{counts:?}");
                assert!(after <= before * settings.kept_at_most(), "{counts:?}");
            }
            // Reducing less keeps more levels' worth of triangles.
            if reduction > DEFAULT_REDUCTION {
                assert!(
                    counts[1] > share_of(counts[0], DEFAULT_REDUCTION),
                    "{counts:?}"
                );
            }
        }
    }

    #[test]
    fn generation_stops_on_what_cannot_be_reduced_and_below_the_floor() {
        // A box has too few triangles for a level.
        let mut cube = Mesh::default();
        cube.push_box(Aabb::from_corners(Vec3::ZERO, Vec3::ONE))
            .unwrap();
        let reduced = reduce(&[cube]);
        assert_eq!(reduced.errors, [0.0]);
        assert_eq!(reduced.levels[0].len(), 1);

        // A grid made only of border: its single row of quads is locked
        // in place, so no level can be made of it however large it is.
        let mut strip = Mesh::default();
        for place in 0..200_u16 {
            let x = f32::from(place);
            strip
                .push_box(Aabb::from_corners(
                    Vec3::new(x, 0.0, 0.0),
                    Vec3::new(x + 0.5, 0.5, 0.5),
                ))
                .unwrap();
        }
        assert!(strip.triangle_count() > MIN_LEVEL_TRIANGLES);
        assert_eq!(reduce(&[strip]).errors.len(), 1);

        // The last level of a grid is the first below the floor.
        let reduced = reduce(&[grid(0, GRID_QUADS, None)]);
        let counts: Vec<usize> = reduced.levels[0].iter().map(Mesh::triangle_count).collect();
        let before_last = counts[counts.len() - 2];
        assert!(before_last >= MIN_LEVEL_TRIANGLES || counts.len() == MAX_DETAIL_LEVELS);
    }

    #[test]
    fn every_part_knows_the_size_of_the_whole_model() {
        let part = |low: Vec3, high: Vec3| {
            let mut mesh = Mesh::default();
            mesh.push_box(Aabb::from_corners(low, high)).unwrap();
            mesh
        };
        let head = part(Vec3::new(0.0, 0.0, 0.6), Vec3::new(0.3, 0.05, 0.7));
        let handle = part(Vec3::new(0.1, 0.0, 0.0), Vec3::new(0.15, 0.05, 0.6));
        let parts =
            DetailedMesh::build_model(&[head.clone(), handle], ReductionSettings::default())
                .unwrap();
        let whole_model = Vec3::new(0.3, 0.05, 0.7);
        for part in &parts {
            assert!(part.size().abs_diff_eq(whole_model, 1e-6));
        }
        // A part alone is a model of its own size.
        let alone = DetailedMesh::whole(&head).unwrap();
        assert!(alone.size().abs_diff_eq(Vec3::new(0.3, 0.05, 0.1), 1e-6));
    }

    #[test]
    fn a_large_mesh_gets_at_most_the_number_of_levels_the_view_shows() {
        let large = grid_of_rows(2 * GRID_QUADS, 0, 2 * GRID_QUADS, None);
        assert!(large.triangle_count() > 100_000);
        let reduced = reduce(&[large]);
        assert_eq!(reduced.errors.len(), MAX_DETAIL_LEVELS);
        assert_eq!(reduced.levels[0].len(), MAX_DETAIL_LEVELS);
    }

    #[test]
    fn the_same_mesh_gives_the_same_levels_every_time() {
        let parts = [
            grid(0, GRID_QUADS / 2, None),
            grid(GRID_QUADS / 2, GRID_QUADS, Some(ISLAND_QUADS)),
        ];
        assert_eq!(reduce(&parts), reduce(&parts));
    }

    #[test]
    fn the_error_of_a_level_bounds_its_distance_to_the_full_mesh() {
        let mut ball = Mesh::default();
        ball.push_rounded_box(Aabb::from_corners(Vec3::ZERO, Vec3::ONE), 0.5, 30)
            .unwrap();
        for full in [
            grid(0, GRID_QUADS, None),
            grid(0, GRID_QUADS, Some(ISLAND_QUADS)),
            ball,
        ] {
            assert_error_bounds_distance(&full);
        }
    }

    fn assert_error_bounds_distance(full: &Mesh) {
        let reduced = reduce(std::slice::from_ref(full));
        assert!(reduced.errors.len() > 2);
        let step = (full.vertices().len() / SAMPLED_POINTS).max(1);
        for (level, mesh) in reduced.levels[0].iter().enumerate().skip(1) {
            let error = reduced.errors[level];
            assert!(error > 0.0 && error >= reduced.errors[level - 1]);
            let level_triangles = triangles(mesh);
            for vertex in full.vertices().iter().step_by(step) {
                let point = Vec3::from_array(vertex.position);
                let distance = level_triangles
                    .iter()
                    .map(|triangle| distance_to_triangle(point, *triangle))
                    .fold(f32::INFINITY, f32::min);
                assert!(
                    distance <= error + TOLERANCE,
                    "level {level}: {distance} > {error}"
                );
            }
        }
    }

    #[test]
    fn borders_between_parts_and_open_borders_stay_where_they_are() {
        // Two materials side by side, each open on its four sides: they
        // touch along a line.
        let parts = [
            grid(0, GRID_QUADS / 2, None),
            grid(GRID_QUADS / 2, GRID_QUADS, None),
        ];
        let reduced = reduce(&parts);
        assert!(reduced.errors.len() > 2);
        for (part, levels) in parts.iter().zip(&reduced.levels) {
            let border = border_positions(part);
            for level in levels {
                let kept: HashSet<[u32; 3]> = level
                    .vertices()
                    .iter()
                    .map(|vertex| key(vertex.position))
                    .collect();
                assert!(border.is_subset(&kept));
                // Nothing new opens: the border of the level is the border
                // of the part.
                assert!(border_positions(level).is_subset(&border));
            }
        }
        // A plane does not shrink: its extent along its own plane is that
        // of the full mesh.
        let extent = |mesh: &Mesh| {
            mesh.vertices().iter().fold(
                (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)),
                |(low, high), vertex| {
                    let [x, y, _] = vertex.position;
                    let position = Vec2::new(x, y);
                    (low.min(position), high.max(position))
                },
            )
        };
        for level in &reduced.levels[0] {
            assert_eq!(extent(level), extent(&parts[0]));
        }
    }

    #[test]
    fn seams_and_hard_edges_are_kept_unless_the_model_lets_them_melt() {
        let islands = grid(0, GRID_QUADS, Some(ISLAND_QUADS));
        let full_seams = seams(&islands);
        assert!(!full_seams.is_empty());
        let originals: HashSet<[u32; VERTEX_VALUES]> =
            islands.vertices().iter().map(bits).collect();
        let kept = reduce(std::slice::from_ref(&islands));
        for level in &kept.levels[0] {
            for vertex in level.vertices() {
                // Nothing moves: every vertex of a level is one of the
                // full mesh.
                assert!(originals.contains(&bits(vertex)));
            }
            // Where a seam is still there, it is the seam of the full mesh.
            for (position, variants) in seams(level) {
                assert_eq!(full_seams.get(&position), Some(&variants));
            }
        }
        let melted = reduce_model(
            std::slice::from_ref(&islands),
            ReductionSettings {
                keep_seams: false,
                ..ReductionSettings::default()
            },
        )
        .unwrap();
        // The two nearest levels are made the same way.
        assert_eq!(
            melted.levels[0][..FIRST_PERMISSIVE_LEVEL],
            kept.levels[0][..FIRST_PERMISSIVE_LEVEL]
        );
        let last = |model: &ReducedModel| {
            let levels = &model.levels[0];
            (levels.len(), levels[levels.len() - 1].triangle_count())
        };
        let ((kept_levels, kept_last), (melted_levels, melted_last)) = (last(&kept), last(&melted));
        assert!(
            melted_levels > kept_levels || melted_last < kept_last,
            "kept {kept_levels} levels down to {kept_last}, melted {melted_levels} down to {melted_last}"
        );
    }

    #[test]
    fn a_part_that_cannot_be_reduced_stays_on_its_last_level() {
        let mut cube = Mesh::default();
        cube.push_box(Aabb::from_corners(Vec3::ZERO, Vec3::ONE))
            .unwrap();
        let reduced = reduce(&[grid(0, GRID_QUADS, None), cube]);
        assert!(reduced.errors.len() > 2);
        assert_eq!(reduced.levels[0].len(), reduced.errors.len());
        assert_eq!(reduced.levels[1].len(), 1);
    }

    #[test]
    fn what_cannot_be_reduced_is_refused_with_the_place_of_its_part() {
        assert_eq!(
            reduce_model(&[], ReductionSettings::default()),
            Err((0, GeometryError::EmptyMesh))
        );
        assert_eq!(
            reduce_model(
                &[grid(0, 2, None), Mesh::default()],
                ReductionSettings::default()
            ),
            Err((1, GeometryError::EmptyMesh))
        );
    }

    #[test]
    fn a_stored_part_is_put_back_together_only_when_it_makes_sense() {
        let built =
            DetailedMesh::build_model(&[grid(0, GRID_QUADS, None)], ReductionSettings::default())
                .unwrap()
                .remove(0);
        assert!(built.levels().len() > 2);
        assert!(built.stored_triangle_count() < 2 * built.full().triangle_count());
        let again = DetailedMesh::from_parts(
            built.levels().to_vec(),
            built.errors().to_vec(),
            built.bounds(),
            built.size(),
        );
        assert_eq!(again.as_ref(), Ok(&built));
        let with = |levels: Vec<ClusteredMesh>, errors: Vec<f32>| {
            DetailedMesh::from_parts(levels, errors, built.bounds(), built.size())
        };
        let levels = built.levels().to_vec();
        assert_eq!(with(Vec::new(), vec![0.0]), Err(GeometryError::EmptyMesh));
        assert!(with(levels.clone(), vec![0.0]).is_err());
        assert!(with(levels[..1].to_vec(), vec![0.1]).is_err());
        assert!(with(levels[..2].to_vec(), vec![0.0, f32::NAN]).is_err());
        assert!(with(levels[..2].to_vec(), vec![0.0, 0.2, 0.1]).is_err());
        assert!(with(levels[..1].to_vec(), vec![0.0; MAX_DETAIL_LEVELS + 1]).is_err());
        // A part may have fewer levels than its model.
        assert!(with(levels[..1].to_vec(), vec![0.0, 0.1]).is_ok());
        let sized = |size: Vec3| {
            DetailedMesh::from_parts(
                levels.clone(),
                built.errors().to_vec(),
                built.bounds(),
                size,
            )
        };
        assert!(sized(Vec3::new(1.0, -1.0, 1.0)).is_err());
        assert!(sized(Vec3::new(1.0, f32::NAN, 1.0)).is_err());
    }
}
