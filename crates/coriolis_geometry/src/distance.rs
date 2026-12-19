//! How far the surface of one mesh strays from another: the distance the
//! levels of detail are chosen by.

use std::collections::HashMap;

use coriolis_core::math::Vec3;
use coriolis_core::mesh::Mesh;

/// Cells of the grid that sorts the triangles of a mesh, along each side of
/// the box that holds an average triangle: a point then finds its nearest
/// triangles in the few cells around it.
const CELLS_PER_TRIANGLE: f32 = 1.0;

/// The place of a cell of the grid along its three axes.
type CellKey = [i32; 3];

/// The triangles of a mesh sorted into a grid of cubes, to find the one
/// nearest to a point without looking at all of them.
struct TriangleGrid {
    triangles: Vec<[Vec3; 3]>,
    /// The side of a cell, in metres.
    side: f32,
    /// The triangles that reach into each cell, as places in `triangles`.
    cells: HashMap<CellKey, Vec<usize>>,
    /// The first and last cells along each axis that hold anything.
    low: CellKey,
    high: CellKey,
}

impl TriangleGrid {
    fn new(mesh: &Mesh) -> Self {
        let triangles: Vec<[Vec3; 3]> = mesh
            .indices()
            .chunks_exact(3)
            .filter_map(|triangle| {
                let corner = |place: usize| {
                    let index = usize::try_from(triangle[place]).ok()?;
                    mesh.vertices()
                        .get(index)
                        .map(|vertex| Vec3::from_array(vertex.position))
                };
                Some([corner(0)?, corner(1)?, corner(2)?])
            })
            .collect();
        let sizes: f32 = triangles
            .iter()
            .map(|[a, b, c]| (a.max(*b).max(*c) - a.min(*b).min(*c)).max_element())
            .sum();
        let count = triangles.len().max(1);
        #[expect(
            clippy::cast_precision_loss,
            reason = "an average size needs no more than the precision of a float"
        )]
        let average = sizes / count as f32;
        let side = (average * CELLS_PER_TRIANGLE).max(f32::MIN_POSITIVE);
        let mut grid = Self {
            triangles,
            side,
            cells: HashMap::new(),
            low: [i32::MAX; 3],
            high: [i32::MIN; 3],
        };
        for place in 0..grid.triangles.len() {
            let [a, b, c] = grid.triangles[place];
            let (from, to) = (grid.cell_of(a.min(b).min(c)), grid.cell_of(a.max(b).max(c)));
            for x in from[0]..=to[0] {
                for y in from[1]..=to[1] {
                    for z in from[2]..=to[2] {
                        grid.cells.entry([x, y, z]).or_default().push(place);
                    }
                }
            }
            for axis in 0..3 {
                grid.low[axis] = grid.low[axis].min(from[axis]);
                grid.high[axis] = grid.high[axis].max(to[axis]);
            }
        }
        grid
    }

    fn cell_of(&self, point: Vec3) -> CellKey {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a model spans far fewer cells than an i32 counts"
        )]
        (point / self.side)
            .floor()
            .to_array()
            .map(|along| along as i32)
    }

    /// Distance from a point to the nearest triangle, looking at the cells
    /// around the point's own in rings until no farther ring can hold a
    /// nearer triangle.
    #[cfg(test)]
    fn distance(&self, point: Vec3) -> f32 {
        self.distance_beyond(point, 0.0)
    }

    /// Distance from a point to the nearest triangle when it is larger than
    /// `enough`; any distance no larger than `enough` otherwise, found as
    /// soon as one triangle is that near. Most points of a level lie close
    /// to it: knowing that they are no farther than the farthest found so
    /// far is all that matters, and is found at once.
    fn distance_beyond(&self, point: Vec3, enough: f32) -> f32 {
        let center = self.cell_of(point);
        let farthest_ring = (0..3)
            .map(|axis| {
                (center[axis] - self.low[axis])
                    .abs()
                    .max((self.high[axis] - center[axis]).abs())
            })
            .max()
            .unwrap_or(0);
        let mut nearest = f32::INFINITY;
        for ring in 0..=farthest_ring {
            for x in center[0] - ring..=center[0] + ring {
                for y in center[1] - ring..=center[1] + ring {
                    for z in center[2] - ring..=center[2] + ring {
                        let on_ring = (x - center[0]).abs() == ring
                            || (y - center[1]).abs() == ring
                            || (z - center[2]).abs() == ring;
                        let Some(places) = self.cells.get(&[x, y, z]).filter(|_| on_ring) else {
                            continue;
                        };
                        for place in places {
                            nearest =
                                nearest.min(distance_to_triangle(point, self.triangles[*place]));
                            if nearest <= enough {
                                return nearest;
                            }
                        }
                    }
                }
            }
            // Every cell of a farther ring is at least this far.
            #[expect(
                clippy::cast_precision_loss,
                reason = "a ring counts far fewer cells than a float loses precision at"
            )]
            let reach = ring as f32 * self.side;
            if nearest <= reach {
                break;
            }
        }
        nearest
    }
}

