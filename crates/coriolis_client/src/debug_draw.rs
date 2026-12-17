//! Shapes drawn as lines, to show what the simulation sees.

use std::f32::consts::{FRAC_PI_2, TAU};

use coriolis_core::math::{Vec3, WORLD_UP};
use coriolis_render::Line;
use coriolis_sim::collision::Capsule;

/// Number of straight lines that draw a full circle.
const CIRCLE_SEGMENTS: usize = 16;

/// Number of lines drawn up the side of a capsule, evenly spread around it.
const MERIDIANS: usize = 4;

/// Number of straight lines that draw the quarter circle from the side of a
/// capsule to one of its poles.
const DOME_SEGMENTS: usize = CIRCLE_SEGMENTS / 4;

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
