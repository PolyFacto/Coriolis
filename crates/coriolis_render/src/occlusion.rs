//! The rules that decide what is hidden behind something else.
//!
//! Each frame the graphics card first draws what it remembers as visible,
//! builds a pyramid of depths from the depth buffer it obtained, then
//! judges every instance and every cluster against that pyramid: a ball
//! whose nearest point is farther than everything drawn where it would
//! land on screen is hidden. The shaders apply these rules; they are
//! written here too, in the same terms, so that the property that matters
//! is tested without a graphics card: nothing with a point in front of what
//! is drawn is ever judged hidden. A change to one side is a change to the
//! other.

use coriolis_core::math::{Mat4, Vec3};

use crate::interface::{PYRAMID_BASE_SHIFT, RECTANGLE_MARGIN};
use crate::projection::pixels_as_f32;

/// Depth of the near plane in the depth buffer: nothing is nearer.
const NEAREST_DEPTH: f32 = 1.0;

/// What takes a normalised screen coordinate, from -1 to 1, to a share of
/// the screen, from 0 to 1: a scale, then an offset.
const NDC_TO_SHARE: (f32, f32) = (0.5, 0.5);

/// Number of texels of a level that one texel of the next level covers
/// along each side, when the side is even.
const TEXELS_HALVED: u32 = 2;

/// A size in pixels or in texels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridSize {
    /// Number of columns.
    pub width: u32,
    /// Number of rows.
    pub height: u32,
}

impl GridSize {
    /// The size of the level built from a grid of this size: half as many
    /// texels along each side, and at least one.
    #[must_use]
    pub fn halved(self) -> Self {
        Self {
            width: (self.width / TEXELS_HALVED).max(1),
            height: (self.height / TEXELS_HALVED).max(1),
        }
    }

    /// Number of levels of the pyramid of a depth buffer of this size: the
    /// last one is a single texel.
    #[must_use]
    pub fn pyramid_level_count(self) -> u32 {
        let first = self.halved();
        u32::BITS - first.width.max(first.height).leading_zeros()
    }

    /// The size of one level of the pyramid of a depth buffer of this size.
    #[must_use]
    pub fn pyramid_level(self, level: u32) -> Self {
        let side = |pixels: u32| {
            pixels
                .checked_shr(level + PYRAMID_BASE_SHIFT)
                .unwrap_or(0)
                .max(1)
        };
        Self {
            width: side(self.width),
            height: side(self.height),
        }
    }

    fn texel_count(self) -> usize {
        self.width as usize * self.height as usize
    }

    fn place(self, x: u32, y: u32) -> usize {
        y as usize * self.width as usize + x as usize
    }
}

/// One level of a pyramid of depths.
#[derive(Debug, Clone, PartialEq)]
struct DepthLevel {
    size: GridSize,
    /// Row after row.
    depths: Vec<f32>,
}

/// The texels of a grid that one texel of the level built from it reads
/// along one side: two, and a third when the side is odd, so that the last
/// row or column is not forgotten. None goes beyond the grid.
fn texels_under(texel: u32, source_side: u32) -> impl Iterator<Item = u32> {
    let reach = TEXELS_HALVED + source_side % TEXELS_HALVED;
    (0..reach).map(move |step| (texel * TEXELS_HALVED + step).min(source_side - 1))
}

/// Builds the level under a grid of depths: each texel keeps the farthest
/// depth of the texels it covers, which is the smallest since depth is
/// reversed.
fn reduce(source_size: GridSize, source: &[f32]) -> DepthLevel {
    let size = source_size.halved();
    let mut depths = Vec::with_capacity(size.texel_count());
    for y in 0..size.height {
        for x in 0..size.width {
            let farthest = texels_under(y, source_size.height)
                .flat_map(|source_y| {
                    texels_under(x, source_size.width)
                        .map(move |source_x| source_size.place(source_x, source_y))
                })
                .filter_map(|place| source.get(place))
                .fold(NEAREST_DEPTH, |farthest, depth| farthest.min(*depth));
            depths.push(farthest);
        }
    }
    DepthLevel { size, depths }
}

/// The pyramid of depths of a depth buffer: each level is half the size of
/// the one before, the first being half the size of the depth buffer, and
/// each texel holds the farthest depth of everything it covers.
#[derive(Debug, Clone, PartialEq)]
pub struct DepthPyramid {
    levels: Vec<DepthLevel>,
}

