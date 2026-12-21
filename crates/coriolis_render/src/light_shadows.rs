//! Which point and spot lights cast a shadow in a frame, where their
//! shadow maps look from, and when the shadow an immobile light keeps is
//! drawn again: pure rules, tested without a graphics card. The maps
//! themselves, on the graphics card, are in `light_shadow_maps.rs`.
//!
//! **The reserves.** Of the lights a frame sees, those marked priority cast
//! a shadow, the nearest the camera first, up to the first reserve; of the
//! lights that cast a shadow without priority, the nearest up to the second
//! reserve. The others light without a shadow, as do priority lights beyond
//! the first reserve. The reserves are the server's, so that every player
//! sees the same shadows; quality changes only the resolution of the maps.
//!
//! **The maps.** A spot has one map: a square perspective view along its
//! axis that holds its outer cone, out to its attenuation radius. A point
//! light has six: the faces of a cube, laid out as Vulkan's cube maps so
//! that the shaders read them along a direction. Depth is reversed: the
//! near plane, [`LIGHT_SHADOW_NEAR`] from the light, is at 1 and infinity at
//! 0. A light keeps its map from one frame to the next while it is chosen;
//! a map it leaves keeps what it holds until another light needs one, so
//! that a light chosen again soon finds its shadow still there.
//!
//! **Kept maps.** The shadow the scenery casts from an immobile light is
//! drawn once and kept in memory. It is drawn again only when the light
//! moves or changes shape or reach, when the scenery changes, when the
//! resolution changes, when the light takes a map that does not hold its
//! shadow, or when the camera's distance to the light has grown or shrunk
//! by more than [`KEPT_DETAIL_DRIFT`] since: what casts is drawn at the
//! level of detail the camera chose for it, as for the sun, and that level
//! follows the distance from the camera. A change of intensity, of colour
//! or a switch never draws it again. What moves is drawn each frame over a
//! copy of the kept map; a moving light is drawn whole every frame.

use std::cmp::Ordering;

use coriolis_core::math::{Mat4, Vec3, Vec4};

use crate::cascades::{LightBasis, MAX_RECEIVER_SLOPE};
use crate::interface::{
    CUBE_FACE_COUNT, LIGHT_VIEW_PLANE_COUNT, LightViewRecord, MAX_LIGHT_SHADOWS,
};
use crate::lights::{Light, LightKey, LightPlacement, LightShadow, LightShape};

/// Most point and spot lights that cast a shadow in one frame, both
/// reserves together: what the reserves of the server may add up to.
pub const MAX_SHADOWED_LIGHTS: usize = MAX_LIGHT_SHADOWS as usize;

/// Distance from a light at which its shadow maps start, in metres: what is
/// nearer, as the bulb or the lens it shines through, casts nothing.
pub const LIGHT_SHADOW_NEAR: f32 = 0.1;

/// Number of faces of the shadow map of a point light.
pub const CUBE_FACES: usize = CUBE_FACE_COUNT as usize;

/// Number of planes that bound a view of a shadow map of a light.
pub const VIEW_PLANES: usize = LIGHT_VIEW_PLANE_COUNT as usize;

/// How much the distance from the camera to an immobile light, at least its
/// attenuation radius, may grow or shrink, as a ratio, before the shadow it
/// keeps is drawn again: the levels of detail the camera chooses follow the
/// distance, and the shadow of an object drawn at another level than the
/// one seen would shade it with itself.
pub const KEPT_DETAIL_DRIFT: f32 = 1.5;

/// How point and spot lights cast shadows, as the server's lighting values
/// give them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightShadowSettings {
    /// How many priority lights in view cast a shadow at most, the nearest
    /// first: the first reserve.
    pub priority_shadows: u32,
    /// How many of the nearest other lights that cast a shadow do: the
    /// second reserve.
    pub nearest_shadows: u32,
    /// How far the shadow test is pushed towards the light, in texels of
    /// each light's map.
    pub depth_bias: f32,
    /// How far the point tested is pushed out of its surface, in texels of
    /// each light's map.
    pub normal_bias: f32,
    /// Radius of the disc the shadow filter reads, in texels of each
    /// light's map.
    pub filter_radius: f32,
}

/// The two kinds of shadow maps of lights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadowMapKind {
    /// One view, of a spot.
    Spot,
    /// The six faces of a cube, of a point light.
    Point,
}

impl ShadowMapKind {
    /// Every kind, in the order of their places.
    pub const ALL: [Self; 2] = [Self::Spot, Self::Point];

