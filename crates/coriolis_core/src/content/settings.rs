//! The settings of a model: the optional file beside its source, of the
//! same name, which takes over what the engine decides by itself.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::bytes::ByteWriter;
use crate::content::light::{LightSettings, validate_model_lights};
use crate::content::{CollisionSettings, ContentPath};
use crate::data::{InvalidValue, Record, parse_record, require};
use crate::fingerprint::Fingerprint;

/// The extension of the settings file of a model, beside its source.
pub const MODEL_SETTINGS_EXTENSION: &str = "ron";

/// Most levels of detail a model has, the full model included: the number
/// of colours of the view that shows them.
pub const MAX_DETAIL_LEVELS: u32 = 8;

/// Share of the triangles of a level of detail that the next one keeps,
/// unless the model says otherwise: half, as Unreal's automatic levels do.
pub const DEFAULT_REDUCTION: f32 = 0.5;

/// Smallest share a model may ask each level to keep: below it, levels
/// would be too far apart to change without a jump.
pub const MIN_REDUCTION: f32 = 0.1;

/// Largest share a model may ask each level to keep: above it, levels
/// would be too close to be worth their memory.
pub const MAX_REDUCTION: f32 = 0.9;

/// How much more detailed than the engine would choose a model stays,
/// unless it says otherwise: not at all.
pub const DEFAULT_DETAIL: f32 = 1.0;

fn default_detail() -> f32 {
    DEFAULT_DETAIL
}

fn default_reduction() -> f32 {
    DEFAULT_REDUCTION
}

fn keeps_seams() -> bool {
    true
}

fn fades() -> bool {
    true
}

/// Whether a model may stop being drawn when it looks small and far: the
/// rule is the server's and the same for every player.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub enum Disappearance {
    /// By the engine's rule: it goes when it looks smaller than the
    /// server's angle, unless it is large enough to hide a character.
    #[default]
    Auto,
    /// Never, however small it looks.
    Never,
    /// Even when it is large enough to hide a character: for what the
    /// artist knows hides nobody, such as a cable, a thin pole or a
    /// grating.
    Allowed,
}

impl Disappearance {
    /// A number that stands for it in a fingerprint.
    #[must_use]
    pub fn number(self) -> u8 {
        match self {
            Self::Auto => 0,
            Self::Never => 1,
            Self::Allowed => 2,
        }
    }
}

/// The settings of a model: the content of the optional file beside its
/// source, of the same name. A model without that file has the defaults.
///
/// `collision`, `reduction` and `keep_seams` are part of what import
/// makes: changing one imports the model again. The others, its lights
/// included, are read when the model is drawn.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelSettings {
    /// What the model does on each collision channel.
    #[serde(default)]
    pub collision: CollisionSettings,
    /// How much farther than the engine would choose the model keeps each
    /// level of detail: at 2 it stays detailed twice as far. Unreal's
    /// Screen Size of the levels of one mesh, lowered for all at once.
    #[serde(default = "default_detail")]
    pub detail: f32,
    /// How many levels of detail are used, the full model included: at 3
    /// the model never goes below level 2, at 1 it is always drawn whole.
    /// All those generated when left out.
    #[serde(default)]
    pub lod_count: Option<u32>,
    /// Share of the triangles of a level that the next one keeps.
    #[serde(default = "default_reduction")]
    pub reduction: f32,
    /// Whether the seams of the texture and the hard edges are kept at
    /// every level. When not, they may melt from the third level on, which
    /// lets a model with many islands of texture reduce further.
    #[serde(default = "keeps_seams")]
    pub keep_seams: bool,
    /// Whether the model cross-fades between two levels of detail; when
    /// not, it changes level at once. Unreal's Dithered LOD Transition.
    #[serde(default = "fades")]
    pub fade: bool,
    /// Whether the model may stop being drawn when it looks small and far.
    #[serde(default)]
    pub disappears: Disappearance,
    /// The lights every copy of the model brings, placed from its origin,
    /// as the lights of a Blueprint: a street lamp and its light. A placed
    /// copy overrides one by its name or its place in this list. None when
    /// left out.
    #[serde(default)]
    pub lights: Vec<LightSettings>,
}

