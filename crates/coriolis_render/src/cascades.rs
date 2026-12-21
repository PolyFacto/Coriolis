//! Where the cascades of the shadows of the sun and the moon lie, as
//! Unreal's Cascaded Shadow Maps of a Directional Light: pure mathematics,
//! tested without a graphics card.
//!
//! The view is cut by distance ahead of the camera into four slices. Each
//! fine cascade is a square seen from the light that holds the ball around
//! its slice, so that its size does not change as the camera turns, and
//! overlaps the next by a band in which the two blend. Beyond the last
//! slice, the far cascade, a coarse square around the camera, keeps the
//! shadows of what is large out to its distance, as Unreal's Far Shadow
//! Cascades; it is drawn over several frames, a share of its casters each
//! frame, into a map read only once it is whole.
//!
//! A caster is drawn into a fine cascade only when its shadow may fall into
//! the slice of the view the cascade holds shadows for, and into any
//! cascade only when it covers a texel of it or may hide a character.
//!
//! Every square moves across the world by whole texels of its own and its
//! depth by whole texels too, so that what it shows does not shimmer as the
//! camera moves. Depth is reversed: 1 on the side of the light, 0 on the
//! other, and the depth range of every cascade reaches as far towards the
//! light as the far cascade does, so that what casts a shadow from beyond
//! the ball still does.
//!
//! Only one light casts shadows: the brighter of the two, as it reaches the
//! camera through the atmosphere. The sun wins a tie, and the moon is only
//! brighter at night.

use coriolis_core::math::{Vec2, Vec3, Vec4, WORLD_FORWARD, WORLD_UP};

use crate::atmosphere::{LUMINANCE, METRES_PER_KM, SkyLights, transmitted_illuminance};
use crate::interface::{
    FINE_CASCADE_COUNT, SHADOW_FILTER_SAMPLES, SHADOWED_LIGHT_MOON, SHADOWED_LIGHT_SUN,
    SLICE_PLANE_COUNT,
};
use crate::sky_occlusion::{mixed_bits, unit_share};
use crate::temporal::temporal_share;

/// Number of fine cascades, as a length of arrays.
pub const FINE_CASCADES: usize = FINE_CASCADE_COUNT as usize;

/// Share of the length of the slice of a fine cascade, at its far end, in
/// which it blends into the next cascade, as Unreal's Cascade Transition
/// Fraction.
pub const CASCADE_BLEND_SHARE: f32 = 0.1;

/// Share of the half size of the far cascade, at its edge, in which its
/// shadows fade out, as Unreal's Distance Fadeout Fraction.
pub const FAR_FADE_SHARE: f32 = 0.1;

/// How far the camera may move from where the far cascade was drawn before
/// it is drawn again at once, as a share of its distance.
pub const FAR_MOVE_SHARE: f32 = 0.025;

/// Greatest angle, in radians, the light may turn by before the far cascade
/// is drawn again at once: when the clock is scrolled, or when the moon
/// takes over from the sun.
pub const FAR_TURN_LIMIT: f32 = 0.01;

/// Texels a square may move by when it snaps to its texels, along each
/// side, rounded up.
const SNAP_TEXELS: f32 = 1.0;

/// Texels beyond the radius of the shadow filter it reads: the texel each
/// comparison filters bilinearly with.
const BILINEAR_REACH_TEXELS: f32 = 1.0;

/// Angle between two points of the spiral of the shadow filter, the golden
/// angle, in radians: `TAU × (1 − 1/φ)`.
pub const GOLDEN_ANGLE: f32 = 2.399_963;

/// The weights of interleaved gradient noise (Jimenez 2014): a value from 0
/// to 1 that changes from pixel to pixel without a visible pattern. The
/// shaders use the same (`shaders/sampling.slang`).
const GRADIENT_NOISE: [f32; 3] = [0.067_110_56, 0.005_837_15, 52.982_918];

/// Interleaved gradient noise of the pixel whose centre is `pixel`.
fn gradient_noise(pixel: Vec2) -> f32 {
    let [across, down, scale] = GRADIENT_NOISE;
    (scale * pixel.dot(Vec2::new(across, down)).fract()).fract()
}

/// `noise`, from 0 to 1, moved by the share of frame `temporal_index` of
/// the cycle of the temporal anti-aliasing ([`temporal_share`]) and
/// wrapped from 0 to 1, as `cycled_noise` of `shaders/sampling.slang`.
fn cycled_noise(noise: f32, temporal_index: u32) -> f32 {
    (noise + temporal_share(temporal_index)).fract()
}

/// The interleaved gradient noise of the pixel whose centre is `pixel`,
/// moved by the share of frame `temporal_index` of the cycle of the
/// temporal anti-aliasing ([`temporal_share`]) and wrapped from 0 to 1, as
/// `temporal_noise` of `shaders/sampling.slang`, which also starts the
/// march of contact shadows by it. Over the cycle each pixel takes every
/// sixteenth of the range once, so that the frames of a cycle bring every
/// pixel to the same mean, whatever its noise: the pattern of the noise,
/// diagonal stripes among it, is gone from what the anti-aliasing gathers.
/// In the first frame, the only one drawn while the anti-aliasing is off,
/// it is the noise of the pixel itself.
#[must_use]
pub fn temporal_noise(pixel: Vec2, temporal_index: u32) -> f32 {
    cycled_noise(gradient_noise(pixel), temporal_index)
}

/// A value from 0 to 1 that changes from pixel to pixel without a pattern:
/// the bits of the coordinates of the pixel whose centre is `pixel` mixed,
/// as `pixel_noise` of `shaders/sampling.slang`. Unlike interleaved
/// gradient noise, it has no diagonal stripes, which the disc of the shadow
/// filter drew on surfaces the light grazes.
#[must_use]
pub fn pixel_noise(pixel: Vec2) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the centre of a pixel of the screen, whose whole part is its place"
    )]
    let (x, y) = (pixel.x as u32, pixel.y as u32);
    unit_share(mixed_bits(x.wrapping_add(mixed_bits(y))))
}

/// The noise the disc of the shadow filter turns by at the pixel whose
/// centre is `pixel` in frame `temporal_index` of the cycle of the temporal
/// anti-aliasing, as `disc_noise` of `shaders/sampling.slang`: its
/// [`pixel_noise`], moved by the share of the frame, so that over the cycle
/// each pixel takes every sixteenth of the range once.
#[must_use]
pub fn disc_noise(pixel: Vec2, temporal_index: u32) -> f32 {
    cycled_noise(pixel_noise(pixel), temporal_index)
}

/// Where comparison `index` of the shadow filter reads, as a share of its
/// radius, for a pixel whose pattern is turned by `rotation` radians: the
/// points of a Vogel disc, a spiral by the golden angle, each at the root
/// of its share of the area so that they cover the disc evenly. The shader
/// of the shadows reads the same points.
#[must_use]
pub fn filter_sample(index: u32, rotation: f32) -> Vec2 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a handful of comparisons, which a float holds exactly"
    )]
    let (place, count) = (index as f32, SHADOW_FILTER_SAMPLES as f32);
    let radius = ((place + 0.5) / count).sqrt();
    let angle = place.mul_add(GOLDEN_ANGLE, rotation);
    Vec2::new(angle.cos(), angle.sin()) * radius
}

/// The angle, in radians, by which the pattern of the shadow filter is
/// turned at the pixel whose centre is `pixel` in frame `temporal_index`
/// of the cycle of the temporal anti-aliasing: [`disc_noise`] over a full
/// turn, different from a pixel to its neighbours so that the steps of the
/// shadow maps become a fine grain, and from a frame to the next, a
/// sixteenth of a turn apart or more, so that the anti-aliasing smooths the
/// grain away. The same for the sun, the moon, and point and spot lights.
#[must_use]
pub fn filter_rotation(pixel: Vec2, temporal_index: u32) -> f32 {
    disc_noise(pixel, temporal_index) * std::f32::consts::TAU
}

/// The steepest a surface is taken to be as a light sees it: how far its
/// depth towards the light changes over a metre across the light. A
/// surface that faces the light at more than about 84 degrees is taken as
/// this steep: it gets almost no light, and its depth would change too fast
/// for any bias. The shaders use the same (`shaders/shadow.slang`).
pub const MAX_RECEIVER_SLOPE: f32 = 10.0;

