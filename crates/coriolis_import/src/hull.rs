//! Simple collision volumes: what a `UCX_` object of a glTF file becomes.
//!
//! A volume is kept as the points of its mesh; what collides against it
//! uses their convex hull. A mesh that is not convex is therefore replaced
//! by its hull, which import notices so that it can be said.

use std::collections::HashSet;

use coriolis_core::math::Vec3;

/// Share of the size of a volume under which a point is taken to lie on a
/// plane: the slack for the rounding of an export.
const PLANE_TOLERANCE_SHARE: f32 = 1e-3;

/// Share of the size of a volume its points must rise above a plane for
/// it to enclose something.
const MIN_THICKNESS_SHARE: f32 = 1e-4;

/// The points of a simple collision volume and whether its mesh was the
/// convex shape that will be collided against.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Hull {
    /// The points, each once, in the order the file gives them.
    pub(crate) points: Vec<Vec3>,
    /// Whether no point of the mesh lies outside one of its faces.
    pub(crate) is_convex: bool,
}

impl Hull {
    /// The volume of a mesh given by its triangles. None when the points
    /// lie in one plane, on one line or in one place: they enclose nothing.
    pub(crate) fn of(triangles: &[[Vec3; 3]]) -> Option<Self> {
        let mut seen = HashSet::new();
        let points: Vec<Vec3> = triangles
            .iter()
            .flatten()
            .filter(|point| seen.insert(point.to_array().map(f32::to_bits)))
            .copied()
            .collect();
        let size = size_of_cloud(&points);
        if !rises_above_a_plane(&points, size * MIN_THICKNESS_SHARE) {
            return None;
        }
        let tolerance = size * PLANE_TOLERANCE_SHARE;
        let is_convex = triangles.iter().all(|[a, b, c]| {
            let normal = (*b - *a).cross(*c - *a).normalize_or_zero();
            // Whichever way the face is wound, a convex shape lies wholly
            // on one side of it.
            let heights = points.iter().map(|point| (*point - *a).dot(normal));
            let (lowest, highest) = heights.fold((0.0_f32, 0.0_f32), |(low, high), height| {
                (low.min(height), high.max(height))
            });
            lowest >= -tolerance || highest <= tolerance
        });
        Some(Self { points, is_convex })
    }
}

/// The longest side of the box around some points.
fn size_of_cloud(points: &[Vec3]) -> f32 {
    let Some(first) = points.first() else {
        return 0.0;
    };
    let (low, high) = points.iter().fold((*first, *first), |(low, high), point| {
        (low.min(*point), high.max(*point))
    });
    (high - low).max_element()
}

/// Whether four of the points are further than `thickness` from lying in
/// one plane.
fn rises_above_a_plane(points: &[Vec3], thickness: f32) -> bool {
    let furthest = |distance: &dyn Fn(Vec3) -> f32| {
        points
            .iter()
            .copied()
            .map(|point| (distance(point), point))
            .max_by(|(a, _), (b, _)| a.total_cmp(b))
            .filter(|(distance, _)| *distance > thickness)
            .map(|(_, point)| point)
    };
    let Some(first) = points.first().copied() else {
        return false;
    };
    let Some(second) = furthest(&|point| point.distance(first)) else {
        return false;
    };
    let along = (second - first).normalize_or_zero();
    let Some(third) = furthest(&|point| (point - first).cross(along).length()) else {
        return false;
    };
    let normal = along.cross(third - first).normalize_or_zero();
    furthest(&|point| (point - first).dot(normal).abs()).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The twelve triangles of a box between two corners.
    fn box_triangles(low: Vec3, high: Vec3) -> Vec<[Vec3; 3]> {
        let corner = |x: bool, y: bool, z: bool| {
            Vec3::new(
                if x { high.x } else { low.x },
                if y { high.y } else { low.y },
                if z { high.z } else { low.z },
            )
        };
        let mut triangles = Vec::new();
        for axis in 0..3 {
            for side in [false, true] {
                let at = |u: bool, v: bool| match axis {
                    0 => corner(side, u, v),
                    1 => corner(u, side, v),
                    _ => corner(u, v, side),
                };
                triangles.push([at(false, false), at(true, false), at(true, true)]);
                triangles.push([at(false, false), at(true, true), at(false, true)]);
            }
        }
        triangles
    }

    #[test]
    fn a_box_is_convex_and_keeps_its_eight_corners() {
        let hull = Hull::of(&box_triangles(Vec3::ZERO, Vec3::new(2.0, 1.0, 0.5))).unwrap();
        assert_eq!(hull.points.len(), 8);
        assert!(hull.is_convex);
    }

    #[test]
    fn two_boxes_in_an_l_are_not_convex() {
        let mut triangles = box_triangles(Vec3::ZERO, Vec3::new(2.0, 1.0, 1.0));
        triangles.extend(box_triangles(Vec3::ZERO, Vec3::new(1.0, 1.0, 2.0)));
        let hull = Hull::of(&triangles).unwrap();
        assert!(!hull.is_convex);
    }

    #[test]
    fn what_encloses_nothing_is_no_volume() {
        let flat = [
            [Vec3::ZERO, Vec3::X, Vec3::Y],
            [Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y],
        ];
        assert_eq!(Hull::of(&flat), None);
        let line = [[Vec3::ZERO, Vec3::X, Vec3::X * 2.0]];
        assert_eq!(Hull::of(&line), None);
        assert_eq!(Hull::of(&[[Vec3::ONE; 3]]), None);
        assert_eq!(Hull::of(&[]), None);
    }
}
