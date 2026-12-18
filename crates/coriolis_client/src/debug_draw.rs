//! Shapes drawn as lines, to show what the simulation sees.

use std::f32::consts::{FRAC_PI_2, TAU};

use coriolis_core::math::{Vec3, ViewAngles, WORLD_UP};
use coriolis_render::Line;
use coriolis_sim::collision::Capsule;

/// Number of straight lines that draw a full circle.
const CIRCLE_SEGMENTS: usize = 16;

/// Number of lines drawn up the side of a capsule, evenly spread around it.
const MERIDIANS: usize = 4;

/// Number of straight lines that draw the quarter circle from the side of a
/// capsule to one of its poles.
const DOME_SEGMENTS: usize = CIRCLE_SEGMENTS / 4;

/// Number of edges of the pyramid that shows a field of view: four from the
/// eye and four around its far end.
const VIEW_PYRAMID_EDGES: usize = 8;

/// A field of view to draw: where the eye is, where it looks and how wide
/// it sees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ViewPyramid {
    /// Where the eye is.
    pub(crate) eye: Vec3,
    /// Where it looks.
    pub(crate) view: ViewAngles,
    /// Its vertical field of view, in radians.
    pub(crate) vertical_fov: f32,
    /// Width of what it sees divided by its height.
    pub(crate) aspect_ratio: f32,
}

/// The outline of a field of view, as a pyramid that starts at the eye and
/// is cut `length` ahead of it.
pub(crate) fn view_pyramid_lines(pyramid: &ViewPyramid, length: f32, color: Vec3) -> Vec<Line> {
    let (forward, right) = (pyramid.view.forward(), pyramid.view.right());
    let up = right.cross(forward);
    let half_height = (pyramid.vertical_fov / 2.0).tan() * length;
    let half_width = half_height * pyramid.aspect_ratio;
    let center = pyramid.eye + forward * length;
    // The corners of the far end, in the order that goes around it.
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .map(|(across, above)| center + right * half_width * across + up * half_height * above);
    let mut lines = Vec::with_capacity(VIEW_PYRAMID_EDGES);
    for (place, corner) in corners.into_iter().enumerate() {
        let next = corners[(place + 1) % corners.len()];
        lines.push(Line {
            from: pyramid.eye,
            to: corner,
            color,
        });
        lines.push(Line {
            from: corner,
            to: next,
            color,
        });
    }
    lines
}

/// The angle at `index` of `count` equal shares of `whole`.
fn share(index: usize, count: usize, whole: f32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "segment counts are a handful, far below what a float counts exactly"
    )]
    let fraction = index as f32 / count as f32;
    fraction * whole
}

/// Horizontal unit vector at `angle` around the vertical.
fn around(angle: f32) -> Vec3 {
    Vec3::new(angle.cos(), angle.sin(), 0.0)
}