/// The sine of the angle between the unit normal `outwards` of a surface,
/// on the side the light reaches, and `to_light`, a unit vector: 0 facing
/// the light, 1 grazed. The normal bias grows with it, as Unreal's Shadow
/// Slope Bias; the depth bias does not, each comparison being made against
/// the plane of the surface ([`receiver_slope`]).
#[must_use]
pub fn grazing_sine(outwards: Vec3, to_light: Vec3) -> f32 {
    let facing = outwards.dot(to_light).clamp(0.0, 1.0);
    facing.mul_add(-facing, 1.0).max(0.0).sqrt()
}

/// How far the depth towards the light of the plane of a surface of unit
/// normal `outwards`, on the side the light reaches, changes over a metre
/// along `across` and `up`, two unit vectors across the light towards
/// `to_light`; its length held to [`MAX_RECEIVER_SLOPE`]. Each comparison
/// of the shadow filter is made against this plane where it reads.
#[must_use]
pub fn receiver_slope(outwards: Vec3, to_light: Vec3, across: Vec3, up: Vec3) -> Vec2 {
    let facing = outwards.dot(to_light).clamp(0.0, 1.0);
    let tangent = Vec2::new(outwards.dot(across), outwards.dot(up));
    let length = tangent.length();
    if length < MAX_RECEIVER_SLOPE * facing {
        -tangent / facing
    } else if length > 0.0 {
        -tangent * (MAX_RECEIVER_SLOPE / length)
    } else {
        Vec2::ZERO
    }
}

/// One comparison of the shadow filter: where it reads the map, from 0 to 1
/// across and up, and the depth it compares with, lit when that is at
/// least what the map holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilterTap {
    /// Where it reads, from 0 to 1 across and up the map.
    pub place: Vec2,
    /// The depth it compares with.
    pub reference: f32,
}

/// The comparisons of the shadow filter of `cascade` for the point `point`
/// of the world, on a surface of unit normal `normal`, the filter turned by
/// `rotation` radians, as `cascade_visibility` of `shaders/shadow.slang`
/// makes them: the point pushed out of its surface by the normal bias,
/// grown as the light grazes ([`grazing_sine`]), its depth towards the
/// light by the depth bias, each comparison against the plane of the
/// surface ([`receiver_slope`]).
#[must_use]
pub fn filter_taps(
    cascade: &Cascade,
    point: Vec3,
    normal: Vec3,
    settings: &ShadowSettings,
    rotation: f32,
) -> Vec<FilterTap> {
    let basis = cascade.basis;
    let texel = cascade.texel();
    let outwards = if normal.dot(basis.to_light) < 0.0 {
        -normal
    } else {
        normal
    };
    let pushed =
        point + outwards * (settings.normal_bias * grazing_sine(outwards, basis.to_light) * texel);
    let clip = cascade.clip_of(pushed);
    let place = clip.truncate() * 0.5 + Vec2::splat(0.5);
    let depth_scale = 1.0 / cascade.depth_span();
    let reference = clip.z + settings.depth_bias * texel * depth_scale;
    let side = resolution_as_f32(cascade.resolution);
    let radius = settings.filter_radius / side;
    let depth_per_place = receiver_slope(outwards, basis.to_light, basis.across, basis.up)
        * (texel * side * depth_scale);
    (0..SHADOW_FILTER_SAMPLES)
        .map(|index| {
            let offset = filter_sample(index, rotation) * radius;
            FilterTap {
                place: place + offset,
                reference: reference + depth_per_place.dot(offset),
            }
        })
        .collect()
}

/// Texels around a point the shadow filter of `settings` reads.
fn filter_reach_texels(settings: &ShadowSettings) -> f32 {
    settings.filter_radius + BILINEAR_REACH_TEXELS
}

/// Below this cosine between the light and the vertical, the light basis
/// is built around the vertical; above it, around north.
const VERTICAL_LIGHT_COSINE: f32 = 0.999;

/// How shadows are drawn, as the server's lighting values give them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowSettings {
    /// Where each fine cascade ends, in metres ahead of the camera, the
    /// nearest first.
    pub cascade_ends: [f32; FINE_CASCADES],
    /// How far from the camera the far cascade keeps shadows, in metres.
    pub far_distance: f32,
    /// The far cascade is drawn again every this many frames.
    pub far_interval: u32,
    /// How far the shadow test is pushed towards the light, in texels.
    pub depth_bias: f32,
    /// How far the point tested is pushed out of its surface, in texels.
    pub normal_bias: f32,
    /// Radius of the disc the shadow filter reads, in texels.
    pub filter_radius: f32,
    /// Length of the contact shadows, in metres; 0 switches them off.
    pub contact_length: f32,
}

/// Texels along each side of the shadow maps, a quality setting of the
/// client: it changes how sharp shadows are, never how far they reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShadowResolutions {
    /// Each fine cascade.
    pub cascades: u32,
    /// The far cascade.
    pub far: u32,
    /// The map of each spot light.
    pub spot: u32,
    /// Each of the six faces of the map of each point light.
    pub point: u32,
}

/// Resolutions the renderer starts with, before the client gives its own.
pub const DEFAULT_SHADOW_RESOLUTIONS: ShadowResolutions = ShadowResolutions {
    cascades: 2048,
    far: 4096,
    spot: 1024,
    point: 512,
};

/// Which light casts the shadows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadowedLight {
    /// The sun.
    Sun,
    /// The moon.
    Moon,
}

impl ShadowedLight {
    /// The brighter of the two lights as it reaches `camera` through the
    /// atmosphere; the sun on a tie.
    #[must_use]
    pub fn of(lights: &SkyLights, camera: Vec3) -> Self {
        let altitude = camera.z / METRES_PER_KM;
        let brightness = |light| transmitted_illuminance(light, altitude).dot(LUMINANCE);
        if brightness(&lights.moon) > brightness(&lights.sun) {
            Self::Moon
        } else {
            Self::Sun
        }
    }

    /// The unit vector towards this light.
    #[must_use]
    pub fn direction(self, lights: &SkyLights) -> Vec3 {
        match self {
            Self::Sun => lights.sun.unit_direction(),
            Self::Moon => lights.moon.unit_direction(),
        }
    }

    /// Its number in the shaders.
    pub(crate) fn code(self) -> u32 {
        match self {
            Self::Sun => SHADOWED_LIGHT_SUN,
            Self::Moon => SHADOWED_LIGHT_MOON,
        }
    }
}

/// The axes the light sees the world along: across and up its shadow maps,
/// and towards it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightBasis {
    /// Across the shadow maps.
    pub across: Vec3,
    /// Up the shadow maps.
    pub up: Vec3,
    /// Towards the light.
    pub to_light: Vec3,
}

impl LightBasis {
    /// The axes of a light towards `to_light`, a unit vector. They depend
    /// on nothing else, so that the texels of a cascade stay where they are
    /// in the world as the camera moves and turns.
    #[must_use]
    pub fn towards(to_light: Vec3) -> Self {
        let reference = if to_light.dot(WORLD_UP).abs() < VERTICAL_LIGHT_COSINE {
            WORLD_UP
        } else {
            WORLD_FORWARD
        };
        let across = reference.cross(to_light).normalize();
        let up = to_light.cross(across);
        Self {
            across,
            up,
            to_light,
        }
    }

    /// `point` in these axes.
    #[must_use]
    pub fn of(&self, point: Vec3) -> Vec3 {
        Vec3::new(
            point.dot(self.across),
            point.dot(self.up),
            point.dot(self.to_light),
        )
    }
}

/// One cascade: a box seen from the light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cascade {
    /// The axes of the light it was placed in.
    pub basis: LightBasis,
    /// Its centre in those axes, in metres from the origin of the world,
    /// on whole texels.
    pub centre: Vec3,
    /// Half the side of its square, in metres.
    pub half_size: f32,
    /// How far its depth reaches from its centre: away from the light, then
    /// towards it, in metres.
    pub depth_reach: (f32, f32),
    /// Texels along each side.
    pub resolution: u32,
}

