//! Point and spot lights, as Unreal's, in physical units: an intensity in
//! candela, a linear colour, an attenuation radius in metres beyond which a
//! light adds nothing, and for a spot its inner and outer half angles. The
//! program converts lumens to candela as Unreal does. Every light is lit in
//! real time: immobile lights are given once and again whenever one
//! changes, moving lights with every frame.
//!
//! A frame keeps the lights whose sphere of influence it sees, the nearest
//! first, up to [`MAX_FRAME_LIGHTS`]; the light grid of `light_grid.rs`
//! then lists, for each cell of the picture, those that reach it.

use std::cmp::Ordering;
use std::collections::HashSet;

use coriolis_core::math::Vec3;

use crate::culling::Frustum;
use crate::error::RenderError;
use crate::interface::{LIGHT_IS_SPOT, LightRecord, MAX_VISIBLE_LIGHTS, NO_LIGHT_SHADOW};
use crate::light_shadows::LightShadowFigures;
use crate::shading::{distance_falloff, spot_cone};

/// Widest outer half angle of a spot, in radians: Unreal's 89 degrees.
pub const MAX_SPOT_HALF_ANGLE: f32 = 1.553_343;

/// Least by which the outer half angle of a spot stays beyond its inner
/// one, in radians, as Unreal's: a spot whose two angles are equal still
/// fades over this.
pub const MIN_CONE_GAP: f32 = 0.001;

/// How far from one the length of the direction of a spot may be.
const UNIT_TOLERANCE: f32 = 1e-3;

/// Most point and spot lights one frame draws: those in view beyond it,
/// the farthest from the camera, are left out and counted.
pub const MAX_FRAME_LIGHTS: usize = MAX_VISIBLE_LIGHTS as usize;

/// The stable identity of a light, which the program gives it: what the
/// shadows of an immobile light, kept in memory, are found again by when
/// the lights are given anew.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LightKey(pub u64);

/// The shape of a light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LightShape {
    /// A bulb: as much light in every direction.
    Point,
    /// A lamp pointed somewhere: all its light inside the inner half angle
    /// from where it points, fading to nothing at the outer one, as
    /// Unreal's Spot Light.
    Spot {
        /// Half angle of the cone of full light, in radians, from 0 to the
        /// outer one.
        inner_angle: f32,
        /// Half angle beyond which no light leaves, in radians, above 0 and
        /// at most [`MAX_SPOT_HALF_ANGLE`].
        outer_angle: f32,
    },
}

/// Whether a light casts a shadow, and how much it matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LightShadow {
    /// It lights without a shadow.
    #[default]
    None,
    /// It casts a shadow when the budget of shadows has room for it, the
    /// nearest first.
    Cast,
    /// It always keeps its shadow, whatever the budget: a light whose
    /// shadow is information for the player.
    Priority,
}

/// One point or spot light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    /// Point or spot, with the cone of a spot.
    pub shape: LightShape,
    /// Where the light is in the world, in metres.
    pub position: Vec3,
    /// Unit vector a spot points along; a point light does not read it.
    pub direction: Vec3,
    /// Linear colour, which multiplies the intensity.
    pub colour: Vec3,
    /// Luminous intensity, in candela: lumens divided by 4 pi for a point
    /// light, by 2 pi (1 - the cosine of its outer half angle) for a spot,
    /// as Unreal converts them.
    pub intensity: f32,
    /// Distance beyond which the light adds nothing, in metres, above 0.
    pub attenuation_radius: f32,
    /// Whether it casts a shadow.
    pub shadow: LightShadow,
    /// Its stable identity.
    pub key: LightKey,
}

/// What of a light decides what its shadow shows: where it is, where it
/// points, its cone and its reach. A change of colour or of intensity alone
/// leaves it as it was, and with it the shadow of an immobile light kept in
/// memory.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightPlacement {
    /// Point or spot, with the cone of a spot.
    pub shape: LightShape,
    /// Where the light is in the world, in metres.
    pub position: Vec3,
    /// Unit vector a spot points along.
    pub direction: Vec3,
    /// Distance beyond which the light adds nothing, in metres.
    pub attenuation_radius: f32,
}

