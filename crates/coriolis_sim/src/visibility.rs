//! What may be left out of the picture when it looks small and far.
//!
//! The rule is the same for every player, so that nobody sees what another
//! cannot: its values are the server's, sent to its clients as the other
//! tuning values are. Leaving out what can hide a character would show a
//! player hidden behind it, so what is large enough is never left out.

use coriolis_core::data::{InvalidValue, Record, require, require_not_negative};
use serde::{Deserialize, Serialize};

/// Widest angle the values may set, in degrees: beyond it whole pieces of
/// scenery would go at a few metres.
const MAX_SMALLEST_ANGLE: f32 = 5.0;

/// The values of the rule.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VisibilityTuning {
    /// An object that looks smaller than this angle, in degrees, its
    /// largest dimension seen from its nearest point, is not drawn. Zero
    /// leaves nothing out.
    pub smallest_angle: f32,
    /// An object at least this large in its largest dimension, in metres,
    /// may hide a character and is never left out, unless its settings
    /// allow it.
    pub cover_size: f32,
}

impl VisibilityTuning {
    /// The smallest angle, in radians.
    #[must_use]
    pub fn smallest_angle_radians(&self) -> f32 {
        self.smallest_angle.to_radians()
    }
}

impl Record for VisibilityTuning {
    fn validate(&self) -> Result<(), InvalidValue> {
        require(
            (0.0..=MAX_SMALLEST_ANGLE).contains(&self.smallest_angle),
            "smallest_angle",
            &format!("be between 0, nothing left out, and {MAX_SMALLEST_ANGLE} degrees"),
        )?;
        require_not_negative(self.cover_size, "cover_size")
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::{DataError, parse_record};

    use super::*;

    fn refused_field(text: &str) -> Option<&'static str> {
        match parse_record::<VisibilityTuning>(text) {
            Err(DataError::OutOfRange { field, .. }) => Some(field),
            _ => None,
        }
    }

    #[test]
    fn values_out_of_range_are_refused_with_the_name_of_the_field() {
        let read: VisibilityTuning =
            parse_record("(smallest_angle: 0.12, cover_size: 0.5)").unwrap();
        assert!((read.smallest_angle_radians() - 0.12_f32.to_radians()).abs() < 1e-9);
        assert_eq!(
            refused_field("(smallest_angle: -0.1, cover_size: 0.5)"),
            Some("smallest_angle")
        );
        assert_eq!(
            refused_field("(smallest_angle: 6.0, cover_size: 0.5)"),
            Some("smallest_angle")
        );
        assert_eq!(
            refused_field("(smallest_angle: NaN, cover_size: 0.5)"),
            Some("smallest_angle")
        );
        assert_eq!(
            refused_field("(smallest_angle: 0.1, cover_size: -1.0)"),
            Some("cover_size")
        );
        assert_eq!(
            refused_field("(smallest_angle: 0.0, cover_size: 0.0)"),
            None
        );
        assert!(parse_record::<VisibilityTuning>("(smallest_angle: 0.1)").is_err());
    }
}