impl Cascade {
    /// A cascade of `resolution` texels whose square holds the ball of
    /// `radius` around `centre`, in the world, with room for the texel it
    /// snaps by, the filter and the normal bias of `settings`; snapped to
    /// its texels; reaching `reach` metres towards the light beyond the
    /// ball.
    #[must_use]
    pub fn around(
        basis: LightBasis,
        centre: Vec3,
        radius: f32,
        reach: f32,
        resolution: u32,
        settings: &ShadowSettings,
    ) -> Self {
        let margin = SNAP_TEXELS + filter_reach_texels(settings) + settings.normal_bias;
        let texels = resolution_as_f32(resolution);
        let half_size = radius * texels / (texels - 2.0 * margin);
        let texel = 2.0 * half_size / texels;
        let snapped = (basis.of(centre) / texel).round() * texel;
        Self {
            basis,
            centre: snapped,
            half_size,
            depth_reach: (half_size, half_size + reach),
            resolution,
        }
    }

    /// Size of one of its texels, in metres.
    #[must_use]
    pub fn texel(&self) -> f32 {
        2.0 * self.half_size / resolution_as_f32(self.resolution)
    }

    /// How deep it is, in metres.
    #[must_use]
    pub fn depth_span(&self) -> f32 {
        self.depth_reach.0 + self.depth_reach.1
    }

    /// The first three rows of the matrix that takes a position relative
    /// to `camera`, in the axes of the world, to its clip space: across and
    /// up from -1 to 1, then depth from 0, away from the light, to 1. The
    /// part that does not depend on the position is worked out from the
    /// camera and the centre apart, so that precision holds far from the
    /// origin of the world.
    #[must_use]
    pub fn rows(&self, camera: Vec3) -> [Vec4; 3] {
        let offset = self.basis.of(camera) - self.centre;
        let scale = 1.0 / self.half_size;
        let depth_scale = 1.0 / self.depth_span();
        [
            (self.basis.across * scale).extend(offset.x * scale),
            (self.basis.up * scale).extend(offset.y * scale),
            (self.basis.to_light * depth_scale)
                .extend((offset.z + self.depth_reach.0) * depth_scale),
        ]
    }

    /// Where a point of the world falls in its clip space.
    #[must_use]
    pub fn clip_of(&self, point: Vec3) -> Vec3 {
        let local = self.basis.of(point) - self.centre;
        Vec3::new(
            local.x / self.half_size,
            local.y / self.half_size,
            (local.z + self.depth_reach.0) / self.depth_span(),
        )
    }
}

/// A resolution as a float.
fn resolution_as_f32(resolution: u32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "shadow maps are far below the 2^24 texels a float counts exactly"
    )]
    let texels = resolution as f32;
    texels
}

/// The view the cascades follow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CascadeView {
    /// Where the camera is in the world.
    pub position: Vec3,
    /// Unit vector it looks along.
    pub forward: Vec3,
    /// Vertical field of view, in radians.
    pub vertical_fov: f32,
    /// Width over height of the picture.
    pub aspect_ratio: f32,
}

/// Where the slice of each fine cascade starts, in metres ahead of the
/// camera: the first at the camera, each other where the one before begins
/// to blend into it.
#[must_use]
pub fn slice_starts(settings: &ShadowSettings) -> [f32; FINE_CASCADES] {
    std::array::from_fn(|cascade| {
        cascade
            .checked_sub(1)
            .map_or(0.0, |before| blend_start(settings, before))
    })
}

/// Where fine cascade `cascade` starts to blend into the next, in metres
/// ahead of the camera.
#[must_use]
pub fn blend_start(settings: &ShadowSettings, cascade: usize) -> f32 {
    let end = settings.cascade_ends[cascade];
    let start = cascade
        .checked_sub(1)
        .map_or(0.0, |before| settings.cascade_ends[before]);
    end - CASCADE_BLEND_SHARE * (end - start)
}

/// The ball around the slice of the view from `near` to `far` metres
/// ahead of the camera: its distance ahead of the camera and its radius.
/// The same whatever way the camera looks.
#[must_use]
pub fn slice_ball(view: &CascadeView, near: f32, far: f32) -> (f32, f32) {
    let tangent = (view.vertical_fov * 0.5).tan();
    // Square of the tangent of the angle from the axis to a corner.
    let corner = tangent * tangent * (1.0 + view.aspect_ratio * view.aspect_ratio);
    let ahead = ((near + far) * (1.0 + corner) * 0.5).min(far);
    let radius = ((far - ahead) * (far - ahead) + far * far * corner).sqrt();
    (ahead, radius)
}

/// The fine cascades of a frame, nearest first.
#[must_use]
pub fn fine_cascades(
    view: &CascadeView,
    basis: LightBasis,
    settings: &ShadowSettings,
    resolution: u32,
) -> [Cascade; FINE_CASCADES] {
    let starts = slice_starts(settings);
    std::array::from_fn(|cascade| {
        let (ahead, radius) = slice_ball(view, starts[cascade], settings.cascade_ends[cascade]);
        Cascade::around(
            basis,
            view.position + view.forward * ahead,
            radius,
            settings.far_distance,
            resolution,
            settings,
        )
    })
}

/// The smallest a caster may be, in texels of a cascade, before it is left
/// out of it: what covers less than a texel makes no shadow the map can
/// hold. Only what may be left out at all for looking small is: never
/// what may hide a character, as the rule of `vanishing.rs` says.
pub const SMALL_CASTER_TEXELS: f32 = 1.0;

/// Number of planes that bound a slice of the view.
pub const SLICE_PLANES: usize = SLICE_PLANE_COUNT as usize;

/// The planes that bound the slice of the view from `near` to `far` metres
/// ahead of the camera, each pushed out by `margin` metres: near, far, left,
/// right, bottom and top. Each is a unit vector that points inside, then
/// the distance of the camera from it, positions relative to the camera.
/// When the camera looks straight up or down, the sides bound nothing.
#[must_use]
pub fn slice_planes(view: &CascadeView, near: f32, far: f32, margin: f32) -> [Vec4; SLICE_PLANES] {
    let forward = view.forward;
    let near_plane = forward.extend(margin - near);
    let far_plane = (-forward).extend(far + margin);
    let right = forward.cross(WORLD_UP);
    if right.length_squared() <= f32::EPSILON {
        return [
            near_plane,
            far_plane,
            Vec4::ZERO,
            Vec4::ZERO,
            Vec4::ZERO,
            Vec4::ZERO,
        ];
    }
    let right = right.normalize();
    let up = right.cross(forward);
    let vertical = (view.vertical_fov * 0.5).tan();
    let horizontal = vertical * view.aspect_ratio;
    let side = |inside: Vec3| inside.normalize().extend(margin);
    [
        near_plane,
        far_plane,
        side(forward * horizontal + right),
        side(forward * horizontal - right),
        side(forward * vertical + up),
        side(forward * vertical - up),
    ]
}

/// The planes of the slice each fine cascade of `cascades` holds shadows
/// for, seen as `view`, widened by what is read around a point: the texel
/// it may snap by, the filter and the normal bias, in its own texels.
#[must_use]
pub fn fine_slice_planes(
    view: &CascadeView,
    settings: &ShadowSettings,
    cascades: &[Cascade; FINE_CASCADES],
) -> [[Vec4; SLICE_PLANES]; FINE_CASCADES] {
    let starts = slice_starts(settings);
    std::array::from_fn(|cascade| {
        let margin = (SNAP_TEXELS + filter_reach_texels(settings) + settings.normal_bias)
            * cascades[cascade].texel();
        slice_planes(
            view,
            starts[cascade],
            settings.cascade_ends[cascade],
            margin,
        )
    })
}

/// Whether a ball placed relative to the camera, of `center` and `radius`,
/// may cast a shadow into the slice bound by `planes` from a light towards
/// `to_light`: false when it lies wholly outside one of the planes and its
/// shadow, which goes away from the light, only goes farther out.
#[must_use]
pub fn may_cast_into(planes: &[Vec4], to_light: Vec3, center: Vec3, radius: f32) -> bool {
    !planes.iter().any(|plane| {
        let inside = plane.truncate();
        inside.dot(center) + plane.w < -radius && inside.dot(to_light) >= 0.0
    })
}