    /// Its place among the kinds.
    #[must_use]
    pub fn place(self) -> usize {
        match self {
            Self::Spot => 0,
            Self::Point => 1,
        }
    }

    /// The kind of the map of a light of `shape`.
    #[must_use]
    pub fn of(shape: LightShape) -> Self {
        match shape {
            LightShape::Point => Self::Point,
            LightShape::Spot { .. } => Self::Spot,
        }
    }

    /// Number of views of a map of this kind.
    #[must_use]
    pub fn view_count(self) -> usize {
        match self {
            Self::Spot => 1,
            Self::Point => CUBE_FACES,
        }
    }
}

/// A light a frame sees, as the reserves judge it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowCandidate {
    /// Whether it casts a shadow, and how much it matters.
    pub shadow: LightShadow,
    /// The square of its distance from the camera.
    pub distance_squared: f32,
}

/// The lights of `candidates`, all in view, that cast a shadow, as places
/// among them: the priority lights first, the nearest first, up to the
/// first reserve, then the nearest of those that cast without priority, up
/// to the second; never more than [`MAX_SHADOWED_LIGHTS`].
#[must_use]
pub fn reserve_shadows(
    candidates: &[ShadowCandidate],
    settings: &LightShadowSettings,
) -> Vec<usize> {
    let mut nearest_first: Vec<usize> = (0..candidates.len()).collect();
    nearest_first.sort_by(|a, b| {
        candidates[*a]
            .distance_squared
            .partial_cmp(&candidates[*b].distance_squared)
            .unwrap_or(Ordering::Equal)
    });
    let of_kind = |shadow: LightShadow, reserve: u32| {
        nearest_first
            .iter()
            .copied()
            .filter(move |place| candidates[*place].shadow == shadow)
            .take(usize::try_from(reserve).unwrap_or(usize::MAX))
    };
    of_kind(LightShadow::Priority, settings.priority_shadows)
        .chain(of_kind(LightShadow::Cast, settings.nearest_shadows))
        .take(MAX_SHADOWED_LIGHTS)
        .collect()
}

/// Which lights in view of a frame cast a shadow, and what their shadow
/// maps took.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LightShadowFigures {
    /// Priority lights in view.
    pub priority_in_view: u64,
    /// Of which those that cast a shadow: all of them up to the first
    /// reserve.
    pub priority_shadowed: u64,
    /// Lights in view that cast a shadow without priority.
    pub others_in_view: u64,
    /// Of which those that cast one: the nearest, up to the second reserve.
    pub others_shadowed: u64,
    /// Of which those that light without one, beyond the second reserve.
    pub others_unshadowed: u64,
    /// Immobile lights whose kept shadow the frame read as it was.
    pub kept_reused: u64,
    /// Immobile lights whose kept shadow the frame drew again.
    pub kept_redrawn: u64,
}

/// What a kept map of an immobile light was drawn from: what tells whether
/// it still holds the light's shadow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeptMap {
    /// Where the light was, where it pointed, its cone and its reach.
    pub placement: LightPlacement,
    /// Which scenery it was drawn from: the renderer counts every change of
    /// what casts.
    pub scenery: u64,
    /// Texels along each side of the map.
    pub resolution: u32,
    /// The distance from the camera to the light, at least its attenuation
    /// radius, when it was drawn, in metres.
    pub detail_distance: f32,
}

impl KeptMap {
    /// What a map of `light` drawn now from the scenery `scenery` at
    /// `resolution`, seen from a camera at `camera`, would be drawn from.
    #[must_use]
    pub fn of(light: &Light, scenery: u64, resolution: u32, camera: Vec3) -> Self {
        Self {
            placement: light.placement(),
            scenery,
            resolution,
            detail_distance: camera
                .distance(light.position)
                .max(light.attenuation_radius),
        }
    }

    /// Whether this map still holds what a map drawn as `now` would: the
    /// same light where it was, the same scenery and resolution, and a
    /// camera whose distance to the light has not grown or shrunk by more
    /// than [`KEPT_DETAIL_DRIFT`].
    #[must_use]
    pub fn holds(&self, now: &Self) -> bool {
        let (near, far) = if self.detail_distance < now.detail_distance {
            (self.detail_distance, now.detail_distance)
        } else {
            (now.detail_distance, self.detail_distance)
        };
        self.placement == now.placement
            && self.scenery == now.scenery
            && self.resolution == now.resolution
            && far <= near * KEPT_DETAIL_DRIFT
    }
}

