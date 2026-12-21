//! When the street lamps of the district are lit: a rule of the sample
//! scene, not of the engine. The server sets the switch of the lamps by it
//! as the world's clock runs; it needs nothing but the sun, so a client that
//! draws the district without a server can follow the same rule.

use std::f32::consts::PI;

use coriolis_core::content::{LightColour, LightSettings, LightShape, Mobility};
use coriolis_core::math::{Vec2, Vec3};
use coriolis_core::mesh::{Mesh, MeshTooLarge};

/// The switch the street lamps of the district follow.
pub const STREET_LAMP_SWITCH: &str = "street_lamps";

/// How high the sun stands when the street lamps go on as it sets, and off
/// as it rises, in degrees above the horizon: as it crosses the horizon.
pub const STREET_LAMPS_SUN_ALTITUDE: f32 = 0.0;

/// The light of a street lamp, in lumens: about a residential street lamp
/// with a warm white LED, which leaves some 40 lux at its foot from 4.4 m
/// up, as a lit street of a town.
const STREET_LAMP_LUMENS: f32 = 3_000.0;

/// The colour of the light of a street lamp, in kelvins: warm white.
const STREET_LAMP_TEMPERATURE: f32 = 3_000.0;

/// Half angle of the cone of a street lamp in full light, in degrees.
const STREET_LAMP_INNER_ANGLE: f32 = 40.0;

/// Half angle of the whole cone of a street lamp, in degrees: from 4.4 m
/// up it lights the ground about 12 m around its foot, so that the cones of
/// lamps 25 m apart meet.
const STREET_LAMP_OUTER_ANGLE: f32 = 70.0;

/// How far the light of a street lamp reaches, in metres: a little beyond
/// where the edge of its cone meets the ground.
const STREET_LAMP_REACH: f32 = 15.0;

/// The inner and outer radius of the lens under the lantern of a street
/// lamp, in metres: the ring between the pole and the rim of the lantern.
const LENS_RADII: (f32, f32) = (0.09, 0.2);

/// The heights of the inner and outer edge of the lens, in metres: the
/// underside of the lantern, lowered by a few millimetres so that the lens
/// is seen in front of it.
const LENS_HEIGHTS: (f32, f32) = (4.435, 4.495);

/// How far below the lowest point of the lens the light of a street lamp
/// is, in metres: the lens stays behind the light, out of its cone and out
/// of the shadow it casts.
const LIGHT_BELOW_LENS: f32 = 0.015;

/// Number of flat sides around the lens, as many as the lamp's.
const LENS_SIDES: u16 = 64;

/// The name of the material of the lens of a street lamp, which glows with
/// its light.
pub const STREET_LAMP_GLOW: &str = "street_lamp_glow";

/// The light of a street lamp, in the lamp's own space: a warm spot
/// pointing straight down from under its lantern, switched by
/// [`STREET_LAMP_SWITCH`], whose lens glows with it.
#[must_use]
pub(super) fn street_lamp_light() -> LightSettings {
    let (inner_height, _) = LENS_HEIGHTS;
    LightSettings {
        name: None,
        shape: LightShape::Spot {
            inner_angle: STREET_LAMP_INNER_ANGLE,
            outer_angle: STREET_LAMP_OUTER_ANGLE,
        },
        position: (0.0, 0.0, inner_height - LIGHT_BELOW_LENS),
        rotation: (0.0, 0.0, 0.0),
        lumens: STREET_LAMP_LUMENS,
        colour: LightColour::Temperature(STREET_LAMP_TEMPERATURE),
        attenuation_radius: STREET_LAMP_REACH,
        casts_shadow: true,
        mobility: Mobility::Immobile,
        priority: false,
        switch: Some(STREET_LAMP_SWITCH.to_owned()),
        glow: Some(STREET_LAMP_GLOW.to_owned()),
        on: true,
    }
}