impl Light {
    /// What of the light decides what its shadow shows.
    #[must_use]
    pub fn placement(&self) -> LightPlacement {
        LightPlacement {
            shape: self.shape,
            position: self.position,
            direction: self.direction,
            attenuation_radius: self.attenuation_radius,
        }
    }

    /// Checks that the light can be drawn: finite values, a colour and an
    /// intensity of no negative light, a radius above 0, the half angles of
    /// a spot in their range and its direction of unit length.
    ///
    /// # Errors
    ///
    /// [`RenderError::InvalidLight`] naming the light and what is wrong.
    pub fn validate(&self) -> Result<(), RenderError> {
        let invalid = |problem| RenderError::InvalidLight {
            key: self.key.0,
            problem,
        };
        if !self.position.is_finite() {
            return Err(invalid("its position is not finite"));
        }
        if !self.colour.is_finite() || self.colour.min_element() < 0.0 {
            return Err(invalid("its colour is not finite or below zero"));
        }
        if !self.intensity.is_finite() || self.intensity < 0.0 {
            return Err(invalid("its intensity is not finite or below zero"));
        }
        if !self.attenuation_radius.is_finite() || self.attenuation_radius <= 0.0 {
            return Err(invalid(
                "its attenuation radius is not finite and above zero",
            ));
        }
        if let LightShape::Spot {
            inner_angle,
            outer_angle,
        } = self.shape
        {
            if !(outer_angle > 0.0 && outer_angle <= MAX_SPOT_HALF_ANGLE) {
                return Err(invalid(
                    "its outer half angle is not above 0 and at most 89 degrees",
                ));
            }
            if !(0.0..=outer_angle).contains(&inner_angle) {
                return Err(invalid(
                    "its inner half angle is not between 0 and the outer one",
                ));
            }
            if !self.direction.is_finite() || (self.direction.length() - 1.0).abs() > UNIT_TOLERANCE
            {
                return Err(invalid("its direction is not a unit vector"));
            }
        }
        Ok(())
    }

    /// The illuminance the light gives at `point`, in lux, red, green and
    /// blue, facing it: its intensity times its colour times the falloff
    /// with distance and, for a spot, its cone, as the shaders work it out.
    #[must_use]
    pub fn illuminance_at(&self, point: Vec3) -> Vec3 {
        let offset = point - self.position;
        let falloff = distance_falloff(offset.length_squared(), self.attenuation_radius);
        let cone = match self.shape {
            LightShape::Point => 1.0,
            LightShape::Spot {
                inner_angle,
                outer_angle,
            } => {
                let (cos_outer, scale) = cone_terms(inner_angle, outer_angle);
                spot_cone(
                    offset.normalize_or_zero().dot(self.direction),
                    cos_outer,
                    scale,
                )
            }
        };
        self.colour * self.intensity * falloff * cone
    }

    /// The light as the shaders read it, placed relative to a camera at
    /// `camera`, without a shadow.
    pub(crate) fn record(&self, camera: Vec3) -> LightRecord {
        let (direction, cos_outer, cone_scale, flags) = match self.shape {
            LightShape::Point => (Vec3::ZERO, -1.0, 0.0, 0),
            LightShape::Spot {
                inner_angle,
                outer_angle,
            } => {
                let (cos_outer, scale) = cone_terms(inner_angle, outer_angle);
                (self.direction, cos_outer, scale, LIGHT_IS_SPOT)
            }
        };
        LightRecord {
            position_radius: (self.position - camera)
                .extend(self.attenuation_radius)
                .to_array(),
            intensity: (self.colour * self.intensity).extend(0.0).to_array(),
            direction_cone: direction.extend(cos_outer).to_array(),
            cone_scale,
            flags,
            shadow: NO_LIGHT_SHADOW,
            padding_1: 0,
        }
    }
}

/// The cosine of the outer half angle of a spot, and one over the
/// difference between the cosines of its inner and outer half angles, the
/// outer kept at least [`MIN_CONE_GAP`] beyond the inner, as Unreal's.
pub(crate) fn cone_terms(inner_angle: f32, outer_angle: f32) -> (f32, f32) {
    let cos_outer = outer_angle.max(inner_angle + MIN_CONE_GAP).cos();
    (cos_outer, 1.0 / (inner_angle.cos() - cos_outer))
}