/// One map of a pool of shadow maps of one kind.
#[derive(Debug, Clone, Copy, Default)]
struct PooledMap {
    /// The light whose shadow it is or was, none when it held none or only
    /// for one frame.
    holder: Option<LightKey>,
    /// What it holds of the scenery of its immobile light, when it does.
    kept: Option<KeptMap>,
    /// The frame that last used it.
    last_used: u64,
    /// Whether the frame being prepared uses it.
    taken: bool,
}

/// A map a light takes in a frame, and what it held of the light's
/// shadow, when it held some.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapClaim {
    /// Its place in the pool.
    pub map: usize,
    /// What it held of the scenery of the light, when it already was its
    /// map.
    pub kept: Option<KeptMap>,
}

/// The maps of a frame.
#[derive(Debug, Clone, PartialEq)]
pub struct MapAssignment {
    /// The map of each light, in the order they were given.
    pub claims: Vec<MapClaim>,
    /// The maps the frame uses for one frame only, whatever they held.
    pub spares: Vec<usize>,
}

/// The shadow maps of one kind, each held by a light or free. A light keeps
/// its map while it casts a shadow; a free map keeps what it holds until
/// another light needs it.
#[derive(Debug, Clone, Default)]
pub struct MapPool {
    maps: Vec<PooledMap>,
    /// Counts the frames that took maps.
    frame: u64,
}

impl MapPool {
    /// A pool of `count` maps that hold nothing.
    #[must_use]
    pub fn new(count: usize) -> Self {
        Self {
            maps: vec![PooledMap::default(); count],
            frame: 0,
        }
    }

    /// Number of maps of the pool.
    #[must_use]
    pub fn len(&self) -> usize {
        self.maps.len()
    }

    /// Whether the pool has no map.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.maps.is_empty()
    }

    /// Gives each light of `holders`, in their order, a map for the frame,
    /// each the one it held when it is still there, then `spares` maps for
    /// the frame alone. A light that needs a map takes one that never held
    /// anything, else the one left unused the longest. The pool grows when
    /// there are not enough.
    pub fn assign(&mut self, holders: &[LightKey], spares: usize) -> MapAssignment {
        self.frame += 1;
        for map in &mut self.maps {
            map.taken = false;
        }
        let mut claims: Vec<Option<MapClaim>> = holders
            .iter()
            .map(|key| {
                let map = self
                    .maps
                    .iter()
                    .position(|map| !map.taken && map.holder == Some(*key))?;
                let pooled = &mut self.maps[map];
                pooled.taken = true;
                pooled.last_used = self.frame;
                Some(MapClaim {
                    map,
                    kept: pooled.kept,
                })
            })
            .collect();
        for (claim, key) in claims.iter_mut().zip(holders) {
            if claim.is_none() {
                *claim = Some(MapClaim {
                    map: self.take_free(Some(*key)),
                    kept: None,
                });
            }
        }
        let spares = (0..spares).map(|_| self.take_free(None)).collect();
        MapAssignment {
            claims: claims.into_iter().flatten().collect(),
            spares,
        }
    }

    /// Takes a free map for `holder`, which it holds nothing of: one that
    /// never held anything, else the one left unused the longest, else a
    /// new one.
    fn take_free(&mut self, holder: Option<LightKey>) -> usize {
        let free = self
            .maps
            .iter()
            .enumerate()
            .filter(|(_, map)| !map.taken)
            .min_by_key(|(place, map)| {
                (
                    map.holder.is_some() || map.kept.is_some(),
                    map.last_used,
                    *place,
                )
            })
            .map(|(place, _)| place);
        let place = free.unwrap_or_else(|| {
            self.maps.push(PooledMap::default());
            self.maps.len() - 1
        });
        self.maps[place] = PooledMap {
            holder,
            kept: None,
            last_used: self.frame,
            taken: true,
        };
        place
    }

    /// Notes that map `map` now holds the shadow of the scenery `kept`
    /// describes.
    pub fn keep(&mut self, map: usize, kept: KeptMap) {
        if let Some(pooled) = self.maps.get_mut(map) {
            pooled.kept = Some(kept);
        }
    }

    /// Makes the pool `count` maps long, at least, and forgets what every
    /// map holds: their pictures were lost. Each light keeps its map.
    pub fn renew(&mut self, count: usize) {
        if self.maps.len() < count {
            self.maps.resize(count, PooledMap::default());
        }
        for map in &mut self.maps {
            map.kept = None;
        }
    }
}