/// The lens under the lantern of a street lamp, in the lamp's own space:
/// a ring facing down, which glows with the light.
///
/// # Errors
///
/// Fails when the mesh would hold more vertices than an index can address.
pub(super) fn street_lamp_lens() -> Result<Mesh, MeshTooLarge> {
    let (inner_radius, outer_radius) = LENS_RADII;
    let (inner_height, outer_height) = LENS_HEIGHTS;
    let mut lens = Mesh::default();
    // Followed outwards, the line has the outside of the surface below it.
    lens.push_lathe(
        &[
            Vec2::new(inner_radius, inner_height),
            Vec2::new(outer_radius, outer_height),
        ],
        LENS_SIDES,
    )?;
    Ok(lens)
}

/// How bright the lens of a lit street lamp is, in nits, with the colour of
/// its light: the luminance of an even surface the size of the lens seen
/// from below that gives out all the light of the lamp, L = Φ / (π A).
#[must_use]
pub fn street_lamp_glow_nits() -> Vec3 {
    let (inner_radius, outer_radius) = LENS_RADII;
    let area = PI * (outer_radius * outer_radius - inner_radius * inner_radius);
    LightColour::Temperature(STREET_LAMP_TEMPERATURE).linear() * (STREET_LAMP_LUMENS / (PI * area))
}

/// Whether the street lamps are lit when the sun lies along
/// `direction_to_sun`, a unit direction of the map's world space (Z up):
/// while the sun is below [`STREET_LAMPS_SUN_ALTITUDE`].
#[must_use]
pub fn street_lamps_lit(direction_to_sun: Vec3) -> bool {
    direction_to_sun.z < STREET_LAMPS_SUN_ALTITUDE.to_radians().sin()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A direction `degrees` above the horizon, towards the west.
    fn sun_at(degrees: f32) -> Vec3 {
        let altitude = degrees.to_radians();
        Vec3::new(-altitude.cos(), 0.0, altitude.sin())
    }

    #[test]
    fn a_street_lamp_lights_the_ground_around_its_foot_from_under_its_lens() {
        let light = street_lamp_light();
        let settings = coriolis_core::content::ModelSettings {
            lights: vec![light.clone()],
            ..coriolis_core::content::ModelSettings::default()
        };
        coriolis_core::data::Record::validate(&settings).unwrap();
        let placed = light.placed(coriolis_core::math::Mat4::IDENTITY);
        assert!((placed.direction - Vec3::NEG_Z).length() < 1e-6);
        let (inner_height, _) = LENS_HEIGHTS;
        assert!(placed.position.z < inner_height);
        // The edge of the cone meets the ground inside the reach of the
        // light, more than halfway to the next lamp.
        let edge = placed.position.z / STREET_LAMP_OUTER_ANGLE.to_radians().cos();
        let foot = placed.position.z * STREET_LAMP_OUTER_ANGLE.to_radians().tan();
        assert!(edge < STREET_LAMP_REACH, "{edge}");
        assert!(foot > 12.5 - 1.0, "{foot}");
        assert_eq!(light.switch.as_deref(), Some(STREET_LAMP_SWITCH));
        assert_eq!(light.glow.as_deref(), Some(STREET_LAMP_GLOW));
    }

    #[test]
    fn the_lens_faces_down_and_glows_with_the_light_it_gives() {
        let lens = street_lamp_lens().unwrap();
        assert!(lens.triangle_count() > 0);
        let normals: Vec<Vec3> = lens
            .vertices()
            .iter()
            .map(|vertex| Vec3::from(vertex.normal))
            .collect();
        assert!(normals.iter().all(|normal| normal.z < 0.0));
        // All the light of the lamp comes out of the lens.
        let (inner_radius, outer_radius) = LENS_RADII;
        let area = PI * (outer_radius * outer_radius - inner_radius * inner_radius);
        let luminance = coriolis_core::colour::LUMINANCE_WEIGHTS.dot(street_lamp_glow_nits());
        assert!((luminance * PI * area / STREET_LAMP_LUMENS - 1.0).abs() < 1e-3);
    }

    #[test]
    fn the_street_lamps_are_lit_while_the_sun_is_below_the_horizon() {
        assert!(!street_lamps_lit(sun_at(60.0)));
        assert!(!street_lamps_lit(sun_at(0.5)));
        assert!(street_lamps_lit(sun_at(-0.5)));
        assert!(street_lamps_lit(sun_at(-60.0)));
    }
}