impl Default for ModelSettings {
    fn default() -> Self {
        Self {
            collision: CollisionSettings::default(),
            detail: DEFAULT_DETAIL,
            lod_count: None,
            reduction: DEFAULT_REDUCTION,
            keep_seams: true,
            fade: true,
            disappears: Disappearance::Auto,
            lights: Vec::new(),
        }
    }
}

impl ModelSettings {
    /// The settings file of a model named without extension.
    #[must_use]
    pub fn file_of(model: &ContentPath) -> ContentPath {
        model.with_extension(MODEL_SETTINGS_EXTENSION)
    }

    /// Reads the settings of `model` in the content folder `content`: the
    /// defaults when it has no settings file, none when its file cannot be
    /// read or holds settings that cannot be used. Importing the model
    /// reports what is wrong with such a file.
    #[must_use]
    pub fn read(content: &Path, model: &ContentPath) -> Option<Self> {
        match Self::file_of(model).locate(content) {
            Ok(path) => fs::read_to_string(path)
                .ok()
                .and_then(|text| parse_record::<Self>(&text).ok()),
            Err(_) => Some(Self::default()),
        }
    }

    /// What tells apart two versions of a settings file whose difference
    /// changes what import makes: the fingerprint of the settings import
    /// reads, or of the whole text when it cannot be read, so that a
    /// broken file is a change and its import reports it. Changing a
    /// setting read when the model is drawn leaves it as it was.
    #[must_use]
    pub fn import_fingerprint(text: &str) -> Fingerprint {
        parse_record::<Self>(text).map_or_else(
            |_| Fingerprint::of(text.as_bytes()),
            |settings| settings.fingerprint_for_import(),
        )
    }

    /// The fingerprint of the settings import reads in these settings. A
    /// model without a settings file has that of the defaults: writing a
    /// file that only sets what is read when drawing imports nothing.
    #[must_use]
    pub fn fingerprint_for_import(&self) -> Fingerprint {
        let mut writer = ByteWriter::new();
        writer.u8(self.collision.movement as u8);
        writer.u8(self.collision.shots as u8);
        writer.f32(self.reduction);
        writer.bool(self.keep_seams);
        Fingerprint::of(writer.as_slice())
    }
}

/// Checks a `detail` multiplier.
///
/// # Errors
///
/// Fails when it is not a number greater than zero.
pub fn validate_detail(detail: f32, field: &'static str) -> Result<(), InvalidValue> {
    require(
        detail.is_finite() && detail > 0.0,
        field,
        "be greater than zero",
    )
}

/// Checks a `lod_count`.
///
/// # Errors
///
/// Fails when it is not between one and the most levels a model has.
pub fn validate_lod_count(count: u32, field: &'static str) -> Result<(), InvalidValue> {
    require(
        (1..=MAX_DETAIL_LEVELS).contains(&count),
        field,
        &format!("be between 1, the full model only, and {MAX_DETAIL_LEVELS}"),
    )
}

impl Record for ModelSettings {
    fn validate(&self) -> Result<(), InvalidValue> {
        validate_detail(self.detail, "detail")?;
        if let Some(count) = self.lod_count {
            validate_lod_count(count, "lod_count")?;
        }
        require(
            (MIN_REDUCTION..=MAX_REDUCTION).contains(&self.reduction),
            "reduction",
            &format!("be between {MIN_REDUCTION} and {MAX_REDUCTION}"),
        )?;
        validate_model_lights(&self.lights)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::ChannelResponse;
    use crate::data::DataError;

    fn refused_field(text: &str) -> Option<&'static str> {
        match parse_record::<ModelSettings>(text) {
            Err(DataError::OutOfRange { field, .. }) => Some(field),
            _ => None,
        }
    }

    #[test]
    fn settings_default_to_blocking_everything() {
        let empty: ModelSettings = parse_record("()").unwrap();
        assert_eq!(empty, ModelSettings::default());
        assert_eq!(empty.collision.movement, ChannelResponse::Block);
        assert_eq!(empty.collision.shots, ChannelResponse::Block);
        let grass: ModelSettings =
            parse_record("(collision: (movement: Ignore, shots: Ignore))").unwrap();
        assert_eq!(grass.collision.movement, ChannelResponse::Ignore);
        assert_eq!(grass.collision.shots, ChannelResponse::Ignore);
        let half: ModelSettings = parse_record("(collision: (shots: Ignore))").unwrap();
        assert_eq!(half.collision.movement, ChannelResponse::Block);
        assert!(parse_record::<ModelSettings>("(collision: (movement: Maybe))").is_err());
        assert!(parse_record::<ModelSettings>("(colision: ())").is_err());
    }