/// What one shadow map of a light sees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightView {
    /// Takes a position relative to the light, in the axes of the world, to
    /// the clip space of the view: across and down from -1 to 1, the
    /// distance of the near plane as depth and the depth ahead of the
    /// light as w, so that depth reads 1 at the near plane and falls to 0
    /// at infinity.
    pub clip_from_light: Mat4,
    /// The planes that bound what the view sees, relative to the light,
    /// each a unit vector that points inside then the distance of the light
    /// from it: its four sides, its near plane and its far plane at the
    /// attenuation radius.
    pub planes: [Vec4; VIEW_PLANES],
}

impl LightView {
    /// The view whose clip space has `across` and `down`, the axes of the
    /// picture already divided by the tangent of its half angle, and looks
    /// along `ahead`, out to `radius` metres.
    fn new(across: Vec3, down: Vec3, ahead: Vec3, radius: f32) -> Self {
        let rows = [
            across.extend(0.0),
            down.extend(0.0),
            Vec4::new(0.0, 0.0, 0.0, LIGHT_SHADOW_NEAR),
            ahead.extend(0.0),
        ];
        let side = |normal: Vec3| normal.normalize_or_zero().extend(0.0);
        Self {
            clip_from_light: Mat4::from_cols(rows[0], rows[1], rows[2], rows[3]).transpose(),
            planes: [
                side(ahead + across),
                side(ahead - across),
                side(ahead + down),
                side(ahead - down),
                ahead.extend(-LIGHT_SHADOW_NEAR),
                (-ahead).extend(radius),
            ],
        }
    }

    /// Whether a ball of `radius` around `centre`, relative to the light,
    /// may be seen by the view: it lies outside none of its planes.
    #[must_use]
    pub fn sees(&self, centre: Vec3, radius: f32) -> bool {
        self.planes
            .iter()
            .all(|plane| plane.truncate().dot(centre) + plane.w >= -radius)
    }

    /// The view as the shaders read it, positions relative to a camera that
    /// stands `camera_from_light` from the light.
    #[must_use]
    pub(crate) fn record(&self, camera_from_light: Vec3) -> LightViewRecord {
        let clip = self.clip_from_light * Mat4::from_translation(camera_from_light);
        LightViewRecord {
            clip_from_camera_relative: clip.to_cols_array(),
            planes: self.planes.map(|plane| {
                plane
                    .truncate()
                    .extend(plane.w + plane.truncate().dot(camera_from_light))
                    .to_array()
            }),
        }
    }
}

/// The view of the map of a spot pointing along `direction`, a unit
/// vector, whose outer half angle is `outer_angle`, out to `radius`
/// metres: a square that holds its cone.
#[must_use]
pub fn spot_view(direction: Vec3, outer_angle: f32, radius: f32) -> LightView {
    let basis = LightBasis::towards(direction);
    let tangent = outer_angle.tan();
    LightView::new(
        basis.across / tangent,
        basis.up / tangent,
        direction,
        radius,
    )
}

/// For each face of a cube map, in Vulkan's order (+X, -X, +Y, -Y, +Z,
/// -Z), the axes its texture coordinates follow and the axis it faces, as
/// the Vulkan specification's table of cube map face selection gives them:
/// a direction reads the face of its largest component at
/// `s = (sc / |ma| + 1) / 2` and `t = (tc / |ma| + 1) / 2`.
const CUBE_FACE_AXES: [[Vec3; 3]; CUBE_FACES] = [
    [Vec3::NEG_Z, Vec3::NEG_Y, Vec3::X],
    [Vec3::Z, Vec3::NEG_Y, Vec3::NEG_X],
    [Vec3::X, Vec3::Z, Vec3::Y],
    [Vec3::X, Vec3::NEG_Z, Vec3::NEG_Y],
    [Vec3::X, Vec3::NEG_Y, Vec3::Z],
    [Vec3::NEG_X, Vec3::NEG_Y, Vec3::NEG_Z],
];

/// The view of face `face` of the map of a point light, in Vulkan's order,
/// out to `radius` metres: a quarter turn wide each way, its texels where
/// a cube map read along a direction finds them.
#[must_use]
pub fn cube_face_view(face: usize, radius: f32) -> LightView {
    let [across, down, ahead] = CUBE_FACE_AXES[face % CUBE_FACES];
    LightView::new(across, down, ahead, radius)
}

/// The face of a cube map a direction reads, as Vulkan chooses it: that of
/// its largest component, X before Y before Z on a tie.
#[must_use]
pub fn cube_face_of(direction: Vec3) -> usize {
    let size = direction.abs();
    let (axis, value) = if size.x >= size.y && size.x >= size.z {
        (0, direction.x)
    } else if size.y >= size.z {
        (1, direction.y)
    } else {
        (2, direction.z)
    };
    2 * axis + usize::from(value < 0.0)
}