/// Half the side of the square of the far cascade before its margins, in
/// metres: room for its distance, for the camera to move before it is
/// drawn again, and for its fade.
#[must_use]
pub fn far_radius(settings: &ShadowSettings) -> f32 {
    settings.far_distance * (1.0 + FAR_MOVE_SHARE) / (1.0 - FAR_FADE_SHARE)
}

/// The far cascade drawn from `camera`.
#[must_use]
pub fn far_cascade(
    camera: Vec3,
    basis: LightBasis,
    settings: &ShadowSettings,
    resolution: u32,
) -> Cascade {
    Cascade::around(
        basis,
        camera,
        far_radius(settings),
        settings.far_distance,
        resolution,
        settings,
    )
}

/// Where the shadows of the far cascade start to fade out and where they
/// are gone, as distances from its centre in clip coordinates. Everything
/// within its distance of a camera that moved no farther than it may before
/// the cascade is drawn again is short of the fade.
#[must_use]
pub fn far_fade(cascade: &Cascade, settings: &ShadowSettings) -> (f32, f32) {
    let start = (far_radius(settings) * (1.0 - FAR_FADE_SHARE) + SNAP_TEXELS * cascade.texel())
        / cascade.half_size;
    (start, readable_extent(cascade, settings))
}

/// What a map of the far cascade holds or will hold.
#[derive(Debug, Clone, Copy, PartialEq)]
struct FarMap {
    cascade: Cascade,
    /// Where the camera was when it was placed.
    camera: Vec3,
    settings: ShadowSettings,
    /// The layer of the map of the far cascade it is drawn into.
    layer: u32,
}

impl FarMap {
    /// Whether the map may still be read from `camera` with the light along
    /// `basis`, `settings` and `resolution`: drawn with the same values,
    /// the camera not farther than it may move, the light not turned more
    /// than it may.
    fn holds(
        &self,
        camera: Vec3,
        basis: LightBasis,
        settings: &ShadowSettings,
        resolution: u32,
    ) -> bool {
        self.settings == *settings
            && self.cascade.resolution == resolution
            && camera.distance(self.camera) <= settings.far_distance * FAR_MOVE_SHARE
            && self.cascade.basis.to_light.angle_between(basis.to_light) <= FAR_TURN_LIMIT
    }
}

/// Number of layers of the map of the far cascade: one read while the other
/// is drawn.
pub const FAR_LAYERS: u32 = 2;

/// What a frame draws into the far cascade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FarDrawing {
    /// The layer of the map it is drawn into.
    pub layer: u32,
    /// The share of its casters the frame draws, from 0.
    pub part: u32,
    /// Number of shares its casters are drawn in, one a frame.
    pub part_count: u32,
}

impl FarDrawing {
    /// Whether the frame starts the map, which it clears first.
    #[must_use]
    pub fn starts(&self) -> bool {
        self.part == 0
    }

    /// Whether the frame ends the map, which it reads from then on.
    #[must_use]
    pub fn ends(&self) -> bool {
        self.part + 1 >= self.part_count
    }
}

/// The far cascade of a frame: the one it reads, and what it draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FarFrame {
    /// The cascade read.
    pub read: Cascade,
    /// The layer of the map that holds it.
    pub read_layer: u32,
    /// The cascade drawn.
    pub drawn: Cascade,
    /// What the frame draws of it.
    pub drawing: FarDrawing,
}

/// The far cascade of the frames, drawn as Unreal's Far Shadow Cascades are
/// but spread over frames: while one map is read, the next is drawn into
/// the other layer, a share of its casters each frame over
/// `far_interval` frames, then read in its turn from the frame that draws
/// its last share. A map is drawn whole in one frame only when no map may
/// be read: at first, when the camera or the light moved too far for the
/// one read, or when its values changed.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FarCascade {
    /// The map read.
    read: Option<FarMap>,
    /// The map being drawn and the share its next frame draws.
    drawing: Option<(FarMap, u32)>,
}

impl FarCascade {
    /// A far cascade never drawn.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets what was drawn: the next frame draws a map whole.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    /// The far cascade of a frame seen from `camera` with the light along
    /// `basis`: what it reads, and what it draws.
    pub fn next(
        &mut self,
        camera: Vec3,
        basis: LightBasis,
        settings: &ShadowSettings,
        resolution: u32,
    ) -> FarFrame {
        let place = |layer| FarMap {
            cascade: far_cascade(camera, basis, settings, resolution),
            camera,
            settings: *settings,
            layer,
        };
        let Some(read) = self
            .read
            .filter(|read| read.holds(camera, basis, settings, resolution))
        else {
            // Nothing may be read: a map is drawn whole and read at once.
            let layer = self.read.map_or(0, |read| (read.layer + 1) % FAR_LAYERS);
            let map = place(layer);
            *self = Self {
                read: Some(map),
                drawing: None,
            };
            return FarFrame {
                read: map.cascade,
                read_layer: layer,
                drawn: map.cascade,
                drawing: FarDrawing {
                    layer,
                    part: 0,
                    part_count: 1,
                },
            };
        };
        let part_count = settings.far_interval.max(1);
        let (map, part) = self
            .drawing
            .filter(|(map, _)| map.holds(camera, basis, settings, resolution))
            .unwrap_or_else(|| (place((read.layer + 1) % FAR_LAYERS), 0));
        let drawing = FarDrawing {
            layer: map.layer,
            part,
            part_count,
        };
        if drawing.ends() {
            self.read = Some(map);
            self.drawing = None;
        } else {
            self.drawing = Some((map, part + 1));
        }
        let read = self.read.unwrap_or(read);
        FarFrame {
            read: read.cascade,
            read_layer: read.layer,
            drawn: map.cascade,
            drawing,
        }
    }
}

/// The share of the casters of the far cascade that instance `instance` of
/// a batch belongs to, when the cascade is drawn in `part_count` shares:
/// every run of an instance in the same share, so that the level of detail
/// it shows when its share is drawn is drawn whole.
#[must_use]
pub fn far_part_of(instance: u32, part_count: u32) -> u32 {
    instance % part_count.max(1)
}