impl DepthPyramid {
    /// Builds the pyramid of a depth buffer given row after row. Nothing
    /// when the buffer is empty or does not hold one depth per pixel.
    #[must_use]
    pub fn build(size: GridSize, depths: &[f32]) -> Option<Self> {
        if size.texel_count() == 0 || depths.len() != size.texel_count() {
            return None;
        }
        let mut levels = vec![reduce(size, depths)];
        for _ in 1..size.pyramid_level_count() {
            let last = levels.last()?;
            levels.push(reduce(last.size, &last.depths));
        }
        Some(Self { levels })
    }

    /// Number of levels.
    #[must_use]
    pub fn level_count(&self) -> u32 {
        u32::try_from(self.levels.len()).unwrap_or(u32::MAX)
    }

    /// The size of a level, when it exists.
    #[must_use]
    pub fn level_size(&self, level: u32) -> Option<GridSize> {
        Some(self.levels.get(level as usize)?.size)
    }

    /// The farthest depth under one texel of a level, when it exists.
    #[must_use]
    pub fn farthest(&self, level: u32, x: u32, y: u32) -> Option<f32> {
        let level = self.levels.get(level as usize)?;
        (x < level.size.width && y < level.size.height)
            .then(|| level.depths.get(level.size.place(x, y)).copied())
            .flatten()
    }
}

/// The texel of a level that holds a pixel of the depth buffer, along one
/// side. Pixels beyond the last texel belong to it: an odd side leaves
/// some.
fn texel_of(pixel: u32, level: u32, level_side: u32) -> u32 {
    pixel
        .checked_shr(level + PYRAMID_BASE_SHIFT)
        .unwrap_or(0)
        .min(level_side.saturating_sub(1))
}

/// The pixels a ball may cover on screen, and how near it comes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Footprint {
    /// The first column and the first row it may cover.
    pub first: [u32; 2],
    /// The last column and the last row it may cover.
    pub last: [u32; 2],
    /// The depth of its nearest point, as the depth buffer stores depths.
    pub nearest_depth: f32,
}

impl Footprint {
    /// The level of a pyramid of that many levels at which the footprint
    /// lies within two texels by two: the finest whose texels are at least
    /// as wide as the footprint.
    #[must_use]
    pub fn level(&self, level_count: u32) -> u32 {
        let extent = (self.last[0] - self.first[0]).max(self.last[1] - self.first[1]);
        // The number of halvings after which a texel is that wide.
        let halvings = if extent <= 1 {
            0
        } else {
            (extent - 1).ilog2() + 1
        };
        (halvings.max(PYRAMID_BASE_SHIFT) - PYRAMID_BASE_SHIFT).min(level_count.saturating_sub(1))
    }

    /// The first and the last texel of a level of that size that hold
    /// pixels of the footprint. At the level [`Self::level`] gives, they
    /// are the same or neighbours.
    #[must_use]
    pub fn texels(&self, level: u32, level_size: GridSize) -> ([u32; 2], [u32; 2]) {
        let texel = |[x, y]: [u32; 2]| {
            [
                texel_of(x, level, level_size.width),
                texel_of(y, level, level_size.height),
            ]
        };
        (texel(self.first), texel(self.last))
    }
}

/// How a camera lays what it sees on a depth buffer. Positions are relative
/// to the camera, in the axes of the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenProjection {
    /// Unit vector towards the right of the screen.
    right: Vec3,
    /// What a distance to the right, divided by the distance ahead, is
    /// multiplied by to give a normalised screen coordinate.
    horizontal_scale: f32,
    /// Unit vector towards the bottom of the screen.
    down: Vec3,
    /// The same as the horizontal scale, downwards.
    vertical_scale: f32,
    /// Unit vector the camera looks along.
    forward: Vec3,
    /// Distance of the near plane.
    near: f32,
    /// Size of the depth buffer.
    size: GridSize,
}

