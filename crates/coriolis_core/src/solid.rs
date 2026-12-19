//! Simple solid shapes that code-generated scenery is made of.
//!
//! The same description feeds the meshes that are drawn and the volumes that
//! are collided against, so the two cannot disagree.

use crate::math::{Aabb, Vec3, WORLD_UP};

/// A horizontal direction along one of the world axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Heading {
    /// Towards +X.
    East,
    /// Towards -X.
    West,
    /// Towards +Y.
    North,
    /// Towards -Y.
    South,
}

impl Heading {
    /// Unit vector pointing in this direction.
    #[must_use]
    pub fn direction(self) -> Vec3 {
        match self {
            Self::East => Vec3::X,
            Self::West => Vec3::NEG_X,
            Self::North => Vec3::Y,
            Self::South => Vec3::NEG_Y,
        }
    }
}

/// Number of corners of a wedge.
pub const WEDGE_CORNER_COUNT: usize = 6;

/// A ramp: a box cut in two along a diagonal, keeping the lower half.
///
/// Its top face rises from the bottom of the box on one side to the top of
/// the box on the opposite side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wedge {
    bounds: Aabb,
    rise: Heading,
}

impl Wedge {
    /// Builds the ramp that fills the lower half of `bounds` and climbs
    /// towards `rise`.
    #[must_use]
    pub fn new(bounds: Aabb, rise: Heading) -> Self {
        Self { bounds, rise }
    }

    /// The box the ramp is cut from.
    #[must_use]
    pub fn bounds(self) -> Aabb {
        self.bounds
    }

    /// Horizontal direction in which the ramp climbs.
    #[must_use]
    pub fn rise(self) -> Heading {
        self.rise
    }

    /// Horizontal length of the ramp, along the direction it climbs in.
    #[must_use]
    pub fn run(self) -> f32 {
        self.bounds.size().dot(self.rise.direction().abs())
    }

    /// Height gained from the low side to the high side.
    #[must_use]
    pub fn height(self) -> f32 {
        self.bounds.size().dot(WORLD_UP)
    }

    /// Unit vector pointing out of the sloped face.
    #[must_use]
    pub fn slope_normal(self) -> Vec3 {
        (WORLD_UP * self.run() - self.rise.direction() * self.height()).normalize_or_zero()
    }

    /// The corners: the four of the base, low side first, then the two of
    /// the high edge. Within each pair, the corner on the left of someone
    /// climbing the ramp comes first.
    #[must_use]
    pub fn corners(self) -> [Vec3; WEDGE_CORNER_COUNT] {
        let up_slope = self.rise.direction();
        let left = WORLD_UP.cross(up_slope);
        let half_size = self.bounds.size() / 2.0;
        let base_center = self.bounds.center() - WORLD_UP * half_size.dot(WORLD_UP);
        let forward = up_slope * half_size.dot(up_slope.abs());
        let sideways = left * half_size.dot(left.abs());
        let top = WORLD_UP * self.height();
        [
            base_center - forward + sideways,
            base_center - forward - sideways,
            base_center + forward + sideways,
            base_center + forward - sideways,
            base_center + forward + sideways + top,
            base_center + forward - sideways + top,
        ]
    }
}

/// A solid piece of scenery.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Solid {
    /// An axis-aligned box.
    Box(Aabb),
    /// A ramp.
    Wedge(Wedge),
}

impl Solid {
    /// Smallest axis-aligned box that contains the solid.
    #[must_use]
    pub fn bounds(self) -> Aabb {
        match self {
            Self::Box(bounds) => bounds,
            Self::Wedge(wedge) => wedge.bounds(),
        }
    }

    /// Where the straight line through `origin` along `direction` enters
    /// the solid and where it leaves it, as distances along the direction
    /// counted in its lengths; either is negative when it lies behind the
    /// origin. Nothing when the line misses the solid or only touches it.
    #[must_use]
    pub fn line_span(self, origin: Vec3, direction: Vec3) -> Option<(f32, f32)> {
        let bounds = self.bounds();
        let mut span = (f32::NEG_INFINITY, f32::INFINITY);
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            // Inside the box is behind each of two faces that look away
            // from each other.
            span = clip(span, origin - bounds.max(), direction, axis)?;
            span = clip(span, origin - bounds.min(), direction, -axis)?;
        }
        if let Self::Wedge(wedge) = self {
            let [on_slope, ..] = wedge.corners();
            span = clip(span, origin - on_slope, direction, wedge.slope_normal())?;
        }
        (span.0 < span.1).then_some(span)
    }
}

/// Keeps of the `span` of a line what lies behind a plane: `from_plane`
/// goes from a point of the plane to the origin of the line, and `normal`
/// points out of the side that is cut away. Nothing when the whole line is
/// on that side.
fn clip(span: (f32, f32), from_plane: Vec3, direction: Vec3, normal: Vec3) -> Option<(f32, f32)> {
    let height = from_plane.dot(normal);
    let climb = direction.dot(normal);
    if climb == 0.0 {
        // The line runs along the plane: all of it is on one side.
        return (height < 0.0).then_some(span);
    }
    let crossing = -height / climb;
    Some(if climb > 0.0 {
        (span.0, span.1.min(crossing))
    } else {
        (span.0.max(crossing), span.1)
    })
}