/// The outline of an upright capsule whose lowest point is `bottom`: a
/// circle where each dome meets the side, and meridians from pole to pole.
pub(crate) fn capsule_lines(capsule: Capsule, bottom: Vec3, color: Vec3) -> Vec<Line> {
    let radius = capsule.radius;
    let lower_center = bottom + WORLD_UP * radius;
    let upper_center = bottom + WORLD_UP * (capsule.height - radius);
    let line = |from, to| Line { from, to, color };
    let mut lines = Vec::new();

    for center in [lower_center, upper_center] {
        for segment in 0..CIRCLE_SEGMENTS {
            let from = around(share(segment, CIRCLE_SEGMENTS, TAU));
            let to = around(share(segment + 1, CIRCLE_SEGMENTS, TAU));
            lines.push(line(center + from * radius, center + to * radius));
        }
    }
    for meridian in 0..MERIDIANS {
        let outward = around(share(meridian, MERIDIANS, TAU));
        lines.push(line(
            lower_center + outward * radius,
            upper_center + outward * radius,
        ));
        for (center, towards_pole) in [(lower_center, -WORLD_UP), (upper_center, WORLD_UP)] {
            let on_dome = |segment| {
                let (sin, cos) = share(segment, DOME_SEGMENTS, FRAC_PI_2).sin_cos();
                center + (outward * cos + towards_pole * sin) * radius
            };
            for segment in 0..DOME_SEGMENTS {
                lines.push(line(on_dome(segment), on_dome(segment + 1)));
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f32 = 1e-4;
    const CAPSULE: Capsule = Capsule {
        radius: 0.3,
        height: 1.8,
    };
    const BOTTOM: Vec3 = Vec3::new(4.0, -2.0, 1.0);

    fn ends() -> Vec<Vec3> {
        capsule_lines(CAPSULE, BOTTOM, Vec3::ONE)
            .iter()
            .flat_map(|line| [line.from, line.to])
            .collect()
    }

    #[test]
    fn the_outline_spans_the_capsule_from_its_lowest_point_to_its_top() {
        let heights: Vec<f32> = ends().iter().map(|end| end.z - BOTTOM.z).collect();
        let lowest = heights.iter().copied().fold(f32::INFINITY, f32::min);
        let highest = heights.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(lowest.abs() < TOLERANCE);
        assert!((highest - CAPSULE.height).abs() < TOLERANCE);
    }

    #[test]
    fn the_outline_stays_on_the_surface_of_the_capsule() {
        let lower = BOTTOM.z + CAPSULE.radius;
        let upper = BOTTOM.z + CAPSULE.height - CAPSULE.radius;
        for end in ends() {
            let nearest_on_axis = Vec3::new(BOTTOM.x, BOTTOM.y, end.z.clamp(lower, upper));
            assert!((end.distance(nearest_on_axis) - CAPSULE.radius).abs() < TOLERANCE);
        }
    }

    #[test]
    fn a_view_pyramid_starts_at_the_eye_and_spans_the_field_of_view() {
        let pyramid = ViewPyramid {
            eye: Vec3::new(4.0, -2.0, 1.7),
            view: ViewAngles::new(0.6, -0.2),
            vertical_fov: 1.0,
            aspect_ratio: 16.0 / 9.0,
        };
        let color = Vec3::new(1.0, 0.5, 0.0);
        let lines = view_pyramid_lines(&pyramid, 20.0, color);
        assert_eq!(lines.len(), VIEW_PYRAMID_EDGES);
        assert!(lines.iter().all(|line| line.color == color));
        let from_eye: Vec<&Line> = lines
            .iter()
            .filter(|line| line.from == pyramid.eye)
            .collect();
        assert_eq!(from_eye.len(), 4);
        let forward = pyramid.view.forward();
        for line in &lines {
            for end in [line.from, line.to] {
                if end == pyramid.eye {
                    continue;
                }
                // Every corner is 20 m ahead of the eye, at the edge of
                // what it sees: half the vertical field of view above or
                // below, and wider across.
                let towards = end - pyramid.eye;
                assert!((towards.dot(forward) - 20.0).abs() < TOLERANCE);
                let above = towards.dot(pyramid.view.right().cross(forward));
                assert!((above.abs() / 20.0 - 0.5_f32.tan()).abs() < TOLERANCE);
                let across = towards.dot(pyramid.view.right());
                assert!((across.abs() / above.abs() - 16.0 / 9.0).abs() < TOLERANCE);
            }
        }
        // The far end is a closed outline: each corner ends two of its
        // edges and one edge from the eye.
        let far_edges = lines.iter().filter(|line| line.from != pyramid.eye);
        assert_eq!(far_edges.count(), 4);
    }

    #[test]
    fn the_outline_is_made_of_connected_lines_of_the_asked_colour() {
        let color = Vec3::new(0.1, 0.9, 0.4);
        let lines = capsule_lines(CAPSULE, BOTTOM, color);
        assert!(lines.iter().all(|line| line.color == color));
        assert!(
            lines
                .iter()
                .all(|line| line.from.distance(line.to) > TOLERANCE)
        );
    }
}