impl ScreenProjection {
    /// Reads the projection from the matrix that takes positions relative
    /// to the camera to clip space, with reversed depth and the far plane
    /// at infinity, for a depth buffer of the given size.
    #[must_use]
    pub fn new(clip_from_camera_relative: Mat4, size: GridSize) -> Self {
        let [x, y, depth, w] = [0, 1, 2, 3].map(|row| clip_from_camera_relative.row(row));
        let (horizontal_scale, vertical_scale) = (x.truncate().length(), y.truncate().length());
        Self {
            right: x.truncate() / horizontal_scale,
            horizontal_scale,
            down: y.truncate() / vertical_scale,
            vertical_scale,
            forward: w.truncate().normalize_or_zero(),
            // Depth is the near distance divided by the distance ahead.
            near: depth.w,
            size,
        }
    }

    /// The right of the screen, then the horizontal scale, as the shaders
    /// take them.
    pub(crate) fn right_and_scale(&self) -> [f32; 4] {
        self.right.extend(self.horizontal_scale).to_array()
    }

    /// The bottom of the screen, then the vertical scale, as the shaders
    /// take them.
    pub(crate) fn down_and_scale(&self) -> [f32; 4] {
        self.down.extend(self.vertical_scale).to_array()
    }

    /// The direction the camera looks along, then the distance of the near
    /// plane, as the shaders take them.
    pub(crate) fn forward_and_near(&self) -> [f32; 4] {
        self.forward.extend(self.near).to_array()
    }

    /// The size of the depth buffer.
    #[must_use]
    pub fn size(&self) -> GridSize {
        self.size
    }

    /// The pixels a ball may cover, with a margin against rounding, and the
    /// depth of its nearest point. Nothing when the ball reaches the near
    /// plane: it may then cover anything.
    #[must_use]
    pub fn footprint(&self, center: Vec3, radius: f32) -> Option<Footprint> {
        let ahead = self.forward.dot(center);
        if ahead - radius <= self.near {
            return None;
        }
        // Seen from above, the ball is a disc and the camera a point: the
        // two lines from the camera that touch the disc bound it sideways.
        // The same holds seen from the side.
        let reach = ahead * ahead - radius * radius;
        let margin = pixels_as_f32(RECTANGLE_MARGIN);
        let bounds = |along: f32, scale: f32, pixels: u32| {
            let root = radius * (along * along + reach).sqrt();
            let pixel = |ratio: f32, margin: f32| {
                let share = ratio * scale * NDC_TO_SHARE.0 + NDC_TO_SHARE.1;
                pixel_index((share * pixels_as_f32(pixels)).floor() + margin, pixels)
            };
            (
                pixel((along * ahead - root) / reach, -margin),
                pixel((along * ahead + root) / reach, margin),
            )
        };
        let (left, right) = bounds(
            self.right.dot(center),
            self.horizontal_scale,
            self.size.width,
        );
        let (top, bottom) = bounds(self.down.dot(center), self.vertical_scale, self.size.height);
        Some(Footprint {
            first: [left, top],
            last: [right, bottom],
            nearest_depth: self.near / (ahead - radius),
        })
    }

    /// Whether a ball is hidden behind what was drawn in the depth buffer
    /// a pyramid was built from: its nearest point is farther than the
    /// farthest depth of the texels its footprint lies in.
    #[must_use]
    pub fn is_hidden(&self, pyramid: &DepthPyramid, center: Vec3, radius: f32) -> bool {
        let Some(footprint) = self.footprint(center, radius) else {
            return false;
        };
        let level = footprint.level(pyramid.level_count());
        let Some(level_size) = pyramid.level_size(level) else {
            return false;
        };
        let (first, last) = footprint.texels(level, level_size);
        let farthest = [
            (first[0], first[1]),
            (last[0], first[1]),
            (first[0], last[1]),
            (last[0], last[1]),
        ]
        .into_iter()
        .filter_map(|(x, y)| pyramid.farthest(level, x, y))
        .fold(NEAREST_DEPTH, f32::min);
        footprint.nearest_depth < farthest
    }
}

/// The pixel a coordinate falls in along a side of that many pixels, or
/// the first or the last when it falls outside.
fn pixel_index(coordinate: f32, pixels: u32) -> u32 {
    let last = pixels_as_f32(pixels.saturating_sub(1));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value was just clamped between zero and the last pixel"
    )]
    let index = coordinate.clamp(0.0, last) as u32;
    index
}

#[cfg(test)]
mod tests {
    use std::f32::consts::PI;

    use coriolis_core::math::ViewAngles;
    use coriolis_core::random::SeededRandom;

    use super::*;
    use crate::projection::{clip_from_view, view_from_camera_relative_world};