/// The views of the shadow map of `light`: one for a spot, six for a point
/// light.
#[must_use]
pub fn light_views(light: &Light) -> Vec<LightView> {
    match light.shape {
        LightShape::Spot { outer_angle, .. } => vec![spot_view(
            light.direction,
            outer_angle,
            light.attenuation_radius,
        )],
        LightShape::Point => (0..CUBE_FACES)
            .map(|face| cube_face_view(face, light.attenuation_radius))
            .collect(),
    }
}

/// How far ahead of a light, along the axis its map measures depth on, the
/// plane of a surface of unit normal `outwards` through `point` lies on the
/// ray from the light through `tap`; `point` and `tap` relative to the
/// light and both `ahead` metres ahead of it. Held within
/// [`MAX_RECEIVER_SLOPE`] of `ahead` per metre from `point` to `tap`; a ray
/// that does not meet the plane ahead of the light passes beyond it. Each
/// comparison of the filter of a light's shadow is made against this
/// depth, as `plane_ahead` of `shaders/light_shadows.slang`.
#[must_use]
pub fn plane_ahead(point: Vec3, tap: Vec3, outwards: Vec3, ahead: f32) -> f32 {
    let limit = MAX_RECEIVER_SLOPE * tap.distance(point);
    let along = outwards.dot(tap);
    let from_point = outwards.dot(point);
    if along * from_point <= 0.0 {
        return ahead + limit;
    }
    (from_point / along * ahead).clamp(ahead - limit, ahead + limit)
}

