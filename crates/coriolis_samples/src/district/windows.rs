//! The windows of the district that glow at night: here and there, someone
//! is home behind drawn curtains. A rule of the sample scene, not of the
//! engine: it shows surfaces that glow without a light of their own, which
//! light what is around them through the probes of indirect light alone.
//!
//! The curtains are lit with the street lamps, by the same switch the
//! server sets, and are plain drawn curtains by day.

use std::f32::consts::PI;

use coriolis_core::content::LightColour;
use coriolis_core::math::Vec3;

/// The name of the material of a lit curtain, as the debug panel shows it.
pub const LIT_CURTAIN: &str = "generated/lit_curtain";

/// The light a lamp of a home leaves on the inside of a curtain, in lux: a
/// bedside lamp, not a ceiling lit in full.
const CURTAIN_ILLUMINANCE: f32 = 50.0;

/// The share of the light on one side of a curtain that comes out of the
/// other, spread every way: a thick fabric. Brighter, the windows burn
/// white beside the street lamps, whose pools of light set the exposure.
const CURTAIN_TRANSMISSION: f32 = 0.2;

/// The colour of the light behind a curtain, in kelvins: warm house bulbs.
const CURTAIN_TEMPERATURE: f32 = 2_700.0;

/// How far behind the pane of its window a curtain hangs, in metres: clear
/// of the glass, within the thickness of the wall.
pub(super) const CURTAIN_GAP: f32 = 0.03;

/// Thickness of a curtain, in metres: a closed volume, the folds of a
/// fabric, still within the thickness of the wall.
pub(super) const CURTAIN_THICKNESS: f32 = 0.03;

/// One window of a room in this many has a lit curtain, on average: few
/// enough that the streets stay lit by their lamps.
const WINDOWS_PER_LIT_ONE: u32 = 40;

/// What the place of a room is multiplied by, one odd number per part, to
/// scatter the lit windows without a pattern.
const SCATTER: [u32; 4] = [0x9E37_79B9, 0x85EB_CA6B, 0xC2B2_AE35, 0x27D4_EB2F];

/// How far the scattered bits are folded onto themselves, so that the last
/// ones depend on all of them.
const SCATTER_FOLD: u32 = 15;

/// How bright a lit curtain is, in nits, with the colour of the light
/// behind it: an even surface that lets through a share of the light it
/// receives, L = τ E / π, about 3 nits.
#[must_use]
pub fn lit_curtain_nits() -> Vec3 {
    LightColour::Temperature(CURTAIN_TEMPERATURE).linear()
        * (CURTAIN_TRANSMISSION * CURTAIN_ILLUMINANCE / PI)
}

/// Whether the window of the room of a building at `storey`, `row` and
/// `bay` has a lit curtain: the same every time, scattered over the
/// district.
pub(super) fn has_lit_curtain(building: u16, storey: u16, row: u16, bay: u16) -> bool {
    let scattered = [building, storey, row, bay].into_iter().zip(SCATTER).fold(
        0_u32,
        |bits, (part, factor)| {
            let mixed = (bits ^ (u32::from(part) + 1)).wrapping_mul(factor);
            mixed ^ (mixed >> SCATTER_FOLD)
        },
    );
    scattered.is_multiple_of(WINDOWS_PER_LIT_ONE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lit_curtain_glows_warm_and_far_dimmer_than_a_street_lamp() {
        let nits = lit_curtain_nits();
        let luminance = coriolis_core::colour::LUMINANCE_WEIGHTS.dot(nits);
        assert!((2.0..5.0).contains(&luminance), "{luminance}");
        assert!(nits.x > nits.y && nits.y > nits.z, "{nits}");
        let lens = coriolis_core::colour::LUMINANCE_WEIGHTS
            .dot(super::super::lamps::street_lamp_glow_nits());
        assert!(luminance < lens / 100.0, "{lens}");
    }
}