    /// The camera of the tests.
    const VERTICAL_FOV: f32 = 1.05;
    const NEAR: f32 = 0.05;

    /// How steeply the cameras of the tests look up or down at most.
    const MAX_PITCH: f32 = 1.2;

    const fn grid(width: u32, height: u32) -> GridSize {
        GridSize { width, height }
    }

    /// Depth buffers of the tests: even, odd, tiny and very flat ones.
    const SIZES: [GridSize; 6] = [
        grid(64, 32),
        grid(37, 19),
        grid(1, 1),
        grid(5, 1),
        grid(100, 3),
        grid(127, 71),
    ];

    struct View {
        projection: ScreenProjection,
        clip_from_camera_relative: Mat4,
        forward: Vec3,
    }

    fn signed(random: &mut SeededRandom) -> f32 {
        random.unit() * 2.0 - 1.0
    }

    fn direction(random: &mut SeededRandom) -> Vec3 {
        loop {
            let candidate = Vec3::new(signed(random), signed(random), signed(random));
            if candidate.length() > 0.1 && candidate.length() <= 1.0 {
                return candidate.normalize();
            }
        }
    }

    fn below(random: &mut SeededRandom, limit: u32) -> u32 {
        u32::try_from(random.draw() % u64::from(limit)).unwrap()
    }

    fn view(random: &mut SeededRandom, size: GridSize) -> View {
        let forward = ViewAngles::new(signed(random) * PI, signed(random) * MAX_PITCH).forward();
        let aspect_ratio = pixels_as_f32(size.width) / pixels_as_f32(size.height);
        let clip_from_camera_relative = clip_from_view(VERTICAL_FOV, aspect_ratio, NEAR)
            * view_from_camera_relative_world(forward);
        View {
            projection: ScreenProjection::new(clip_from_camera_relative, size),
            clip_from_camera_relative,
            forward,
        }
    }

    /// A ball somewhere ahead of the camera of a view, often partly off
    /// the screen.
    fn ball(random: &mut SeededRandom, view: &View) -> (Vec3, f32) {
        let ahead = 0.2 + 60.0 * random.unit() * random.unit();
        let center = view.forward * ahead + direction(random) * ahead * random.unit();
        (center, 0.02 + 3.0 * random.unit() * random.unit())
    }

    /// Where a position relative to the camera lands: its column and its
    /// row, not limited to the screen, and its depth. Worked out through
    /// the matrix, not through the rules under test.
    fn landing(view: &View, position: Vec3) -> Option<([f32; 2], f32)> {
        let clip = view.clip_from_camera_relative * position.extend(1.0);
        let size = view.projection.size();
        (clip.w > 0.0).then(|| {
            (
                [
                    (clip.x / clip.w * 0.5 + 0.5) * pixels_as_f32(size.width),
                    (clip.y / clip.w * 0.5 + 0.5) * pixels_as_f32(size.height),
                ],
                clip.z / clip.w,
            )
        })
    }

    #[test]
    fn the_projection_reads_the_camera_back_from_its_matrix() {
        let mut random = SeededRandom::new(3);
        for _ in 0..50 {
            let view = view(&mut random, SIZES[0]);
            let projection = view.projection;
            assert!(projection.forward.abs_diff_eq(view.forward, 1e-5));
            assert!((projection.near - NEAR).abs() < 1e-6);
            assert!(projection.right.dot(projection.forward).abs() < 1e-5);
            assert!(projection.down.dot(projection.forward).abs() < 1e-5);
            assert!((projection.right.length() - 1.0).abs() < 1e-5);
            assert!((projection.forward_and_near()[3] - NEAR).abs() < 1e-6);
            assert!(projection.right_and_scale()[3] > 0.0 && projection.down_and_scale()[3] > 0.0);
        }
    }