/// A solid piece of scenery and what it is made of.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfacedSolid {
    /// The volume.
    pub solid: Solid,
    /// The name of its surface type, for whoever holds a list of them;
    /// none for the default type.
    pub surface: Option<&'static str>,
}

impl From<Solid> for SurfacedSolid {
    fn from(solid: Solid) -> Self {
        Self {
            solid,
            surface: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f32 = 1e-5;

    fn ramp(rise: Heading) -> Wedge {
        Wedge::new(
            Aabb::from_corners(Vec3::new(1.0, 2.0, 0.0), Vec3::new(5.0, 4.0, 3.0)),
            rise,
        )
    }

    #[test]
    fn a_wedge_measures_its_run_along_the_direction_it_climbs_in() {
        assert!((ramp(Heading::East).run() - 4.0).abs() < TOLERANCE);
        assert!((ramp(Heading::South).run() - 2.0).abs() < TOLERANCE);
        assert!((ramp(Heading::West).height() - 3.0).abs() < TOLERANCE);
    }

    #[test]
    fn the_high_edge_is_on_the_side_the_wedge_climbs_towards() {
        for rise in [Heading::East, Heading::West, Heading::North, Heading::South] {
            let wedge = ramp(rise);
            let corners = wedge.corners();
            let center = wedge.bounds().center();
            for high in &corners[4..] {
                assert!((high.z - 3.0).abs() < TOLERANCE);
                assert!((*high - center).dot(rise.direction()) > 0.0);
            }
            for low in &corners[..4] {
                assert!(low.z.abs() < TOLERANCE);
            }
            for corner in corners {
                let bounds = wedge.bounds();
                assert!(
                    corner.cmpge(bounds.min() - TOLERANCE).all()
                        && corner.cmple(bounds.max() + TOLERANCE).all()
                );
            }
        }
    }

    #[test]
    fn a_line_enters_and_leaves_a_box_where_its_faces_are() {
        let solid = Solid::Box(Aabb::from_corners(
            Vec3::new(1.0, 2.0, 0.0),
            Vec3::new(5.0, 4.0, 3.0),
        ));
        // Square on, from the south.
        let (enters, leaves) = solid.line_span(Vec3::new(3.0, 0.0, 1.0), Vec3::Y).unwrap();
        assert!((enters - 2.0).abs() < TOLERANCE && (leaves - 4.0).abs() < TOLERANCE);
        // At an angle, the way through is longer.
        let slanted = Vec3::new(1.0, 1.0, 0.0).normalize();
        let (enters, leaves) = solid.line_span(Vec3::new(1.5, 1.0, 1.0), slanted).unwrap();
        assert!((leaves - enters - 2.0 * 2.0_f32.sqrt()).abs() < TOLERANCE);
        // From inside, the way in lies behind.
        let (enters, leaves) = solid.line_span(Vec3::new(3.0, 3.0, 1.0), Vec3::Y).unwrap();
        assert!((enters + 1.0).abs() < TOLERANCE && (leaves - 1.0).abs() < TOLERANCE);
        // Beside it, along a face or away from it: nothing.
        assert_eq!(solid.line_span(Vec3::new(6.0, 0.0, 1.0), Vec3::Y), None);
        assert_eq!(solid.line_span(Vec3::new(5.0, 0.0, 1.0), Vec3::Y), None);
        assert_eq!(solid.line_span(Vec3::new(3.0, 0.0, 4.0), Vec3::Y), None);
        // The whole line counts: a box behind the origin is still on it.
        let (enters, leaves) = solid.line_span(Vec3::new(3.0, 6.0, 1.0), Vec3::Y).unwrap();
        assert!((enters + 4.0).abs() < TOLERANCE && (leaves + 2.0).abs() < TOLERANCE);
    }

    #[test]
    fn a_line_leaves_a_wedge_through_its_slope() {
        // Climbs eastwards from X = 1 to a height of 3 at X = 5.
        let solid = Solid::Wedge(ramp(Heading::East));
        // Level, 1.5 m up, towards the east: under the slope from X = 3.
        let (enters, leaves) = solid.line_span(Vec3::new(0.0, 3.0, 1.5), Vec3::X).unwrap();
        assert!((enters - 3.0).abs() < TOLERANCE && (leaves - 5.0).abs() < TOLERANCE);
        // Straight down onto the slope at X = 2, where it is 0.75 m high.
        let (enters, leaves) = solid
            .line_span(Vec3::new(2.0, 3.0, 5.0), Vec3::NEG_Z)
            .unwrap();
        assert!((enters - 4.25).abs() < TOLERANCE && (leaves - 5.0).abs() < TOLERANCE);
        // Above the slope the box of the wedge is empty.
        assert_eq!(solid.line_span(Vec3::new(1.5, 0.0, 2.0), Vec3::Y), None);
    }

    #[test]
    fn the_slope_normal_leans_away_from_the_high_side() {
        let wedge = ramp(Heading::East);
        let normal = wedge.slope_normal();
        assert!((normal.length() - 1.0).abs() < TOLERANCE);
        assert!(normal.z > 0.0 && normal.x < 0.0);
        let corners = wedge.corners();
        assert!((corners[4] - corners[0]).dot(normal).abs() < TOLERANCE);
    }
}