    #[test]
    fn levels_of_detail_default_to_what_the_engine_decides() {
        let empty: ModelSettings = parse_record("()").unwrap();
        assert!((empty.detail - DEFAULT_DETAIL).abs() < f32::EPSILON);
        assert_eq!(empty.lod_count, None);
        assert!((empty.reduction - DEFAULT_REDUCTION).abs() < f32::EPSILON);
        assert!(empty.keep_seams);
        assert!(empty.fade);
        assert_eq!(empty.disappears, Disappearance::Auto);
        let taken_over: ModelSettings = parse_record("(fade: false, disappears: Never)").unwrap();
        assert!(!taken_over.fade);
        assert_eq!(taken_over.disappears, Disappearance::Never);
        let allowed: ModelSettings = parse_record("(disappears: Allowed)").unwrap();
        assert_eq!(allowed.disappears, Disappearance::Allowed);
        assert!(parse_record::<ModelSettings>("(disappears: Sometimes)").is_err());
        let set: ModelSettings =
            parse_record("(detail: 2.0, lod_count: Some(3), reduction: 0.7, keep_seams: false)")
                .unwrap();
        assert!((set.detail - 2.0).abs() < f32::EPSILON);
        assert_eq!(set.lod_count, Some(3));
        assert!((set.reduction - 0.7).abs() < f32::EPSILON);
        assert!(!set.keep_seams);
    }

    #[test]
    fn settings_out_of_range_are_refused_with_the_name_of_the_field() {
        assert_eq!(refused_field("(detail: 0.0)"), Some("detail"));
        assert_eq!(refused_field("(detail: -1.0)"), Some("detail"));
        assert_eq!(refused_field("(detail: inf)"), Some("detail"));
        assert_eq!(refused_field("(lod_count: Some(0))"), Some("lod_count"));
        assert_eq!(refused_field("(lod_count: Some(9))"), Some("lod_count"));
        assert_eq!(refused_field("(reduction: 1.0)"), Some("reduction"));
        assert_eq!(refused_field("(reduction: 0.05)"), Some("reduction"));
        assert_eq!(refused_field("(lod_count: Some(8), reduction: 0.9)"), None);
    }

    #[test]
    fn only_what_import_reads_changes_the_import_fingerprint() {
        let base = ModelSettings::import_fingerprint("()");
        let same = [
            "(detail: 2.0)",
            "(lod_count: Some(1))",
            "(fade: false)",
            "(disappears: Allowed)",
            "(\n    // A comment changes nothing.\n)",
            "(reduction: 0.5, keep_seams: true)",
            "(lights: [(shape: Point, position: (0, 0, 2), lumens: 800.0)])",
            "(lights: [(shape: Spot(inner_angle: 20.0, outer_angle: 40.0), position: (0, 0, 5), \
             lumens: 8000.0, colour: Temperature(3000.0), switch: Some(\"street_lamps\"), \
             glow: Some(\"M_Lantern\"))])",
        ];
        for text in same {
            assert_eq!(ModelSettings::import_fingerprint(text), base, "{text}");
        }
        let changed = [
            "(reduction: 0.7)",
            "(keep_seams: false)",
            "(collision: (shots: Ignore))",
            "(detail: 0.0)",
            "(not a settings file",
        ];
        for text in changed {
            assert_ne!(ModelSettings::import_fingerprint(text), base, "{text}");
        }
        assert_eq!(base, ModelSettings::default().fingerprint_for_import());
        assert_eq!(
            ModelSettings::import_fingerprint("(collision: (movement: Ignore))"),
            ModelSettings::import_fingerprint("(detail: 3.0, collision: (movement: Ignore))")
        );
        assert_ne!(ChannelResponse::Block as u8, ChannelResponse::Ignore as u8);
    }
}