    #[test]
    fn the_rectangle_of_a_ball_holds_every_point_of_the_ball() {
        let mut random = SeededRandom::new(21);
        let (mut judged, mut near) = (0, 0);
        for size in SIZES {
            for _ in 0..40 {
                let view = view(&mut random, size);
                for _ in 0..40 {
                    let (center, radius) = ball(&mut random, &view);
                    let Some(footprint) = view.projection.footprint(center, radius) else {
                        assert!(view.forward.dot(center) - radius <= NEAR * 1.001);
                        near += 1;
                        continue;
                    };
                    judged += 1;
                    assert!(footprint.first[0] <= footprint.last[0]);
                    assert!(footprint.first[1] <= footprint.last[1]);
                    assert!(footprint.last[0] < size.width && footprint.last[1] < size.height);
                    for _ in 0..60 {
                        let point = center + direction(&mut random) * radius * random.unit().sqrt();
                        let ([column, row], depth) = landing(&view, point).unwrap();
                        let column = pixel_index(column.floor(), size.width);
                        let row = pixel_index(row.floor(), size.height);
                        assert!(
                            (footprint.first[0]..=footprint.last[0]).contains(&column)
                                && (footprint.first[1]..=footprint.last[1]).contains(&row),
                            "{point} of the ball {center} {radius} lands at {column} {row}, \
                             outside {footprint:?}"
                        );
                        assert!(depth <= footprint.nearest_depth * 1.0001);
                    }
                }
            }
        }
        assert!(judged > 2000 && near > 20, "{judged} {near}");
    }

    #[test]
    fn a_ball_that_reaches_the_near_plane_is_never_hidden() {
        let mut random = SeededRandom::new(5);
        let size = SIZES[0];
        // Everything is as near as can be: nothing behind it would show.
        let wall = DepthPyramid::build(size, &vec![NEAREST_DEPTH; size.texel_count()]).unwrap();
        let view = view(&mut random, size);
        for (center, radius) in [
            (Vec3::ZERO, 1.0),
            (view.forward * 2.0, 1.96),
            (view.forward * -3.0, 1.0),
            (view.forward * NEAR, 0.01),
        ] {
            assert_eq!(view.projection.footprint(center, radius), None);
            assert!(!view.projection.is_hidden(&wall, center, radius));
        }
        assert!(view.projection.is_hidden(&wall, view.forward * 5.0, 1.0));
    }

    #[test]
    fn the_level_chosen_holds_the_rectangle_in_two_texels_by_two() {
        let mut random = SeededRandom::new(9);
        for size in SIZES.into_iter().chain([grid(1920, 1080)]) {
            let level_count = size.pyramid_level_count();
            assert_eq!(size.pyramid_level(level_count - 1), grid(1, 1));
            for _ in 0..2000 {
                let corner = |random: &mut SeededRandom| {
                    [below(random, size.width), below(random, size.height)]
                };
                let (a, b) = (corner(&mut random), corner(&mut random));
                let footprint = Footprint {
                    first: [a[0].min(b[0]), a[1].min(b[1])],
                    last: [a[0].max(b[0]), a[1].max(b[1])],
                    nearest_depth: 0.5,
                };
                let level = footprint.level(level_count);
                assert!(level < level_count);
                let level_size = size.pyramid_level(level);
                let (first, last) = footprint.texels(level, level_size);
                for side in 0..2 {
                    assert!(
                        last[side] - first[side] <= 1,
                        "{footprint:?} at level {level}"
                    );
                    let texels_wide = [level_size.width, level_size.height][side];
                    assert!(last[side] < texels_wide);
                    // Every pixel of the footprint is held by one of the
                    // two texels.
                    for pixel in footprint.first[side]..=footprint.last[side] {
                        let texel = texel_of(pixel, level, texels_wide);
                        assert!(texel == first[side] || texel == last[side]);
                    }
                }
                // No finer level would do, unless it is the first one.
                let extent = (footprint.last[0] - footprint.first[0])
                    .max(footprint.last[1] - footprint.first[1]);
                assert!(level == 0 || (1 << (level + PYRAMID_BASE_SHIFT - 1)) < extent);
            }
        }
    }

    fn depths(random: &mut SeededRandom, size: GridSize) -> Vec<f32> {
        (0..size.texel_count()).map(|_| random.unit()).collect()
    }