/// The size of a texel of a shadow map of `light` `resolution` texels
/// wide, per metre of depth ahead of the light.
#[must_use]
pub fn texel_slope(light: &Light, resolution: u32) -> f32 {
    let tangent = match light.shape {
        LightShape::Spot { outer_angle, .. } => outer_angle.tan(),
        LightShape::Point => 1.0,
    };
    #[expect(
        clippy::cast_precision_loss,
        reason = "shadow maps are far below the 2^24 texels a float counts exactly"
    )]
    let texels = resolution as f32;
    2.0 * tangent / texels
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(priority_shadows: u32, nearest_shadows: u32) -> LightShadowSettings {
        LightShadowSettings {
            priority_shadows,
            nearest_shadows,
            depth_bias: 1.0,
            normal_bias: 1.5,
            filter_radius: 2.0,
        }
    }

    fn candidate(shadow: LightShadow, distance: f32) -> ShadowCandidate {
        ShadowCandidate {
            shadow,
            distance_squared: distance * distance,
        }
    }

    #[test]
    fn priority_lights_come_first_up_to_their_reserve_the_nearest_first() {
        use LightShadow::{Cast, Priority};
        let candidates = [
            candidate(Cast, 1.0),
            candidate(Priority, 9.0),
            candidate(LightShadow::None, 0.5),
            candidate(Priority, 3.0),
            candidate(Cast, 2.0),
            candidate(Priority, 6.0),
            candidate(Cast, 4.0),
        ];
        // Two priority lights, the nearest, then the two nearest others; a
        // light that casts no shadow is never chosen, however near.
        assert_eq!(reserve_shadows(&candidates, &settings(2, 2)), [3, 5, 0, 4]);
        // Room for everything: every light that casts, priority first.
        assert_eq!(
            reserve_shadows(&candidates, &settings(16, 8)),
            [3, 5, 1, 0, 4, 6]
        );
        // A priority light beyond its reserve does not take the other.
        assert_eq!(reserve_shadows(&candidates, &settings(1, 8)), [3, 0, 4, 6]);
        assert!(reserve_shadows(&candidates, &settings(0, 0)).is_empty());
    }

    #[test]
    fn never_more_lights_cast_than_a_frame_holds() {
        let candidates: Vec<ShadowCandidate> = (0..200_u16)
            .map(|place| candidate(LightShadow::Cast, f32::from(place)))
            .collect();
        let chosen = reserve_shadows(&candidates, &settings(0, u32::MAX));
        assert_eq!(chosen.len(), MAX_SHADOWED_LIGHTS);
        assert_eq!(chosen, (0..MAX_SHADOWED_LIGHTS).collect::<Vec<_>>());
    }

    fn kept(x: f32, detail_distance: f32) -> KeptMap {
        KeptMap {
            placement: LightPlacement {
                shape: LightShape::Point,
                position: Vec3::new(x, 0.0, 3.0),
                direction: Vec3::NEG_Z,
                attenuation_radius: 10.0,
            },
            scenery: 1,
            resolution: 512,
            detail_distance,
        }
    }

    #[test]
    fn a_kept_map_is_drawn_again_only_when_what_it_shows_changed() {
        let light = Light {
            shape: LightShape::Spot {
                inner_angle: 0.3,
                outer_angle: 0.6,
            },
            position: Vec3::new(5.0, 2.0, 4.0),
            direction: Vec3::NEG_Z,
            colour: Vec3::ONE,
            intensity: 100.0,
            attenuation_radius: 12.0,
            shadow: LightShadow::Cast,
            key: LightKey(3),
        };
        let camera = Vec3::new(30.0, 2.0, 2.0);
        let drawn = KeptMap::of(&light, 4, 1024, camera);
        // Switched, dimmed or coloured: the same shadow.
        let dimmed = Light {
            intensity: 0.0,
            colour: Vec3::new(1.0, 0.5, 0.1),
            ..light
        };
        assert!(drawn.holds(&KeptMap::of(&dimmed, 4, 1024, camera)));
        // The camera moving a little keeps it too.
        assert!(drawn.holds(&KeptMap::of(&light, 4, 1024, camera + Vec3::Y)));
        // Moved, turned, widened or reaching farther: drawn again.
        let changed = [
            Light {
                position: light.position + Vec3::X * 0.01,
                ..light
            },
            Light {
                direction: Vec3::new(0.0, 0.6, -0.8),
                ..light
            },
            Light {
                shape: LightShape::Spot {
                    inner_angle: 0.3,
                    outer_angle: 0.7,
                },
                ..light
            },
            Light {
                attenuation_radius: 13.0,
                ..light
            },
        ];
        for moved in changed {
            assert!(!drawn.holds(&KeptMap::of(&moved, 4, 1024, camera)));
        }
        // The scenery changed, or the resolution.
        assert!(!drawn.holds(&KeptMap::of(&light, 5, 1024, camera)));
        assert!(!drawn.holds(&KeptMap::of(&light, 4, 2048, camera)));
    }

    #[test]
    fn a_kept_map_is_drawn_again_once_the_camera_went_far_nearer_or_farther() {
        let drawn = kept(0.0, 20.0);
        assert!(drawn.holds(&kept(0.0, 29.0)));
        assert!(drawn.holds(&kept(0.0, 14.0)));
        assert!(!drawn.holds(&kept(0.0, 31.0)));
        assert!(!drawn.holds(&kept(0.0, 13.0)));
        // Within the light's reach the distance is its radius.
        let light = Light {
            shape: LightShape::Point,
            position: Vec3::ZERO,
            direction: Vec3::NEG_Z,
            colour: Vec3::ONE,
            intensity: 1.0,
            attenuation_radius: 10.0,
            shadow: LightShadow::Cast,
            key: LightKey(1),
        };
        let inside = KeptMap::of(&light, 0, 512, Vec3::X);
        assert!(inside.holds(&KeptMap::of(&light, 0, 512, Vec3::X * 9.0)));
        assert!((inside.detail_distance - 10.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_light_keeps_its_map_while_it_casts_and_finds_it_again_soon_after() {
        let mut pool = MapPool::new(2);
        let (a, b, c) = (LightKey(1), LightKey(2), LightKey(3));
        let first = pool.assign(&[a, b], 0);
        assert_eq!(
            first
                .claims
                .iter()
                .map(|claim| claim.map)
                .collect::<Vec<_>>(),
            [0, 1]
        );
        assert!(first.claims.iter().all(|claim| claim.kept.is_none()));
        pool.keep(0, kept(1.0, 20.0));
        pool.keep(1, kept(2.0, 20.0));
        // Given in another order, each keeps its map and what it holds.
        let second = pool.assign(&[b, a], 0);
        assert_eq!(second.claims[0].map, 1);
        assert_eq!(second.claims[1].map, 0);
        assert_eq!(second.claims[1].kept, Some(kept(1.0, 20.0)));
        // A light left out for a frame finds its own map still there.
        let third = pool.assign(&[a], 0);
        assert_eq!(third.claims[0].map, 0);
        let fourth = pool.assign(&[b, a], 0);
        assert_eq!(
            fourth.claims[0],
            MapClaim {
                map: 1,
                kept: Some(kept(2.0, 20.0))
            }
        );
        // A newcomer takes a map another light left, and finds nothing in
        // it; the pool grows only when every map is taken.
        let fifth = pool.assign(&[a, c], 0);
        assert_eq!(fifth.claims[1], MapClaim { map: 1, kept: None });
        assert_eq!(pool.len(), 2);
        let sixth = pool.assign(&[b, c, a], 0);
        assert_eq!(sixth.claims[0], MapClaim { map: 2, kept: None });
        assert_eq!(pool.len(), 3);
        pool.keep(2, kept(2.0, 20.0));
        // Of the maps left, a newcomer takes the one unused the longest.
        pool.assign(&[a, c], 0);
        let eighth = pool.assign(&[LightKey(4)], 0);
        assert_eq!(eighth.claims[0], MapClaim { map: 2, kept: None });
    }

    #[test]
    fn spare_maps_last_one_frame_and_lost_pictures_are_forgotten() {
        let mut pool = MapPool::new(1);
        let a = LightKey(1);
        let first = pool.assign(&[a], 2);
        assert_eq!(first.spares, [1, 2]);
        pool.keep(0, kept(0.0, 20.0));
        // A spare holds nothing a light may find again: the next frame
        // takes it first.
        let second = pool.assign(&[a, LightKey(2)], 0);
        assert_eq!(second.claims[1].map, 1);
        assert_eq!(second.claims[0].kept, Some(kept(0.0, 20.0)));
        pool.renew(8);
        assert_eq!(pool.len(), 8);
        let third = pool.assign(&[a], 0);
        assert_eq!(third.claims[0], MapClaim { map: 0, kept: None });
    }

    /// Points spread over the sphere of directions, as unit vectors.
    fn directions() -> Vec<Vec3> {
        let count = 500_u16;
        (0..count)
            .map(|place| {
                let share = (f32::from(place) + 0.5) / f32::from(count);
                let height = 1.0 - 2.0 * share;
                let around = f32::from(place) * crate::cascades::GOLDEN_ANGLE;
                let across = (1.0 - height * height).sqrt();
                Vec3::new(across * around.cos(), across * around.sin(), height)
            })
            .collect()
    }

    /// Where a point relative to the light falls in `view`: across, down,
    /// depth.
    fn projected(view: &LightView, relative: Vec3) -> Vec3 {
        let clip = view.clip_from_light * relative.extend(1.0);
        clip.truncate() / clip.w
    }

    #[test]
    fn the_view_of_a_spot_holds_its_cone_out_to_its_radius() {
        let direction = Vec3::new(0.3, 0.2, -1.0).normalize();
        let (outer, radius) = (0.6_f32, 12.0);
        let view = spot_view(direction, outer, radius);
        let mut inside = 0;
        for unit in directions() {
            let angle = unit.angle_between(direction);
            for distance in [LIGHT_SHADOW_NEAR * 2.0, 1.0, radius * 0.99] {
                let point = unit * distance;
                let place = projected(&view, point);
                let in_square = place.x.abs() <= 1.0 && place.y.abs() <= 1.0;
                if angle < outer {
                    inside += 1;
                    assert!(in_square, "{unit} {distance}: {place}");
                    assert!(place.z > 0.0 && place.z <= 1.0, "{place}");
                    assert!(view.sees(point, 0.0));
                }
                if !in_square {
                    assert!(angle > outer * 0.99);
                    assert!(!view.sees(point, 0.0));
                }
            }
        }
        assert!(inside > 0);
        // Nearer than the near plane or beyond the radius, nothing.
        assert!(!view.sees(direction * LIGHT_SHADOW_NEAR * 0.5, 0.0));
        assert!(!view.sees(direction * radius * 1.01, 0.0));
        assert!(view.sees(direction * radius * 1.01, radius * 0.02));
        // Depth falls away from the light.
        assert!(projected(&view, direction).z > projected(&view, direction * 2.0).z);
    }

    #[test]
    fn the_six_faces_of_a_cube_hold_the_sphere_where_vulkan_reads_them() {
        let radius = 8.0;
        for unit in directions() {
            let face = cube_face_of(unit);
            let view = cube_face_view(face, radius);
            // Far enough that the depth along the face's axis passes the
            // near plane, wherever the direction points.
            for distance in [LIGHT_SHADOW_NEAR * 2.0, 3.0, radius * 0.99] {
                let point = unit * distance;
                let place = projected(&view, point);
                // Where Vulkan's table of cube map faces reads the
                // direction.
                let [sc, tc, ma] = CUBE_FACE_AXES[face].map(|axis| axis.dot(unit));
                assert!(ma > 0.0);
                assert!((place.x - sc / ma).abs() < 1e-4, "{unit}: {place}");
                assert!((place.y - tc / ma).abs() < 1e-4, "{unit}: {place}");
                assert!(place.z > 0.0 && place.z <= 1.0);
                assert!(view.sees(point, 0.0));
            }
        }
        // Each face is the one of its own axis.
        for (face, [_, _, ahead]) in CUBE_FACE_AXES.iter().enumerate() {
            assert_eq!(cube_face_of(*ahead), face);
        }
        // Beyond the radius along its axis, a face sees nothing: the corners
        // of the cube beyond the sphere are left to the test of the light's
        // ball.
        for [_, _, ahead] in CUBE_FACE_AXES {
            let far = ahead * radius * 1.01;
            assert!((0..CUBE_FACES).all(|face| !cube_face_view(face, radius).sees(far, 0.0)));
        }
    }

    #[test]
    fn the_shaders_get_each_view_relative_to_the_camera() {
        let view = spot_view(Vec3::NEG_Z, 0.5, 10.0);
        let light = Vec3::new(100.0, -40.0, 6.0);
        let camera = Vec3::new(95.0, -38.0, 1.7);
        let record = view.record(camera - light);
        let point = Vec3::new(101.0, -39.0, 1.0);
        let clip =
            Mat4::from_cols_array(&record.clip_from_camera_relative) * (point - camera).extend(1.0);
        let expected = view.clip_from_light * (point - light).extend(1.0);
        assert!(clip.abs_diff_eq(expected, 1e-4), "{clip} {expected}");
        for (plane, original) in record.planes.iter().zip(view.planes) {
            let relative = Vec4::from_array(*plane);
            let distance = relative.truncate().dot(point - camera) + relative.w;
            let expected = original.truncate().dot(point - light) + original.w;
            assert!((distance - expected).abs() < 1e-4);
        }
    }

    #[test]
    fn a_comparison_of_a_lights_filter_reads_the_plane_of_its_surface() {
        // A floor 2 m under a point light, read 3 m away along the face of
        // its cube that looks east.
        let point = Vec3::new(3.0, 0.0, -2.0);
        let up = Vec3::Z;
        let ahead = 3.0;
        assert!((plane_ahead(point, point, up, ahead) - ahead).abs() < 1e-6);
        // A comparison a little higher on the face meets the floor farther
        // away, where the ray through it comes down to it.
        let tap = point + Vec3::new(0.0, 0.05, 0.02);
        let reached = plane_ahead(point, tap, up, ahead);
        let expected = ahead * point.z / tap.z;
        assert!((reached - expected).abs() < 1e-5, "{reached} {expected}");
        // A comparison whose ray runs along the floor or above it never
        // meets it: as far as the steepest slope allows.
        let level = Vec3::new(3.0, 0.0, 0.0);
        let limit = MAX_RECEIVER_SLOPE * level.distance(point);
        assert!((plane_ahead(point, level, up, ahead) - (ahead + limit)).abs() < 1e-5);
        // A surface the light grazes is held to the steepest slope.
        let grazed = Vec3::new(1.0, 0.0, 0.001).normalize();
        let near_tap = point + Vec3::new(0.0, 0.0, 0.01);
        let held = plane_ahead(point, near_tap, grazed, ahead);
        assert!(
            (held - ahead).abs() <= MAX_RECEIVER_SLOPE * 0.01 + 1e-5,
            "{held}"
        );
    }

    #[test]
    fn a_texel_spans_more_of_a_wider_cone_and_less_at_a_finer_resolution() {
        let spot = |outer_angle| Light {
            shape: LightShape::Spot {
                inner_angle: 0.0,
                outer_angle,
            },
            position: Vec3::ZERO,
            direction: Vec3::NEG_Z,
            colour: Vec3::ONE,
            intensity: 1.0,
            attenuation_radius: 10.0,
            shadow: LightShadow::Cast,
            key: LightKey(1),
        };
        let quarter = std::f32::consts::FRAC_PI_4;
        let point = Light {
            shape: LightShape::Point,
            ..spot(quarter)
        };
        assert!((texel_slope(&point, 512) - 2.0 / 512.0).abs() < 1e-7);
        assert!((texel_slope(&spot(quarter), 512) - texel_slope(&point, 512)).abs() < 1e-6);
        assert!(texel_slope(&spot(1.2), 1024) > texel_slope(&spot(0.5), 1024));
        assert!(texel_slope(&spot(0.5), 2048) < texel_slope(&spot(0.5), 1024));
        assert_eq!(light_views(&point).len(), CUBE_FACES);
        assert_eq!(light_views(&spot(0.5)).len(), 1);
        assert_eq!(ShadowMapKind::of(point.shape), ShadowMapKind::Point);
        assert_eq!(ShadowMapKind::Point.view_count(), CUBE_FACES);
        for (place, kind) in ShadowMapKind::ALL.into_iter().enumerate() {
            assert_eq!(kind.place(), place);
        }
    }
}