/// The largest distance from a vertex, or from the middle of a triangle,
/// of `from` to the surface of `to`, in metres, or `at_least` when that is
/// larger.
pub(crate) fn farthest_distance(from: &Mesh, to: &Mesh, at_least: f32) -> f32 {
    let grid = TriangleGrid::new(to);
    let positions = |index: &u32| {
        usize::try_from(*index)
            .ok()
            .and_then(|index| from.vertices().get(index))
            .map(|vertex| Vec3::from_array(vertex.position))
    };
    let middles = from.indices().chunks_exact(3).filter_map(|triangle| {
        let corners: Option<Vec<Vec3>> = triangle.iter().map(positions).collect();
        corners.map(|corners| corners.iter().sum::<Vec3>() / 3.0)
    });
    from.vertices()
        .iter()
        .map(|vertex| Vec3::from_array(vertex.position))
        .chain(middles)
        .fold(at_least, |farthest, point| {
            farthest.max(grid.distance_beyond(point, farthest))
        })
}

/// Distance from a point to a triangle.
pub(crate) fn distance_to_triangle(point: Vec3, [a, b, c]: [Vec3; 3]) -> f32 {
    let normal = (b - a).cross(c - a);
    let area = normal.length_squared();
    if area > 0.0 {
        // Inside the triangle, seen along its normal: the distance to its
        // plane.
        let on_plane = point - normal * (point - a).dot(normal) / area;
        let edges = [(a, b), (b, c), (c, a)];
        if edges
            .iter()
            .all(|(from, to)| (*to - *from).cross(on_plane - *from).dot(normal) >= 0.0)
        {
            return point.distance(on_plane);
        }
    }
    [(a, b), (b, c), (c, a)]
        .into_iter()
        .map(|(from, to)| {
            let along = to - from;
            let share = (point - from).dot(along) / along.length_squared().max(f32::MIN_POSITIVE);
            point.distance(from + along * share.clamp(0.0, 1.0))
        })
        .fold(f32::INFINITY, f32::min)
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::Aabb;

    use super::*;

    #[test]
    fn the_distance_to_a_triangle_is_that_to_its_nearest_point() {
        let triangle = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let tolerance = 1e-6;
        assert!((distance_to_triangle(Vec3::new(0.2, 0.2, 3.0), triangle) - 3.0).abs() < tolerance);
        assert!(
            (distance_to_triangle(Vec3::new(-1.0, 0.0, 0.0), triangle) - 1.0).abs() < tolerance
        );
        assert!((distance_to_triangle(Vec3::new(2.0, 0.0, 0.0), triangle) - 1.0).abs() < tolerance);
        assert!(
            (distance_to_triangle(Vec3::new(1.0, 1.0, 0.0), triangle) - 0.5_f32.sqrt()).abs()
                < tolerance
        );
    }

    #[test]
    fn the_grid_finds_the_same_distance_as_looking_at_every_triangle() {
        let mut far = Mesh::default();
        far.push_rounded_box(Aabb::from_corners(Vec3::ZERO, Vec3::ONE), 0.3, 6)
            .unwrap();
        let mut near = Mesh::default();
        near.push_rounded_box(
            Aabb::from_corners(Vec3::splat(0.1), Vec3::new(1.2, 0.8, 0.9)),
            0.2,
            3,
        )
        .unwrap();
        let grid = TriangleGrid::new(&near);
        let mut expected: f32 = 0.0;
        for vertex in far.vertices() {
            let point = Vec3::from_array(vertex.position);
            let every = grid
                .triangles
                .iter()
                .map(|triangle| distance_to_triangle(point, *triangle))
                .fold(f32::INFINITY, f32::min);
            assert!((grid.distance(point) - every).abs() < 1e-6, "{point}");
            expected = expected.max(every);
        }
        assert!(farthest_distance(&far, &near, 0.0) >= expected);
        assert!((farthest_distance(&far, &near, 10.0) - 10.0).abs() < 1e-6);
    }
}