    #[test]
    fn each_level_holds_the_farthest_depth_of_what_is_under_it() {
        let mut random = SeededRandom::new(13);
        assert_eq!(DepthPyramid::build(SIZES[0], &[0.5; 7]), None);
        assert_eq!(DepthPyramid::build(grid(0, 4), &[]), None);
        for size in SIZES {
            let buffer = depths(&mut random, size);
            let pyramid = DepthPyramid::build(size, &buffer).unwrap();
            assert_eq!(pyramid.level_count(), size.pyramid_level_count());
            let farthest_of_all = buffer.iter().copied().fold(NEAREST_DEPTH, f32::min);
            let is_power_of_two = size.width.is_power_of_two() && size.height.is_power_of_two();
            for level in 0..pyramid.level_count() {
                let level_size = pyramid.level_size(level).unwrap();
                assert_eq!(level_size, size.pyramid_level(level));
                // The farthest depth of the pixels each texel holds.
                let mut under = vec![NEAREST_DEPTH; level_size.texel_count()];
                for y in 0..size.height {
                    for x in 0..size.width {
                        let texel = level_size.place(
                            texel_of(x, level, level_size.width),
                            texel_of(y, level, level_size.height),
                        );
                        under[texel] = under[texel].min(buffer[size.place(x, y)]);
                    }
                }
                for y in 0..level_size.height {
                    for x in 0..level_size.width {
                        let kept = pyramid.farthest(level, x, y).unwrap();
                        let expected = under[level_size.place(x, y)];
                        // Never nearer than what it covers; an odd side
                        // makes texels cover a little more than their own.
                        assert!(kept <= expected, "{size:?} level {level} at {x} {y}");
                        assert!(kept >= farthest_of_all);
                        assert!(buffer.contains(&kept));
                        if is_power_of_two {
                            assert!((kept - expected).abs() < f32::EPSILON);
                        }
                    }
                }
                assert_eq!(pyramid.farthest(level, level_size.width, 0), None);
            }
            let top = pyramid.farthest(pyramid.level_count() - 1, 0, 0).unwrap();
            assert!((top - farthest_of_all).abs() < f32::EPSILON);
            assert_eq!(pyramid.level_size(pyramid.level_count()), None);
        }
    }

    /// A depth buffer with a far background and a few walls at various
    /// distances, each a rectangle of pixels.
    fn walls(random: &mut SeededRandom, size: GridSize) -> Vec<f32> {
        let mut buffer = vec![0.0_f32; size.texel_count()];
        for _ in 0..6 {
            let depth = NEAR / (0.5 + 40.0 * random.unit());
            let (left, top) = (below(random, size.width), below(random, size.height));
            let right = (left + 1 + below(random, size.width)).min(size.width);
            let bottom = (top + 1 + below(random, size.height)).min(size.height);
            for y in top..bottom {
                for x in left..right {
                    let place = size.place(x, y);
                    buffer[place] = buffer[place].max(depth);
                }
            }
        }
        buffer
    }

    #[test]
    fn a_ball_with_a_point_in_front_of_everything_is_never_hidden() {
        let mut random = SeededRandom::new(17);
        let (mut hidden, mut shown, mut proven) = (0, 0, 0);
        for size in SIZES {
            for _ in 0..60 {
                let view = view(&mut random, size);
                let buffer = walls(&mut random, size);
                let pyramid = DepthPyramid::build(size, &buffer).unwrap();
                for _ in 0..60 {
                    let (center, radius) = ball(&mut random, &view);
                    let is_hidden = view.projection.is_hidden(&pyramid, center, radius);
                    hidden += usize::from(is_hidden);
                    shown += usize::from(!is_hidden);
                    // The point nearest to the camera, then others.
                    let mut points = vec![center - view.forward * radius];
                    points.extend((0..40).map(|_| center + direction(&mut random) * radius));
                    for point in points {
                        let Some(([column, row], depth)) = landing(&view, point) else {
                            continue;
                        };
                        let is_on_screen = column >= 0.0
                            && row >= 0.0
                            && column < pixels_as_f32(size.width)
                            && row < pixels_as_f32(size.height);
                        if !is_on_screen {
                            continue;
                        }
                        let place = size.place(
                            pixel_index(column.floor(), size.width),
                            pixel_index(row.floor(), size.height),
                        );
                        // Clearly in front of what is drawn at its pixel:
                        // closer than that, rounding decides.
                        if depth > buffer[place] * 1.001 {
                            proven += 1;
                            assert!(
                                !is_hidden,
                                "the ball {center} {radius} is hidden, yet {point} shows at \
                                 {column} {row}"
                            );
                        }
                    }
                }
            }
        }
        // The rule hides something, and not everything.
        assert!(
            hidden > 500 && shown > 500 && proven > 5000,
            "{hidden} {shown} {proven}"
        );
    }
}
