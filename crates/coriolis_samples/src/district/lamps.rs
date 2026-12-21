//! When the street lamps of the district are lit: a rule of the sample
//! scene, not of the engine. The server sets the switch of the lamps by it
//! as the world's clock runs; it needs nothing but the sun, so a client that
//! draws the district without a server can follow the same rule.

use coriolis_core::math::Vec3;

/// The switch the street lamps of the district follow.
pub const STREET_LAMP_SWITCH: &str = "street_lamps";

/// How high the sun stands when the street lamps go on as it sets, and off
/// as it rises, in degrees above the horizon: as it crosses the horizon.
pub const STREET_LAMPS_SUN_ALTITUDE: f32 = 0.0;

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
    fn the_street_lamps_are_lit_while_the_sun_is_below_the_horizon() {
        assert!(!street_lamps_lit(sun_at(60.0)));
        assert!(!street_lamps_lit(sun_at(0.5)));
        assert!(street_lamps_lit(sun_at(-0.5)));
        assert!(street_lamps_lit(sun_at(-60.0)));
    }
}