/// Checks every light of `lights` and that no two share a key, nor one a
/// key of `taken`.
///
/// # Errors
///
/// [`RenderError::InvalidLight`] for a light that cannot be drawn,
/// [`RenderError::DuplicateLightKey`] for a key given twice.
pub(crate) fn validate_lights(
    lights: &[Light],
    taken: &HashSet<LightKey>,
) -> Result<HashSet<LightKey>, RenderError> {
    let mut keys = HashSet::with_capacity(lights.len());
    for light in lights {
        light.validate()?;
        if taken.contains(&light.key) || !keys.insert(light.key) {
            return Err(RenderError::DuplicateLightKey { key: light.key.0 });
        }
    }
    Ok(keys)
}

/// How many point and spot lights a frame had, and what became of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LightFigures {
    /// Immobile lights in the scene.
    pub immobile: u64,
    /// Moving lights of the frame.
    pub moving: u64,
    /// Lights in view the frame draws.
    pub visible: u64,
    /// Lights in view left out because the frame holds no more than
    /// [`MAX_FRAME_LIGHTS`]: the farthest.
    pub left_out: u64,
    /// What the graphics card counted of the light grid, when it was asked
    /// to count.
    pub grid: Option<LightGridFigures>,
    /// Which lights in view cast a shadow, and what their shadow maps took.
    pub shadows: LightShadowFigures,
}

/// What the graphics card counted of the light grid of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LightGridFigures {
    /// The most lights that touch one cell, those it had no room for
    /// included.
    pub most_in_cell: u64,
    /// Lights left out of a cell that had no room for them, one per light
    /// and cell: what lights less than it should there.
    pub left_out_of_cells: u64,
}

/// A light a frame sees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SeenLight {
    /// The light.
    pub(crate) light: Light,
    /// Whether it is one of the moving lights of the frame.
    pub(crate) moves: bool,
    /// The square of its distance from the camera, in square metres.
    pub(crate) distance_squared: f32,
}

/// The lights a frame draws, as the shaders read them.
pub(crate) struct FrameLights {
    /// The lights in view, nearest first.
    pub(crate) seen: Vec<SeenLight>,
    /// The same relative to the camera, as the shaders read them, without
    /// their shadows.
    pub(crate) records: Vec<LightRecord>,
    /// How many there were and what became of them; nothing counted by the
    /// graphics card yet.
    pub(crate) figures: LightFigures,
}

