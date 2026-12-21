//! An object placed on a map.

use glam::EulerRot;
use serde::{Deserialize, Serialize};

use crate::content::light::{LightOverride, validate_overrides};
use crate::content::{
    ContentPath, Disappearance, ModelSettings, validate_detail, validate_lod_count,
};
use crate::data::{InvalidValue, Record, require};
use crate::math::{Mat4, Quat, Vec3};

/// Three numbers along X, Y and Z, as a placed object file writes them.
pub(crate) type Triplet = (f32, f32, f32);

/// The scale of an object placed without one.
const UNIT_SCALE: Triplet = (1.0, 1.0, 1.0);

fn unit_scale() -> Triplet {
    UNIT_SCALE
}

/// One model placed on a map: the content of one file of the map's
/// folder. Position, rotation and scale are written exactly as Blender's
/// object panel shows them.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PlacedObject {
    /// The model, as its path in the content without extension.
    pub model: String,
    /// Where its origin is, in metres.
    pub position: Triplet,
    /// How it is turned around X, then Y, then Z, in degrees: Blender's
    /// "XYZ Euler" mode. Not turned when left out.
    #[serde(default)]
    pub rotation: Triplet,
    /// How many times larger it is along each of its own axes. Its own
    /// size when left out.
    #[serde(default = "unit_scale")]
    pub scale: Triplet,
    /// The `detail` of the model's settings for this copy only, as an
    /// override of one instance in Unreal: one copy looked at closely can
    /// stay detailed without touching the others. The model's when left
    /// out.
    #[serde(default)]
    pub detail: Option<f32>,
    /// The `lod_count` of the model's settings for this copy only. The
    /// model's when left out.
    #[serde(default)]
    pub lod_count: Option<u32>,
    /// The `fade` of the model's settings for this copy only. The
    /// model's when left out.
    #[serde(default)]
    pub fade: Option<bool>,
    /// The `disappears` of the model's settings for this copy only. The
    /// model's when left out.
    #[serde(default)]
    pub disappears: Option<Disappearance>,
    /// What this copy changes of the lights of its model, for this copy
    /// only: `[(light: Name("bulb"), on: Some(false))]` switches off the
    /// light named "bulb". None when left out.
    #[serde(default)]
    pub lights: Vec<LightOverride>,
}

impl PlacedObject {
    /// The model that is placed.
    ///
    /// # Errors
    ///
    /// Fails when the name is not a path in the content. A record that
    /// was validated never fails.
    pub fn model_path(&self) -> Result<ContentPath, crate::content::InvalidContentPath> {
        ContentPath::new(&self.model)
    }

    /// Whether this copy may stop being drawn when it looks small and far:
    /// its own setting, else that of its model's `settings` when they could
    /// be read, else the engine's rule.
    #[must_use]
    pub fn disappearance(&self, settings: Option<&ModelSettings>) -> Disappearance {
        self.disappears
            .or(settings.map(|settings| settings.disappears))
            .unwrap_or_default()
    }

    /// Takes the model's own space to the world.
    #[must_use]
    pub fn world_from_local(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(
            Vec3::from(self.scale),
            blender_rotation(self.rotation),
            Vec3::from(self.position),
        )
    }
}

/// The turn of Blender's "XYZ Euler" mode by `(x, y, z)` degrees.
pub(crate) fn blender_rotation((x, y, z): Triplet) -> Quat {
    // Blender's XYZ mode turns around X first and Z last, each around the
    // fixed axes of the world.
    Quat::from_euler(
        EulerRot::ZYX,
        z.to_radians(),
        y.to_radians(),
        x.to_radians(),
    )
}

/// Whether three numbers are all numbers.
pub(crate) fn is_finite((x, y, z): Triplet) -> bool {
    x.is_finite() && y.is_finite() && z.is_finite()
}

impl Record for PlacedObject {
    fn validate(&self) -> Result<(), InvalidValue> {
        if let Err(error) = self.model_path() {
            return Err(InvalidValue::new(
                "model",
                format!("be a path in the content ({})", error.reason),
            ));
        }
        require(is_finite(self.position), "position", "be three numbers")?;
        require(is_finite(self.rotation), "rotation", "be three numbers")?;
        let (x, y, z) = self.scale;
        require(
            is_finite(self.scale) && x > 0.0 && y > 0.0 && z > 0.0,
            "scale",
            "be three numbers greater than zero (mirrored placement is not supported yet)",
        )?;
        if let Some(detail) = self.detail {
            validate_detail(detail, "detail")?;
        }
        if let Some(count) = self.lod_count {
            validate_lod_count(count, "lod_count")?;
        }
        validate_overrides(&self.lights)
    }
}

#[cfg(test)]
mod tests {
    use crate::data::{DataError, parse_record};

    use super::*;

    /// Slack on positions, in metres, for the rounding of 32-bit floats.
    const TOLERANCE: f32 = 1e-5;