/// How far from the centre of a cascade, in clip coordinates, a point may
/// be read with the filter and the normal bias kept inside it.
#[must_use]
pub fn readable_extent(cascade: &Cascade, settings: &ShadowSettings) -> f32 {
    1.0 - (filter_reach_texels(settings) + settings.normal_bias) * cascade.texel()
        / cascade.half_size
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_3;

    use super::*;
    use crate::atmosphere::AtmosphereLight;
    use crate::temporal::TEMPORAL_CYCLE;

    const SETTINGS: ShadowSettings = ShadowSettings {
        cascade_ends: [4.0, 15.0, 50.0, 150.0],
        far_distance: 1000.0,
        far_interval: 4,
        depth_bias: 1.0,
        normal_bias: 1.5,
        filter_radius: 2.0,
        contact_length: 0.25,
    };

    const RESOLUTIONS: ShadowResolutions = DEFAULT_SHADOW_RESOLUTIONS;

    /// Steps of the walk through the view and around the camera in each
    /// direction.
    const STEPS: u32 = 24;

    fn view(position: Vec3, forward: Vec3) -> CascadeView {
        CascadeView {
            position,
            forward: forward.normalize(),
            vertical_fov: FRAC_PI_3,
            aspect_ratio: 16.0 / 9.0,
        }
    }

    fn lights() -> [Vec3; 4] {
        [
            Vec3::new(0.3, -0.5, 0.8),
            Vec3::new(-0.9, 0.1, 0.05),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.01, 0.02, -1.0),
        ]
        .map(Vec3::normalize)
    }

    fn views() -> [CascadeView; 3] {
        [
            view(Vec3::new(12.0, -40.0, 1.8), Vec3::new(1.0, 0.2, -0.1)),
            view(Vec3::new(-3000.0, 2500.0, 60.0), Vec3::new(-0.3, -1.0, 0.4)),
            view(Vec3::new(0.5, 0.5, 300.0), Vec3::new(0.0, 0.1, -1.0)),
        ]
    }

    fn step_share(step: u32, steps: u32) -> f32 {
        #[expect(clippy::cast_precision_loss, reason = "small counts")]
        let share = step as f32 / steps as f32;
        share
    }

    /// Points of the view `distance` metres ahead of the camera: its
    /// centre, the middle of its edges and its corners.
    fn points_at(view: &CascadeView, distance: f32) -> Vec<Vec3> {
        let across = view.forward.cross(WORLD_UP).normalize();
        let up = across.cross(view.forward);
        let tangent = (view.vertical_fov * 0.5).tan();
        let mut points = Vec::new();
        for x in [-1.0, 0.0, 1.0] {
            for y in [-1.0, 0.0, 1.0] {
                let lateral = across * (x * tangent * view.aspect_ratio) + up * (y * tangent);
                points.push(view.position + (view.forward + lateral) * distance);
            }
        }
        points
    }

    fn is_readable(cascade: &Cascade, point: Vec3) -> bool {
        let clip = cascade.clip_of(point);
        let extent = readable_extent(cascade, &SETTINGS);
        clip.x.abs() <= extent && clip.y.abs() <= extent && (0.0..=1.0).contains(&clip.z)
    }

    #[test]
    fn the_fine_cascades_cover_the_view_to_their_ends_without_a_gap() {
        for view in views() {
            for to_light in lights() {
                let basis = LightBasis::towards(to_light);
                let cascades = fine_cascades(&view, basis, &SETTINGS, RESOLUTIONS.cascades);
                let starts = slice_starts(&SETTINGS);
                for cascade in 0..FINE_CASCADES {
                    let (start, end) = (starts[cascade], SETTINGS.cascade_ends[cascade]);
                    for step in 0..=STEPS {
                        let distance = start + (end - start) * step_share(step, STEPS);
                        for point in points_at(&view, distance) {
                            assert!(
                                is_readable(&cascades[cascade], point),
                                "cascade {cascade} at {distance} m"
                            );
                        }
                    }
                }
                // Each slice starts where the one before blends: together
                // they leave nothing between the camera and the last end.
                assert!(starts[0] <= 0.0);
                for (before, start) in starts[1..].iter().enumerate() {
                    assert!(*start < SETTINGS.cascade_ends[before]);
                    assert!((start - blend_start(&SETTINGS, before)).abs() < f32::EPSILON);
                }
            }
        }
    }

    #[test]
    fn a_cascade_keeps_its_size_as_the_camera_turns() {
        let basis = LightBasis::towards(lights()[0]);
        let ahead = fine_cascades(
            &view(Vec3::ZERO, Vec3::X),
            basis,
            &SETTINGS,
            RESOLUTIONS.cascades,
        );
        let behind = fine_cascades(
            &view(Vec3::ZERO, Vec3::new(-0.2, 1.0, 0.6)),
            basis,
            &SETTINGS,
            RESOLUTIONS.cascades,
        );
        for (one, other) in ahead.iter().zip(&behind) {
            assert!((one.half_size - other.half_size).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn the_far_cascade_covers_its_distance_until_it_is_drawn_again() {
        for to_light in lights() {
            let basis = LightBasis::towards(to_light);
            let drawn_from = Vec3::new(-1200.0, 800.0, 30.0);
            let cascade = far_cascade(drawn_from, basis, &SETTINGS, RESOLUTIONS.far);
            let (fade_start, fade_end) = far_fade(&cascade, &SETTINGS);
            assert!(fade_start < fade_end && fade_end < 1.0);
            let moved = SETTINGS.far_distance * FAR_MOVE_SHARE;
            for camera in [
                drawn_from,
                drawn_from + Vec3::new(moved, 0.0, 0.0),
                drawn_from + Vec3::new(0.0, -0.6, 0.8) * moved,
            ] {
                for step in 0..STEPS {
                    let turn = std::f32::consts::TAU * step_share(step, STEPS);
                    for slope in [-1.0_f32, -0.5, 0.0, 0.5, 1.0] {
                        let direction = Vec3::new(turn.cos(), turn.sin(), slope).normalize();
                        let point = camera + direction * SETTINGS.far_distance;
                        let clip = cascade.clip_of(point);
                        assert!(clip.x.abs().max(clip.y.abs()) <= fade_start);
                        assert!((0.0..=1.0).contains(&clip.z));
                    }
                }
            }
        }
    }

    #[test]
    fn what_casts_from_up_to_the_far_distance_towards_the_light_is_in_depth() {
        let to_light = lights()[0];
        let basis = LightBasis::towards(to_light);
        let camera = Vec3::new(5.0, 5.0, 2.0);
        let cascade = fine_cascades(
            &view(camera, Vec3::X),
            basis,
            &SETTINGS,
            RESOLUTIONS.cascades,
        )[0];
        let centre = camera + Vec3::X * slice_ball(&view(camera, Vec3::X), 0.0, 4.0).0;
        let caster = centre + to_light * SETTINGS.far_distance;
        assert!((0.0..=1.0).contains(&cascade.clip_of(caster).z));
        // The receiver lies deeper than what casts on it.
        assert!(cascade.clip_of(centre).z < cascade.clip_of(caster).z);
    }

    #[test]
    fn a_snapped_cascade_does_not_move_when_the_camera_moves_less_than_a_texel() {
        let settings = SETTINGS;
        let basis = LightBasis::towards(lights()[0]);
        let forward = Vec3::new(1.0, 0.3, -0.1);
        let start = Vec3::new(130.7, -48.2, 1.8);
        for cascade in 0..FINE_CASCADES {
            let first = fine_cascades(
                &view(start, forward),
                basis,
                &settings,
                RESOLUTIONS.cascades,
            )[cascade];
            let texel = first.texel();
            // The camera is placed so that the centre of the cascade falls
            // on the middle of a texel along each axis.
            let (ahead, _) = slice_ball(
                &view(start, forward),
                slice_starts(&settings)[cascade],
                settings.cascade_ends[cascade],
            );
            let raw = basis.of(start + view(start, forward).forward * ahead);
            let offset = (raw / texel).round() * texel - raw;
            let camera =
                start + basis.across * offset.x + basis.up * offset.y + basis.to_light * offset.z;
            let still = fine_cascades(
                &view(camera, forward),
                basis,
                &settings,
                RESOLUTIONS.cascades,
            )[cascade];
            for shift in [
                Vec3::new(0.4, 0.0, 0.0),
                Vec3::new(0.0, -0.4, 0.0),
                Vec3::new(0.0, 0.0, 0.4),
                Vec3::new(-0.3, 0.3, -0.3),
            ] {
                let moved = camera
                    + (basis.across * shift.x + basis.up * shift.y + basis.to_light * shift.z)
                        * texel;
                let after = fine_cascades(
                    &view(moved, forward),
                    basis,
                    &settings,
                    RESOLUTIONS.cascades,
                )[cascade];
                assert_eq!(after, still, "cascade {cascade}, shift {shift}");
            }
            // Moved by more, it moves by whole texels: a point of the world
            // stays at the same place within its texel.
            let far_moved = camera + Vec3::new(3.3, -7.9, 0.6);
            let after = fine_cascades(
                &view(far_moved, forward),
                basis,
                &settings,
                RESOLUTIONS.cascades,
            )[cascade];
            let point = camera + forward.normalize() * ahead;
            let texels = |cascade: &Cascade| {
                let clip = cascade.clip_of(point);
                Vec3::new(clip.x, clip.y, 0.0) * cascade.half_size / cascade.texel()
            };
            let (before, later) = (texels(&still), texels(&after));
            let difference = later - before;
            assert!(
                (difference - difference.round()).abs().max_element() < 1e-2,
                "{difference}"
            );
        }
    }

    #[test]
    fn the_rows_place_a_point_relative_to_the_camera_where_the_world_point_falls() {
        let basis = LightBasis::towards(lights()[1]);
        let camera = Vec3::new(-3000.0, 2500.0, 60.0);
        let cascade = fine_cascades(
            &view(camera, Vec3::Y),
            basis,
            &SETTINGS,
            RESOLUTIONS.cascades,
        )[2];
        let rows = cascade.rows(camera);
        let point = camera + Vec3::new(10.0, 30.0, -1.0);
        let relative = (point - camera).extend(1.0);
        let clip = cascade.clip_of(point);
        for (row, expected) in rows.iter().zip(clip.to_array()) {
            assert!((row.dot(relative) - expected).abs() < 1e-4);
        }
    }

    #[test]
    fn the_light_basis_is_square_and_points_at_the_light() {
        for to_light in lights() {
            let basis = LightBasis::towards(to_light);
            for (one, other) in [
                (basis.across, basis.up),
                (basis.up, basis.to_light),
                (basis.to_light, basis.across),
            ] {
                assert!(one.dot(other).abs() < 1e-5);
                assert!((one.length() - 1.0).abs() < 1e-5);
            }
            assert!((basis.across.cross(basis.up) - to_light).length() < 1e-5);
        }
    }

    #[test]
    fn each_share_of_the_far_casters_is_drawn_once_in_an_interval_then_read() {
        let basis = LightBasis::towards(lights()[0]);
        let camera = Vec3::new(1.0, 2.0, 3.0);
        let mut far = FarCascade::new();
        let resolution = RESOLUTIONS.far;
        // Nothing to read yet: the first map is drawn whole and read at once.
        let first = far.next(camera, basis, &SETTINGS, resolution);
        assert_eq!(first.drawing.part_count, 1);
        assert!(first.drawing.starts() && first.drawing.ends());
        assert_eq!(first.read_layer, first.drawing.layer);
        for interval in 0..3 {
            let mut parts = Vec::new();
            let mut drawn_layer = None;
            for frame in 0..SETTINGS.far_interval {
                let walked = camera + Vec3::X * (0.1 * f32::from(u16::try_from(frame).unwrap()));
                let next = far.next(walked, basis, &SETTINGS, resolution);
                assert_eq!(next.drawing.part_count, SETTINGS.far_interval);
                assert_eq!(next.drawing.starts(), frame == 0);
                parts.push(next.drawing.part);
                // The map drawn goes into the layer that is not read, and
                // is read from the frame that draws its last share.
                drawn_layer.get_or_insert(next.drawing.layer);
                assert_eq!(Some(next.drawing.layer), drawn_layer);
                if next.drawing.ends() {
                    assert_eq!(frame + 1, SETTINGS.far_interval, "interval {interval}");
                    assert_eq!(next.read_layer, next.drawing.layer);
                    assert_eq!(next.read, next.drawn);
                } else {
                    assert_ne!(next.read_layer, next.drawing.layer);
                }
            }
            assert_eq!(parts, (0..SETTINGS.far_interval).collect::<Vec<_>>());
        }
    }

    #[test]
    fn the_far_cascade_is_drawn_whole_when_the_map_read_no_longer_holds() {
        let basis = LightBasis::towards(lights()[0]);
        let camera = Vec3::new(1.0, 2.0, 3.0);
        let resolution = RESOLUTIONS.far;
        let whole = |frame: FarFrame| frame.drawing.part_count == 1 && frame.drawing.ends();
        let mut far = FarCascade::new();
        assert!(whole(far.next(camera, basis, &SETTINGS, resolution)));
        assert!(!whole(far.next(camera, basis, &SETTINGS, resolution)));
        // The camera moved farther than the map read allows.
        let away = camera + Vec3::X * (SETTINGS.far_distance * FAR_MOVE_SHARE * 1.5);
        let moved = far.next(away, basis, &SETTINGS, resolution);
        assert!(whole(moved));
        // The far cascade covers its whole distance around the camera.
        let (fade_start, _) = far_fade(&moved.read, &SETTINGS);
        let clip = moved.read.clip_of(away + Vec3::Y * SETTINGS.far_distance);
        assert!(clip.x.abs().max(clip.y.abs()) <= fade_start);
        // The light turned.
        let turned = LightBasis::towards(lights()[1]);
        assert!(whole(far.next(away, turned, &SETTINGS, resolution)));
        assert!(!whole(far.next(away, turned, &SETTINGS, resolution)));
        // Its values or its resolution changed.
        let longer = ShadowSettings {
            far_distance: 2000.0,
            ..SETTINGS
        };
        assert!(whole(far.next(away, turned, &longer, resolution)));
        assert!(whole(far.next(away, turned, &longer, 1024)));
        far.forget();
        assert!(whole(far.next(away, turned, &longer, 1024)));
        // Drawn every frame, each map is drawn whole into the other layer
        // and read at once.
        let every_frame = ShadowSettings {
            far_interval: 1,
            ..SETTINGS
        };
        let one = far.next(away, basis, &every_frame, resolution);
        let other = far.next(away, basis, &every_frame, resolution);
        assert!(one.drawing.ends() && other.drawing.ends());
        assert_ne!(one.read_layer, other.read_layer);
        assert_eq!(other.read_layer, other.drawing.layer);
    }

    #[test]
    fn the_shares_of_the_far_casters_take_each_instance_once() {
        for part_count in [1, 2, 4, 7] {
            let mut drawn = vec![0; 100];
            for part in 0..part_count {
                for (instance, times) in (0..).zip(&mut drawn) {
                    if far_part_of(instance, part_count) == part {
                        *times += 1;
                    }
                }
            }
            assert!(drawn.iter().all(|times| *times == 1), "{part_count} shares");
        }
        assert_eq!(far_part_of(5, 0), 0);
    }

    #[test]
    fn what_casts_into_a_slice_from_up_to_the_far_distance_is_kept() {
        for view in views() {
            for to_light in lights() {
                let basis = LightBasis::towards(to_light);
                let cascades = fine_cascades(&view, basis, &SETTINGS, RESOLUTIONS.cascades);
                let planes = fine_slice_planes(&view, &SETTINGS, &cascades);
                let starts = slice_starts(&SETTINGS);
                for cascade in 0..FINE_CASCADES {
                    let (start, end) = (starts[cascade], SETTINGS.cascade_ends[cascade]);
                    for step in 0..=STEPS {
                        let distance = start + (end - start) * step_share(step, STEPS);
                        for point in points_at(&view, distance) {
                            let receiver = point - view.position;
                            for reach in [0.0, 1.0, 30.0, SETTINGS.far_distance] {
                                let caster = receiver + to_light * reach;
                                assert!(
                                    may_cast_into(&planes[cascade], to_light, caster, 0.01),
                                    "cascade {cascade} at {distance} m, {reach} m from it"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn what_casts_away_from_a_slice_is_left_out() {
        let ahead = view(Vec3::new(0.0, 0.0, 1.8), Vec3::X);
        let to_light = Vec3::new(0.0, 0.3, 1.0).normalize();
        let planes = slice_planes(&ahead, 4.0, 15.0, 0.1);
        // Under the view, the shadow goes further down.
        assert!(!may_cast_into(
            &planes,
            to_light,
            Vec3::new(10.0, 0.0, -20.0),
            1.0
        ));
        // Behind the camera, nothing it casts comes ahead.
        assert!(!may_cast_into(
            &planes,
            to_light,
            Vec3::new(-5.0, 0.0, 0.0),
            1.0
        ));
        // Far to the side away from the light, its shadow goes further out;
        // on the side of the light, it falls across the view.
        assert!(!may_cast_into(
            &planes,
            to_light,
            Vec3::new(10.0, -40.0, 0.0),
            1.0
        ));
        assert!(may_cast_into(
            &planes,
            to_light,
            Vec3::new(10.0, 40.0, 0.0),
            1.0
        ));
        // Above the view, towards the light, its shadow falls into it.
        assert!(may_cast_into(
            &planes,
            to_light,
            Vec3::new(10.0, 3.0, 30.0),
            1.0
        ));
        // Looking straight down, the sides bound nothing.
        let down = view(Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0));
        let planes = slice_planes(&down, 4.0, 15.0, 0.1);
        assert!(may_cast_into(
            &planes,
            to_light,
            Vec3::new(500.0, 0.0, -10.0),
            1.0
        ));
        assert!(!may_cast_into(
            &planes,
            to_light,
            Vec3::new(0.0, 0.0, -30.0),
            1.0
        ));
    }

    /// Every comparison of the filter, at a given turn of the pattern.
    fn filter_points(rotation: f32) -> Vec<Vec2> {
        (0..SHADOW_FILTER_SAMPLES)
            .map(|index| filter_sample(index, rotation))
            .collect()
    }

    #[test]
    fn the_filter_covers_its_disc_evenly() {
        let points = filter_points(0.0);
        #[expect(clippy::cast_precision_loss, reason = "sixteen points")]
        let count = points.len() as f32;
        assert!(points.iter().all(|point| point.length() <= 1.0));
        // Each point holds an equal share of the area: the share of points
        // within a radius follows the share of the area within it.
        for radius in [0.25_f32, 0.5, 0.75, 1.0] {
            let inside = points
                .iter()
                .filter(|point| point.length() <= radius)
                .count();
            #[expect(clippy::cast_precision_loss, reason = "sixteen points")]
            let share = inside as f32 / count;
            assert!((share - radius * radius).abs() <= 1.5 / count, "{radius}");
        }
        // No side is favoured.
        let centre = points.iter().copied().sum::<Vec2>() / count;
        assert!(centre.length() < 0.1, "{centre}");
        // No two points read the same place.
        for (first, point) in points.iter().enumerate() {
            for other in &points[first + 1..] {
                assert!(point.distance(*other) > 0.1);
            }
        }
    }

    #[test]
    fn turning_the_filter_keeps_its_points_on_their_circles() {
        let turned = filter_points(1.234);
        for (point, plain) in turned.iter().zip(filter_points(0.0)) {
            assert!((point.length() - plain.length()).abs() < 1e-5);
            assert!(point.distance(plain) > 1e-3);
        }
    }

    /// The shortest way around a turn, as a share of it, from `first` to
    /// `second`, two shares of a turn.
    fn circular_distance(first: f32, second: f32) -> f32 {
        let distance = (first - second).abs();
        distance.min(1.0 - distance)
    }

    #[test]
    fn the_disc_turns_without_the_diagonal_stripes_of_gradient_noise() {
        // Over a patch of pixels, the turn of a pixel tells nothing of the
        // turn of its neighbour along a row, a column or a diagonal: the
        // distance between them spreads from nothing to half a turn, as
        // between unrelated values, averaging a quarter of a turn.
        let side = 64_u16;
        let pixels = (0..side).flat_map(|y| {
            (0..side).map(move |x| Vec2::new(f32::from(x) + 100.5, f32::from(y) + 100.5))
        });
        let pixels: Vec<Vec2> = pixels.collect();
        // The mean and the standard deviation of the distance between the
        // noise of each pixel and of its neighbour one `step` away.
        let distances = |noise: fn(Vec2) -> f32, step: Vec2| {
            let found: Vec<f32> = pixels
                .iter()
                .map(|pixel| circular_distance(noise(*pixel), noise(*pixel + step)))
                .collect();
            #[expect(clippy::cast_precision_loss, reason = "a few thousand pixels")]
            let count = found.len() as f32;
            let mean = found.iter().sum::<f32>() / count;
            let variance = found
                .iter()
                .map(|value| (value - mean).powi(2))
                .sum::<f32>()
                / count;
            (mean, variance.sqrt())
        };
        // Unrelated shares of a turn are half a turn apart at most, evenly:
        // a quarter of a turn on average, spread by half a turn over the
        // root of 12.
        let unrelated_spread = 0.5 / 12.0_f32.sqrt();
        for step in [Vec2::X, Vec2::Y, Vec2::ONE, Vec2::new(1.0, -1.0)] {
            let (mean, spread) = distances(pixel_noise, step);
            assert!((0.23..0.27).contains(&mean), "{step} {mean}");
            assert!((spread - unrelated_spread).abs() < 0.01, "{step} {spread}");
            // Interleaved gradient noise moves by about the same amount from
            // each pixel to the next along a line: the stripes.
            let (_, gradient) = distances(gradient_noise, step);
            assert!(gradient < unrelated_spread / 2.0, "{step} {gradient}");
        }
        for pixel in &pixels {
            for index in 0..TEMPORAL_CYCLE {
                let angle = filter_rotation(*pixel, index);
                assert!((0.0..std::f32::consts::TAU).contains(&angle));
                assert_eq!(angle.to_bits(), filter_rotation(*pixel, index).to_bits());
            }
        }
    }

    #[test]
    fn the_first_frame_turns_the_filter_by_the_noise_of_the_pixel_alone() {
        for pixel in [
            Vec2::new(0.5, 0.5),
            Vec2::new(640.5, 360.5),
            Vec2::new(1919.5, 1079.5),
        ] {
            let plain = pixel_noise(pixel) * std::f32::consts::TAU;
            assert_eq!(
                filter_rotation(pixel, 0).to_bits(),
                plain.to_bits(),
                "{pixel}"
            );
            // The coordinates are mixed, not added: a pixel and its mirror
            // across the diagonal turn otherwise.
            let mirror = Vec2::new(pixel.y, pixel.x);
            if mirror != pixel {
                assert_ne!(pixel_noise(pixel).to_bits(), pixel_noise(mirror).to_bits());
            }
        }
    }

    #[test]
    fn over_the_cycle_each_pixel_turns_the_filter_evenly_around() {
        #[expect(clippy::cast_precision_loss, reason = "a short cycle")]
        let sixteenth = std::f32::consts::TAU / TEMPORAL_CYCLE as f32;
        for y in 0..8 {
            for x in 0..8 {
                #[expect(clippy::cast_precision_loss, reason = "a few pixels")]
                let pixel = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) * 37.0;
                let mut angles: Vec<f32> = (0..TEMPORAL_CYCLE)
                    .map(|index| filter_rotation(pixel, index))
                    .collect();
                // From a frame to the next the filter turns by a sixteenth of
                // a turn or more.
                for pair in angles.windows(2) {
                    let turn = (pair[1] - pair[0]).abs();
                    let turn = turn.min(std::f32::consts::TAU - turn);
                    assert!(turn > sixteenth - 1e-3, "{pixel} {turn}");
                }
                // Over the cycle the angles are a sixteenth of a turn apart.
                angles.sort_unstable_by(f32::total_cmp);
                for pair in angles.windows(2) {
                    assert!((pair[1] - pair[0] - sixteenth).abs() < 1e-3, "{pixel}");
                }
                let around = angles[0] + std::f32::consts::TAU - angles[angles.len() - 1];
                assert!((around - sixteenth).abs() < 1e-3, "{pixel}");
            }
        }
    }

    #[test]
    fn the_normal_bias_grows_as_the_light_grazes_and_nothing_facing_it() {
        let to_light = Vec3::Z;
        assert!(grazing_sine(Vec3::Z, to_light).abs() < 1e-6);
        let mut previous = 0.0;
        for degrees in (5_u16..=90).step_by(5) {
            let angle = f32::from(degrees).to_radians();
            let normal = Vec3::new(angle.sin(), 0.0, angle.cos());
            let sine = grazing_sine(normal, to_light);
            assert!(sine > previous, "{degrees}");
            assert!((sine - angle.sin()).abs() < 1e-5, "{degrees}");
            previous = sine;
        }
        // Grazed, the point is pushed out by the whole normal bias.
        assert!((previous - 1.0).abs() < 1e-5);
        // The side the light reaches is what counts, not the way the normal
        // points: a surface turned away is taken as grazed.
        assert!((grazing_sine(-Vec3::Z, to_light) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_depth_bias_is_the_same_whatever_the_angle_of_the_surface() {
        let to_light = light_at(8.0);
        let basis = LightBasis::towards(to_light);
        let cascade = Cascade::around(
            basis,
            Vec3::ZERO,
            15.0,
            50.0,
            RESOLUTIONS.cascades,
            &SETTINGS,
        );
        let unfiltered = ShadowSettings {
            filter_radius: 0.0,
            normal_bias: 0.0,
            ..SETTINGS
        };
        let point = Vec3::new(1.0, 0.5, 0.0);
        let unbiased = cascade.clip_of(point).z;
        let expected = SETTINGS.depth_bias * cascade.texel() / cascade.depth_span();
        for normal in receivers(to_light) {
            for tap in filter_taps(&cascade, point, normal, &unfiltered, 0.0) {
                assert!(
                    (tap.reference - unbiased - expected).abs() < 1e-6,
                    "{normal}"
                );
            }
        }
    }

    #[test]
    fn the_plane_of_a_surface_slopes_away_from_the_light_along_its_normal() {
        let basis = LightBasis::towards(Vec3::new(1.0, 0.5, 0.3).normalize());
        for normal in [
            Vec3::Z,
            Vec3::new(0.3, 0.2, 0.9).normalize(),
            Vec3::new(0.9, -0.3, 0.1).normalize(),
        ] {
            let slope = receiver_slope(normal, basis.to_light, basis.across, basis.up);
            // A step across the light along the plane changes its depth
            // towards the light by the slope.
            for step in [Vec2::X, Vec2::Y, Vec2::new(0.6, -0.8)] {
                let across = basis.across * step.x + basis.up * step.y;
                let depth = -normal.dot(across) / normal.dot(basis.to_light);
                let on_plane = across + basis.to_light * depth;
                assert!(normal.dot(on_plane).abs() < 1e-4, "{normal} {step}");
                if slope.length() < MAX_RECEIVER_SLOPE - 1e-3 {
                    assert!((slope.dot(step) - depth).abs() < 1e-4, "{normal} {step}");
                }
            }
            assert!(slope.length() <= MAX_RECEIVER_SLOPE + 1e-4);
        }
    }

    /// The depth the map of `cascade` holds at the centre of texel `texel`
    /// when only the plane through `on_plane` of unit normal `normal` casts
    /// into it.
    fn plane_depth(cascade: &Cascade, texel: Vec2, on_plane: Vec3, normal: Vec3) -> f32 {
        let side = resolution_as_f32(cascade.resolution);
        let clip = (texel + Vec2::splat(0.5)) / side * 2.0 - Vec2::ONE;
        let basis = cascade.basis;
        let across = clip * cascade.half_size + cascade.centre.truncate();
        let on_ray = basis.across * across.x + basis.up * across.y;
        let towards = normal.dot(on_plane - on_ray) / normal.dot(basis.to_light);
        (towards - cascade.centre.z + cascade.depth_reach.0) / cascade.depth_span()
    }

    /// The four texels the bilinear filter of a comparison at `place` of a
    /// map `side` texels wide reads.
    fn bilinear_texels(place: Vec2, side: f32) -> [Vec2; 4] {
        let corner = (place * side - Vec2::splat(0.5)).floor();
        [Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ONE].map(|step| corner + step)
    }

    /// Light coming down at `elevation` degrees, from a side that is neither
    /// along the axes of the map nor of the world.
    fn light_at(elevation: f32) -> Vec3 {
        let (rise, flat) = elevation.to_radians().sin_cos();
        Vec3::new(-0.8 * flat, 0.6 * flat, rise)
    }

    /// Surfaces facing `to_light` at angles up to that of the steepest
    /// slope, among them the ground.
    fn receivers(to_light: Vec3) -> Vec<Vec3> {
        [
            Vec3::Z,
            Vec3::new(0.2, -0.1, 1.0).normalize(),
            Vec3::new(-0.9, 0.2, 0.4).normalize(),
            Vec3::new(0.1, 1.0, 0.3).normalize(),
        ]
        .into_iter()
        .filter(|normal| normal.dot(to_light) > 1.0 / MAX_RECEIVER_SLOPE.hypot(1.0))
        .collect()
    }

    #[test]
    fn a_surface_the_light_grazes_never_shadows_itself_within_the_disc() {
        let side = resolution_as_f32(RESOLUTIONS.cascades);
        for elevation in [6.0_f32, 8.0, 10.0, 20.0, 45.0, 89.0] {
            let to_light = light_at(elevation);
            let basis = LightBasis::towards(to_light);
            let cascade = Cascade::around(
                basis,
                Vec3::new(3.0, -2.0, 0.0),
                15.0,
                50.0,
                RESOLUTIONS.cascades,
                &SETTINGS,
            );
            for normal in receivers(to_light) {
                for step in 0..STEPS {
                    let along = step_share(step, STEPS) * cascade.texel() * 3.0;
                    let point = Vec3::new(2.0 + along, -1.5 + 0.37 * along, 0.0);
                    for turn in 0..TEMPORAL_CYCLE {
                        #[expect(clippy::cast_precision_loss, reason = "a short cycle")]
                        let rotation =
                            (turn as f32 + 0.3) * std::f32::consts::TAU / TEMPORAL_CYCLE as f32;
                        for tap in filter_taps(&cascade, point, normal, &SETTINGS, rotation) {
                            for texel in bilinear_texels(tap.place, side) {
                                let held = plane_depth(&cascade, texel, point, normal);
                                assert!(
                                    tap.reference >= held,
                                    "{elevation} {normal} {point} {turn}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_surface_keeps_the_shadow_of_what_stands_beyond_the_reach_of_its_biases() {
        let side = resolution_as_f32(RESOLUTIONS.cascades);
        for elevation in [8.0_f32, 45.0, 89.0] {
            let to_light = light_at(elevation);
            let basis = LightBasis::towards(to_light);
            let cascade = Cascade::around(
                basis,
                Vec3::ZERO,
                15.0,
                50.0,
                RESOLUTIONS.cascades,
                &SETTINGS,
            );
            for normal in receivers(to_light) {
                // What the biases may lift a comparison by, in texels towards
                // the light: the depth bias, the push out of the surface seen
                // along the light, and the slope over the texels a bilinear
                // filter reads around a comparison.
                let facing = normal.dot(to_light);
                let slope = receiver_slope(normal, to_light, basis.across, basis.up).length();
                let reach = SETTINGS.depth_bias
                    + SETTINGS.normal_bias * grazing_sine(normal, to_light) / facing
                    + std::f32::consts::SQRT_2 * slope;
                let point = Vec3::new(1.0, 0.5, 0.0);
                let caster = point + to_light * ((reach + 1.0) * cascade.texel());
                for tap in filter_taps(&cascade, point, normal, &SETTINGS, 0.7) {
                    for texel in bilinear_texels(tap.place, side) {
                        let held = plane_depth(&cascade, texel, caster, normal);
                        assert!(tap.reference < held, "{elevation} {normal}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_wider_filter_widens_what_a_cascade_must_hold() {
        let narrow = filter_reach_texels(&SETTINGS);
        let wide = filter_reach_texels(&ShadowSettings {
            filter_radius: SETTINGS.filter_radius + 1.0,
            ..SETTINGS
        });
        assert!((wide - narrow - 1.0).abs() < f32::EPSILON);
        assert!(narrow > SETTINGS.filter_radius);
    }

    #[test]
    fn the_brighter_light_casts_the_shadows() {
        let sun_up = AtmosphereLight {
            direction: Vec3::new(0.2, 0.3, 0.9),
            illuminance_lux: 120_000.0,
        };
        let sun_down = AtmosphereLight {
            direction: Vec3::new(0.2, 0.3, -0.5),
            ..sun_up
        };
        let moon_up = AtmosphereLight {
            direction: Vec3::new(-0.4, 0.1, 0.7),
            illuminance_lux: 0.26,
        };
        let camera = Vec3::new(0.0, 0.0, 2.0);
        let day = SkyLights {
            sun: sun_up,
            moon: moon_up,
        };
        let night = SkyLights {
            sun: sun_down,
            moon: moon_up,
        };
        assert_eq!(ShadowedLight::of(&day, camera), ShadowedLight::Sun);
        assert_eq!(ShadowedLight::of(&night, camera), ShadowedLight::Moon);
        assert!((ShadowedLight::Moon.direction(&night) - moon_up.unit_direction()).length() < 1e-6);
        let neither = SkyLights {
            sun: sun_down,
            moon: AtmosphereLight {
                direction: Vec3::new(0.0, 0.5, -0.5),
                ..moon_up
            },
        };
        assert_eq!(ShadowedLight::of(&neither, camera), ShadowedLight::Sun);
    }
}