/// The lights of `immobile` and `moving` a camera at `camera` sees, whose
/// view `frustum` bounds relative to it: those whose sphere of influence it
/// sees, the nearest first, at most [`MAX_FRAME_LIGHTS`].
pub(crate) fn frame_lights(
    immobile: &[Light],
    moving: &[Light],
    camera: Vec3,
    frustum: &Frustum,
) -> FrameLights {
    let moves = immobile
        .iter()
        .map(|light| (light, false))
        .chain(moving.iter().map(|light| (light, true)));
    let mut seen: Vec<SeenLight> = moves
        .filter(|(light, _)| {
            !frustum.is_out_of_view(light.position - camera, light.attenuation_radius)
        })
        .map(|(light, moves)| SeenLight {
            light: *light,
            moves,
            distance_squared: light.position.distance_squared(camera),
        })
        .collect();
    seen.sort_by(|a, b| {
        a.distance_squared
            .partial_cmp(&b.distance_squared)
            .unwrap_or(Ordering::Equal)
    });
    let left_out = seen.len().saturating_sub(MAX_FRAME_LIGHTS);
    seen.truncate(MAX_FRAME_LIGHTS);
    let count = |count: usize| u64::try_from(count).unwrap_or(u64::MAX);
    FrameLights {
        figures: LightFigures {
            immobile: count(immobile.len()),
            moving: count(moving.len()),
            visible: count(seen.len()),
            left_out: count(left_out),
            grid: None,
            shadows: LightShadowFigures::default(),
        },
        records: seen.iter().map(|seen| seen.light.record(camera)).collect(),
        seen,
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use super::*;
    use crate::projection::{clip_from_view, view_from_camera_relative_world};

    fn bulb(key: u64, position: Vec3) -> Light {
        Light {
            shape: LightShape::Point,
            position,
            direction: Vec3::ZERO,
            colour: Vec3::ONE,
            intensity: 100.0,
            attenuation_radius: 10.0,
            shadow: LightShadow::None,
            key: LightKey(key),
        }
    }

    fn spot(key: u64) -> Light {
        Light {
            shape: LightShape::Spot {
                inner_angle: 0.3,
                outer_angle: 0.5,
            },
            direction: Vec3::NEG_Z,
            ..bulb(key, Vec3::new(0.0, 0.0, 5.0))
        }
    }

    /// A camera at the origin looking along +Y, the engine's forward.
    fn frustum() -> Frustum {
        Frustum::new(
            clip_from_view(FRAC_PI_2, 16.0 / 9.0, 0.05) * view_from_camera_relative_world(Vec3::Y),
        )
    }

    #[test]
    fn a_valid_light_passes_and_each_wrong_value_is_named() {
        assert!(bulb(1, Vec3::ZERO).validate().is_ok());
        assert!(spot(2).validate().is_ok());
        let problem = |light: Light| match light.validate() {
            Err(RenderError::InvalidLight { key, problem }) => {
                assert_eq!(key, light.key.0);
                problem
            }
            other => panic!("{other:?}"),
        };
        let wrong = [
            Light {
                intensity: -1.0,
                ..bulb(3, Vec3::ZERO)
            },
            Light {
                intensity: f32::NAN,
                ..bulb(3, Vec3::ZERO)
            },
            Light {
                attenuation_radius: 0.0,
                ..bulb(3, Vec3::ZERO)
            },
            Light {
                position: Vec3::new(f32::INFINITY, 0.0, 0.0),
                ..bulb(3, Vec3::ZERO)
            },
            Light {
                colour: Vec3::new(1.0, -0.1, 1.0),
                ..bulb(3, Vec3::ZERO)
            },
            Light {
                shape: LightShape::Spot {
                    inner_angle: 0.6,
                    outer_angle: 0.5,
                },
                ..spot(3)
            },
            Light {
                shape: LightShape::Spot {
                    inner_angle: 0.0,
                    outer_angle: 1.6,
                },
                ..spot(3)
            },
            Light {
                shape: LightShape::Spot {
                    inner_angle: 0.0,
                    outer_angle: 0.0,
                },
                ..spot(3)
            },
            Light {
                direction: Vec3::new(0.0, 0.0, -2.0),
                ..spot(3)
            },
        ];
        let mut problems: Vec<&str> = wrong.into_iter().map(problem).collect();
        assert!(problems.iter().all(|problem| !problem.is_empty()));
        problems.dedup();
        assert_eq!(problems.len(), 7, "{problems:?}");
        // A point light reads no direction.
        assert!(
            Light {
                direction: Vec3::ZERO,
                ..bulb(4, Vec3::ZERO)
            }
            .validate()
            .is_ok()
        );
    }

    #[test]
    fn a_key_given_twice_is_refused() {
        let lights = [bulb(1, Vec3::ZERO), bulb(2, Vec3::X)];
        let keys = validate_lights(&lights, &HashSet::new()).unwrap();
        assert_eq!(keys.len(), 2);
        assert!(matches!(
            validate_lights(&[bulb(1, Vec3::ZERO), bulb(1, Vec3::X)], &HashSet::new()),
            Err(RenderError::DuplicateLightKey { key: 1 })
        ));
        assert!(matches!(
            validate_lights(&[bulb(2, Vec3::Y)], &keys),
            Err(RenderError::DuplicateLightKey { key: 2 })
        ));
    }

    #[test]
    fn colour_and_intensity_leave_the_placement_of_a_light_as_it_is() {
        let light = spot(1);
        let dimmed = Light {
            intensity: 0.0,
            colour: Vec3::new(1.0, 0.5, 0.2),
            ..light
        };
        assert_eq!(light.placement(), dimmed.placement());
        let moved = Light {
            position: Vec3::ONE,
            ..light
        };
        assert_ne!(light.placement(), moved.placement());
    }

    #[test]
    fn a_light_is_brighter_near_it_and_adds_nothing_beyond_its_radius() {
        let light = bulb(1, Vec3::ZERO);
        let near = light.illuminance_at(Vec3::new(1.0, 0.0, 0.0));
        let far = light.illuminance_at(Vec3::new(2.0, 0.0, 0.0));
        assert!((near.x - 100.0).abs() < 0.1, "{near}");
        assert!((near.x / far.x - 4.0).abs() < 0.05, "{near} {far}");
        assert_eq!(light.illuminance_at(Vec3::new(10.0, 0.0, 0.0)), Vec3::ZERO);
        assert_eq!(light.illuminance_at(Vec3::new(0.0, 30.0, 0.0)), Vec3::ZERO);
    }

    #[test]
    fn a_spot_lights_only_inside_its_cone() {
        let light = spot(1);
        let below = Vec3::new(0.0, 0.0, 3.0);
        let lit = light.illuminance_at(below);
        assert!((lit.x - 100.0 / 4.0).abs() < 0.1, "{lit}");
        // Beyond the outer half angle, 0.5 radians, nothing.
        let aside = Vec3::new(2.0 * 0.6_f32.tan(), 0.0, 3.0);
        assert_eq!(light.illuminance_at(aside), Vec3::ZERO);
        // Behind the lamp, nothing.
        assert_eq!(light.illuminance_at(Vec3::new(0.0, 0.0, 6.0)), Vec3::ZERO);
        // A spot whose two angles are equal still fades over a small gap.
        let (cos_outer, scale) = cone_terms(0.4, 0.4);
        assert!(scale.is_finite() && cos_outer < 0.4_f32.cos());
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "whole metres and candelas subtract exactly"
    )]
    fn the_shaders_get_the_light_relative_to_the_camera() {
        let camera = Vec3::new(100.0, 200.0, 2.0);
        let record = spot(7).record(camera);
        assert_eq!(record.position_radius, [-100.0, -200.0, 3.0, 10.0]);
        assert_eq!(record.intensity, [100.0, 100.0, 100.0, 0.0]);
        assert_eq!(record.flags, LIGHT_IS_SPOT);
        assert!((record.direction_cone[3] - 0.5_f32.cos()).abs() < 1e-6);
        let point = bulb(8, Vec3::ZERO).record(Vec3::ZERO);
        assert_eq!(point.flags, 0);
    }

    #[test]
    fn a_frame_keeps_the_lights_it_sees_nearest_first() {
        let lights = [
            bulb(1, Vec3::new(0.0, 30.0, 0.0)),
            bulb(2, Vec3::new(0.0, 5.0, 0.0)),
            // Behind the camera, beyond its radius.
            bulb(3, Vec3::new(0.0, -20.0, 0.0)),
            // Behind the camera, but its light reaches in front.
            bulb(4, Vec3::new(0.0, -5.0, 0.0)),
        ];
        let moving = [bulb(5, Vec3::new(0.0, 10.0, 0.0))];
        let frame = frame_lights(&lights, &moving, Vec3::ZERO, &frustum());
        let distances: Vec<f32> = frame
            .records
            .iter()
            .map(|record| record.position_radius[1])
            .collect();
        assert_eq!(distances, [5.0, -5.0, 10.0, 30.0]);
        assert_eq!(
            frame.figures,
            LightFigures {
                immobile: 4,
                moving: 1,
                visible: 4,
                left_out: 0,
                grid: None,
                shadows: LightShadowFigures::default(),
            }
        );
    }

    #[test]
    fn a_frame_holds_no_more_lights_than_its_limit_and_counts_the_others() {
        let lights: Vec<Light> = (0..MAX_FRAME_LIGHTS + 10)
            .map(|place| {
                #[expect(clippy::cast_precision_loss, reason = "a small count")]
                let distance = 1.0 + place as f32 * 0.1;
                bulb(place as u64, Vec3::new(0.0, distance, 0.0))
            })
            .collect();
        let frame = frame_lights(&lights, &[], Vec3::ZERO, &frustum());
        assert_eq!(frame.records.len(), MAX_FRAME_LIGHTS);
        assert_eq!(frame.figures.left_out, 10);
        // The farthest are those left out.
        let farthest = frame.records.last().unwrap().position_radius[1];
        #[expect(clippy::cast_precision_loss, reason = "a small count")]
        let first_left_out = 1.0 + MAX_FRAME_LIGHTS as f32 * 0.1;
        assert!(farthest < first_left_out);
    }
}