    fn refused_field(text: &str) -> Option<&'static str> {
        match parse_record::<PlacedObject>(text) {
            Err(DataError::OutOfRange { field, .. }) => Some(field),
            _ => None,
        }
    }

    #[test]
    fn a_placed_object_is_read_with_its_defaults() {
        let placed: PlacedObject =
            parse_record("(model: \"samples/crate\", position: (1.0, 2.0, 0.5))").unwrap();
        assert_eq!(placed.model_path().unwrap().as_str(), "samples/crate");
        assert_eq!(placed.rotation, (0.0, 0.0, 0.0));
        assert_eq!(placed.scale, (1.0, 1.0, 1.0));
        assert_eq!((placed.detail, placed.lod_count), (None, None));
        assert_eq!((placed.fade, placed.disappears), (None, None));
        let moved = placed.world_from_local().transform_point3(Vec3::ZERO);
        assert!(moved.abs_diff_eq(Vec3::new(1.0, 2.0, 0.5), TOLERANCE));
    }

    #[test]
    fn what_cannot_place_an_object_is_refused() {
        let with = |rest: &str| format!("(model: \"samples/crate\", position: (0, 0, 0), {rest})");
        assert_eq!(refused_field(&with("scale: (1, 0, 1)")), Some("scale"));
        assert_eq!(refused_field(&with("scale: (1, -1, 1)")), Some("scale"));
        assert_eq!(refused_field(&with("scale: (1, inf, 1)")), Some("scale"));
        assert_eq!(
            refused_field(&with("rotation: (NaN, 0, 0)")),
            Some("rotation")
        );
        assert_eq!(
            refused_field("(model: \"samples/crate\", position: (0, inf, 0))"),
            Some("position")
        );
        assert_eq!(
            refused_field("(model: \"../crate\", position: (0, 0, 0))"),
            Some("model")
        );
        assert_eq!(refused_field(&with("detail: Some(0.0)")), Some("detail"));
        assert_eq!(
            refused_field(&with("lod_count: Some(0)")),
            Some("lod_count")
        );
        let overridden: PlacedObject = parse_record(&with(
            "detail: Some(2.0), lod_count: Some(1), fade: Some(false), disappears: Some(Never)",
        ))
        .unwrap();
        assert_eq!(
            (overridden.detail, overridden.lod_count),
            (Some(2.0), Some(1))
        );
        assert_eq!(
            (overridden.fade, overridden.disappears),
            (Some(false), Some(Disappearance::Never))
        );
        assert!(matches!(
            parse_record::<PlacedObject>("(model: \"samples/crate\")"),
            Err(DataError::Syntax { .. })
        ));
    }

    #[test]
    fn degrees_turn_an_object_as_blender_does() {
        let turned = |rotation: Triplet| {
            PlacedObject {
                model: "samples/crate".to_owned(),
                position: (0.0, 0.0, 0.0),
                rotation,
                scale: UNIT_SCALE,
                detail: None,
                lod_count: None,
                fade: None,
                disappears: None,
                lights: Vec::new(),
            }
            .world_from_local()
        };
        // A quarter turn around Z takes +X to +Y.
        let around_z = turned((0.0, 0.0, 90.0));
        assert!(
            around_z
                .transform_vector3(Vec3::X)
                .abs_diff_eq(Vec3::Y, TOLERANCE)
        );
        // Around X first, then around Z: +Y goes up, and stays up.
        let both = turned((90.0, 0.0, 90.0));
        assert!(
            both.transform_vector3(Vec3::Y)
                .abs_diff_eq(Vec3::Z, TOLERANCE)
        );
        // And +Z goes to -Y, which the turn around Z then takes to +X.
        assert!(
            both.transform_vector3(Vec3::Z)
                .abs_diff_eq(Vec3::X, TOLERANCE)
        );
    }

    #[test]
    fn scale_applies_along_the_own_axes_of_the_object() {
        let placed = PlacedObject {
            model: "samples/crate".to_owned(),
            position: (10.0, 0.0, 0.0),
            rotation: (0.0, 0.0, 90.0),
            scale: (2.0, 1.0, 1.0),
            detail: None,
            lod_count: None,
            fade: None,
            disappears: None,
            lights: Vec::new(),
        };
        let corner = placed.world_from_local().transform_point3(Vec3::X);
        assert!(corner.abs_diff_eq(Vec3::new(10.0, 2.0, 0.0), TOLERANCE));
    }

    #[test]
    fn a_copy_takes_over_only_what_it_names() {
        let read = |text: &str| parse_record::<PlacedObject>(text).unwrap();
        let plain = read("(model: \"samples/crate\", position: (0, 0, 0))");
        let never =
            read("(model: \"samples/crate\", position: (0, 0, 0), disappears: Some(Never))");
        let allowed = ModelSettings {
            disappears: Disappearance::Allowed,
            ..ModelSettings::default()
        };
        assert_eq!(plain.disappearance(None), Disappearance::Auto);
        assert_eq!(plain.disappearance(Some(&allowed)), Disappearance::Allowed);
        assert_eq!(never.disappearance(Some(&allowed)), Disappearance::Never);
        assert_eq!(never.disappearance(None), Disappearance::Never);
    }
}
