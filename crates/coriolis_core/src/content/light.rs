//! Lights: point lights and spot lights, in Unreal's physical units, declared
//! in three places as Unreal's lights are.
//!
//! - On a map, as a light actor placed by hand: a file of the map's folder
//!   whose content is `(light: (...))` instead of an object's.
//! - In the settings file of a model, as a list `lights` placed relative to
//!   the model, as a Blueprint holding a mesh and its lights: every copy of
//!   the model brings them.
//! - On one placed copy of a model, as an override of a component of one
//!   instance: the copy switches off or changes a light of its model.
//!
//! Every light is drawn in real time; nothing is baked. An immobile light
//! does not move but may be switched and dimmed; a mobile one is moved by
//! the game. Whether a light is on, and how bright, is decided by the
//! server through switches: every light that names the same switch follows
//! it, as the bulbs on one wall switch.

use std::f32::consts::TAU;

use serde::{Deserialize, Serialize};

use crate::colour::{COOLEST_TEMPERATURE, HOTTEST_TEMPERATURE, colour_of_temperature};
use crate::content::ModelSettings;
use crate::content::placed::{PlacedObject, Triplet, blender_rotation, is_finite};
use crate::data::{InvalidValue, Record, require};
use crate::math::{Mat4, Vec3};

/// Brightest a light may be declared, in lumens: a stadium floodlight
/// gives about 200,000, a house bulb about 800.
pub const MAX_LUMENS: f32 = 1_000_000.0;

/// How far a light reaches when it does not say, in metres: Unreal's
/// default Attenuation Radius.
pub const DEFAULT_ATTENUATION_RADIUS: f32 = 10.0;

/// Farthest a light may reach, in metres: every light is drawn in real
/// time, and one that reaches farther costs everywhere it reaches.
pub const MAX_ATTENUATION_RADIUS: f32 = 200.0;

/// Widest half angle of the cone of a spot light, in degrees: Unreal's
/// limit on its Outer Cone Angle.
pub const MAX_CONE_ANGLE: f32 = 80.0;

/// Longest name of a switch, in bytes.
pub const MAX_SWITCH_NAME_LENGTH: usize = 32;

/// The colour of a light that does not say: white.
pub const WHITE: LightColour = LightColour::Rgb(1.0, 1.0, 1.0);

/// The solid angle of the whole sphere, in steradians, over which a point
/// light spreads its lumens.
const SPHERE_STERADIANS: f32 = 2.0 * TAU;

/// The names of the fields of a light, as one kind of file writes them.
struct LightFields {
    name: &'static str,
    inner_angle: &'static str,
    outer_angle: &'static str,
    position: &'static str,
    rotation: &'static str,
    lumens: &'static str,
    colour: &'static str,
    attenuation_radius: &'static str,
    switch: &'static str,
    glow: &'static str,
}

/// The names of the fields of a light under `$prefix`.
macro_rules! light_fields {
    ($prefix:literal) => {
        LightFields {
            name: concat!($prefix, "name"),
            inner_angle: concat!($prefix, "shape.inner_angle"),
            outer_angle: concat!($prefix, "shape.outer_angle"),
            position: concat!($prefix, "position"),
            rotation: concat!($prefix, "rotation"),
            lumens: concat!($prefix, "lumens"),
            colour: concat!($prefix, "colour"),
            attenuation_radius: concat!($prefix, "attenuation_radius"),
            switch: concat!($prefix, "switch"),
            glow: concat!($prefix, "glow"),
        }
    };
}

/// The fields of the light of a map's file, under `light`.
const MAP_LIGHT_FIELDS: LightFields = light_fields!("light.");

/// The fields of the lights of a model's settings, under `lights`.
const MODEL_LIGHT_FIELDS: LightFields = light_fields!("lights.");

/// The fields of the overrides of a placed object, under `lights`.
mod override_fields {
    pub(super) const LIGHT: &str = "lights.light";
    pub(super) const LUMENS: &str = "lights.lumens";
    pub(super) const COLOUR: &str = "lights.colour";
    pub(super) const ATTENUATION_RADIUS: &str = "lights.attenuation_radius";
    pub(super) const INNER_ANGLE: &str = "lights.inner_angle";
    pub(super) const OUTER_ANGLE: &str = "lights.outer_angle";
    pub(super) const SWITCH: &str = "lights.switch";
}

fn default_attenuation_radius() -> f32 {
    DEFAULT_ATTENUATION_RADIUS
}

fn default_colour() -> LightColour {
    WHITE
}

fn yes() -> bool {
    true
}

/// How a light spreads its light, as Unreal's kinds of light.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub enum LightShape {
    /// A bulb: it shines all around, as Unreal's Point Light.
    Point,
    /// A lamp pointed somewhere, as Unreal's Spot Light: it shines down the
    /// -Z axis of its own space, as a Blender spot light, within a cone.
    Spot {
        /// Half angle of the cone in full light, in degrees, from 0 to
        /// `outer_angle`: Unreal's Inner Cone Angle.
        inner_angle: f32,
        /// Half angle of the cone past which there is no light, in
        /// degrees, above 0 and at most [`MAX_CONE_ANGLE`]: Unreal's Outer
        /// Cone Angle. Between the two the light fades.
        outer_angle: f32,
    },
}

impl LightShape {
    /// The luminous intensity, in candela, of a light of this shape that
    /// gives `lumens`, as Unreal turns one into the other: a point light
    /// spreads them over the whole sphere, a spot light over its outer
    /// cone, so that a narrower spot is brighter for the same lumens.
    #[must_use]
    pub fn candela(self, lumens: f32) -> f32 {
        match self {
            Self::Point => lumens / SPHERE_STERADIANS,
            Self::Spot { outer_angle, .. } => {
                lumens / (TAU * (1.0 - outer_angle.to_radians().cos()))
            }
        }
    }
}

/// The colour of a light.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub enum LightColour {
    /// Red, green and blue in linear light, each from 0 to 1.
    Rgb(f32, f32, f32),
    /// The temperature of a black body, in kelvins, from
    /// [`COOLEST_TEMPERATURE`] to [`HOTTEST_TEMPERATURE`], as Unreal's
    /// Temperature: 1900 a candle, 2700 a house bulb, 4000 a neon tube,
    /// 6500 white.
    Temperature(f32),
}

impl LightColour {
    /// The colour in linear sRGB. A temperature gives a colour of
    /// luminance 1: the lumens alone set how bright the light is.
    #[must_use]
    pub fn linear(self) -> Vec3 {
        match self {
            Self::Rgb(red, green, blue) => Vec3::new(red, green, blue),
            Self::Temperature(kelvins) => colour_of_temperature(kelvins),
        }
    }

    /// Checks the colour, naming it `field` when it is refused.
    fn validate(self, field: &'static str) -> Result<(), InvalidValue> {
        match self {
            Self::Rgb(red, green, blue) => require(
                [red, green, blue]
                    .iter()
                    .all(|value| (0.0..=1.0).contains(value)),
                field,
                "be three numbers from 0 to 1",
            ),
            Self::Temperature(kelvins) => require(
                (COOLEST_TEMPERATURE..=HOTTEST_TEMPERATURE).contains(&kelvins),
                field,
                &format!(
                    "be a temperature from {COOLEST_TEMPERATURE} to {HOTTEST_TEMPERATURE} kelvins"
                ),
            ),
        }
    }
}

/// Whether a light may move, as Unreal's Mobility, without its Static:
/// nothing is baked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub enum Mobility {
    /// It stays where it is declared, but may be switched and dimmed: the
    /// shadow the scenery casts from it is kept from one frame to the next.
    #[default]
    Immobile,
    /// The game moves it: its shadow is drawn again every frame.
    Mobile,
}

/// One light, as a file declares it. Its values are Unreal's, in physical
/// units.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LightSettings {
    /// The name a placed copy overrides it by, unique among the lights of
    /// a model. None when left out.
    #[serde(default)]
    pub name: Option<String>,
    /// A point light or a spot light, with its cone.
    pub shape: LightShape,
    /// Where it is, in metres: from the model's origin for a light of a
    /// model, from the world's origin for a light of a map.
    pub position: Triplet,
    /// How it is turned around X, then Y, then Z, in degrees: Blender's
    /// "XYZ Euler" mode, as placed objects. A spot light points down its
    /// own -Z axis: not turned, it points straight down. Not turned when
    /// left out.
    #[serde(default)]
    pub rotation: Triplet,
    /// How much light it gives, in lumens, from 0 to [`MAX_LUMENS`]: a
    /// house bulb about 800, a street lamp about 10,000.
    pub lumens: f32,
    /// Its colour, white when left out.
    #[serde(default = "default_colour")]
    pub colour: LightColour,
    /// How far it reaches, in metres, above 0 and at most
    /// [`MAX_ATTENUATION_RADIUS`]: Unreal's Attenuation Radius, past which
    /// it lights nothing. [`DEFAULT_ATTENUATION_RADIUS`] when left out.
    #[serde(default = "default_attenuation_radius")]
    pub attenuation_radius: f32,
    /// Whether it casts shadows, within the reserves of shadows of the
    /// server's lighting values. Yes when left out.
    #[serde(default = "yes")]
    pub casts_shadow: bool,
    /// Whether the game may move it. Immobile when left out.
    #[serde(default)]
    pub mobility: Mobility,
    /// Whether it always keeps its shadow within the reserve of priority
    /// lights, whatever other lights are nearer: for a light whose shadow
    /// is information to the players. No when left out.
    #[serde(default)]
    pub priority: bool,
    /// The switch it follows, from 1 to [`MAX_SWITCH_NAME_LENGTH`] bytes:
    /// every light that names the same switch is switched and dimmed with
    /// it, by the server. A light without one stays as declared.
    #[serde(default)]
    pub switch: Option<String>,
    /// For a light of a model, the material of the model that glows with
    /// it: on one copy, its emissive follows whether the light is on and
    /// how bright. A light of a map has no model and none.
    #[serde(default)]
    pub glow: Option<String>,
    /// Whether it is on as declared, before any switch says otherwise. Yes
    /// when left out.
    #[serde(default = "yes")]
    pub on: bool,
}

/// Checks a number of lumens, naming it `field` when it is refused.
fn validate_lumens(lumens: f32, field: &'static str) -> Result<(), InvalidValue> {
    require(
        (0.0..=MAX_LUMENS).contains(&lumens),
        field,
        &format!("be from 0 to {MAX_LUMENS} lumens"),
    )
}

/// Checks an attenuation radius, naming it `field` when it is refused.
fn validate_attenuation_radius(radius: f32, field: &'static str) -> Result<(), InvalidValue> {
    require(
        radius > 0.0 && radius <= MAX_ATTENUATION_RADIUS,
        field,
        &format!("be above 0 and at most {MAX_ATTENUATION_RADIUS} metres"),
    )
}

/// Checks the half angles of the cone of a spot light, naming each by its
/// field when it is refused.
fn validate_cone(
    (inner_angle, outer_angle): (f32, f32),
    (inner_field, outer_field): (&'static str, &'static str),
) -> Result<(), InvalidValue> {
    require(
        outer_angle > 0.0 && outer_angle <= MAX_CONE_ANGLE,
        outer_field,
        &format!("be above 0 and at most {MAX_CONE_ANGLE} degrees"),
    )?;
    require(
        (0.0..=outer_angle).contains(&inner_angle),
        inner_field,
        "be from 0 to the outer angle, in degrees",
    )
}

/// Checks the name of a switch, naming it `field` when it is refused.
///
/// # Errors
///
/// Fails when the name is empty or longer than [`MAX_SWITCH_NAME_LENGTH`]
/// bytes.
pub fn validate_switch_name(name: &str, field: &'static str) -> Result<(), InvalidValue> {
    require(
        (1..=MAX_SWITCH_NAME_LENGTH).contains(&name.len()),
        field,
        &format!("be a name of 1 to {MAX_SWITCH_NAME_LENGTH} bytes"),
    )
}

/// Checks that a name is not empty, naming it `field` when it is.
fn validate_name(name: &str, field: &'static str) -> Result<(), InvalidValue> {
    require(
        !name.trim().is_empty(),
        field,
        "be a name, not an empty text",
    )
}

impl LightSettings {
    /// Checks every value, naming each by its field among `fields`.
    fn validate_as(&self, fields: &LightFields) -> Result<(), InvalidValue> {
        if let Some(name) = &self.name {
            validate_name(name, fields.name)?;
        }
        if let LightShape::Spot {
            inner_angle,
            outer_angle,
        } = self.shape
        {
            validate_cone(
                (inner_angle, outer_angle),
                (fields.inner_angle, fields.outer_angle),
            )?;
        }
        require(
            is_finite(self.position),
            fields.position,
            "be three numbers",
        )?;
        require(
            is_finite(self.rotation),
            fields.rotation,
            "be three numbers",
        )?;
        validate_lumens(self.lumens, fields.lumens)?;
        self.colour.validate(fields.colour)?;
        validate_attenuation_radius(self.attenuation_radius, fields.attenuation_radius)?;
        if let Some(switch) = &self.switch {
            validate_switch_name(switch, fields.switch)?;
        }
        if let Some(glow) = &self.glow {
            validate_name(glow, fields.glow)?;
        }
        Ok(())
    }

    /// Takes the light's own space, in which a spot points down -Z, to that
    /// of what it is declared in: the model, or the world for a light of a
    /// map.
    #[must_use]
    pub fn parent_from_light(&self) -> Mat4 {
        Mat4::from_rotation_translation(blender_rotation(self.rotation), Vec3::from(self.position))
    }

    /// The light placed in the world by `world_from_parent`, which takes
    /// what it is declared in to the world. The scale of a placed object
    /// moves its lights but changes neither their lumens nor how far they
    /// reach.
    #[must_use]
    pub fn placed(&self, world_from_parent: Mat4) -> PlacedLight {
        let world_from_light = world_from_parent * self.parent_from_light();
        PlacedLight {
            position: world_from_light.transform_point3(Vec3::ZERO),
            direction: world_from_light
                .transform_vector3(Vec3::NEG_Z)
                .normalize_or(Vec3::NEG_Z),
            settings: self.clone(),
        }
    }
}

/// A light where it shines in the world, with its values.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedLight {
    /// The light as declared, with what a placed copy overrode of it.
    pub settings: LightSettings,
    /// Where it is in the world, in metres.
    pub position: Vec3,
    /// The unit direction a spot light points in, in the world: the -Z
    /// axis of the light. A point light shines all around whatever it is.
    pub direction: Vec3,
}

impl PlacedLight {
    /// Its luminous intensity as declared, in candela: see
    /// [`LightShape::candela`]. A switch multiplies it.
    #[must_use]
    pub fn candela(&self) -> f32 {
        self.settings.shape.candela(self.settings.lumens)
    }

    /// Its colour in linear sRGB.
    #[must_use]
    pub fn linear_colour(&self) -> Vec3 {
        self.settings.colour.linear()
    }
}

/// The content of the file of a light placed on a map: `(light: (...))`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MapLightFile {
    /// The light, placed from the world's origin.
    pub(crate) light: LightSettings,
}

impl Record for MapLightFile {
    fn validate(&self) -> Result<(), InvalidValue> {
        self.light.validate_as(&MAP_LIGHT_FIELDS)?;
        require(
            self.light.glow.is_none(),
            MAP_LIGHT_FIELDS.glow,
            "be left out: a light of a map has no model with a material to glow",
        )
    }
}

/// Checks the lights of a model's settings, naming each refused value with
/// the place of its light in the list: `lights[2].lumens`.
pub(crate) fn validate_model_lights(lights: &[LightSettings]) -> Result<(), InvalidValue> {
    for (index, light) in lights.iter().enumerate() {
        light
            .validate_as(&MODEL_LIGHT_FIELDS)
            .map_err(|invalid| invalid.in_element(index))?;
        let is_taken = light.name.as_ref().is_some_and(|name| {
            lights[..index]
                .iter()
                .any(|other| other.name.as_ref() == Some(name))
        });
        require(
            !is_taken,
            MODEL_LIGHT_FIELDS.name,
            "be a name no other light of the model has",
        )
        .map_err(|invalid| invalid.in_element(index))?;
    }
    Ok(())
}

/// Which light of its model an override changes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub enum LightTarget {
    /// The light of that name.
    Name(String),
    /// The light at that place in the list of the model's settings, from 0.
    Index(usize),
}

/// What one placed copy changes of one light of its model, for that copy
/// only, as an override of a component of one instance in Unreal. Every
/// value left out stays as the model declares it.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LightOverride {
    /// The light it changes.
    pub light: LightTarget,
    /// Whether it is on as declared, before any switch.
    #[serde(default)]
    pub on: Option<bool>,
    /// How much light it gives, in lumens.
    #[serde(default)]
    pub lumens: Option<f32>,
    /// Its colour.
    #[serde(default)]
    pub colour: Option<LightColour>,
    /// How far it reaches, in metres.
    #[serde(default)]
    pub attenuation_radius: Option<f32>,
    /// The half angle of the cone in full light of a spot light, in
    /// degrees.
    #[serde(default)]
    pub inner_angle: Option<f32>,
    /// The half angle of the cone past which a spot light gives no light,
    /// in degrees.
    #[serde(default)]
    pub outer_angle: Option<f32>,
    /// Whether it casts shadows.
    #[serde(default)]
    pub casts_shadow: Option<bool>,
    /// Whether the game may move it.
    #[serde(default)]
    pub mobility: Option<Mobility>,
    /// Whether it always keeps its shadow.
    #[serde(default)]
    pub priority: Option<bool>,
    /// The switch it follows instead of the model's.
    #[serde(default)]
    pub switch: Option<String>,
}

impl LightOverride {
    /// Checks the values that can be checked without the model.
    pub(crate) fn validate(&self) -> Result<(), InvalidValue> {
        if let LightTarget::Name(name) = &self.light {
            validate_name(name, override_fields::LIGHT)?;
        }
        if let Some(lumens) = self.lumens {
            validate_lumens(lumens, override_fields::LUMENS)?;
        }
        if let Some(colour) = self.colour {
            colour.validate(override_fields::COLOUR)?;
        }
        if let Some(radius) = self.attenuation_radius {
            validate_attenuation_radius(radius, override_fields::ATTENUATION_RADIUS)?;
        }
        for (angle, field) in [
            (self.inner_angle, override_fields::INNER_ANGLE),
            (self.outer_angle, override_fields::OUTER_ANGLE),
        ] {
            if let Some(angle) = angle {
                require(
                    (0.0..=MAX_CONE_ANGLE).contains(&angle),
                    field,
                    &format!("be from 0 to {MAX_CONE_ANGLE} degrees"),
                )?;
            }
        }
        if let Some(switch) = &self.switch {
            validate_switch_name(switch, override_fields::SWITCH)?;
        }
        Ok(())
    }

    /// The place, in `lights`, of the light this override changes.
    fn target(&self, lights: &[LightSettings]) -> Result<usize, InvalidValue> {
        match &self.light {
            LightTarget::Name(name) => lights
                .iter()
                .position(|light| light.name.as_ref() == Some(name))
                .ok_or_else(|| {
                    let names: Vec<&str> = lights
                        .iter()
                        .filter_map(|light| light.name.as_deref())
                        .collect();
                    InvalidValue::new(
                        override_fields::LIGHT,
                        format!(
                            "name a light of the model, which names {}",
                            if names.is_empty() {
                                "none".to_owned()
                            } else {
                                names.join(", ")
                            }
                        ),
                    )
                }),
            LightTarget::Index(index) => {
                require(
                    *index < lights.len(),
                    override_fields::LIGHT,
                    &format!(
                        "be the place of a light of the model, which has {}",
                        lights.len()
                    ),
                )?;
                Ok(*index)
            }
        }
    }

    /// Changes `light` as this override says.
    fn apply(&self, light: &mut LightSettings) -> Result<(), InvalidValue> {
        if let Some(on) = self.on {
            light.on = on;
        }
        if let Some(lumens) = self.lumens {
            light.lumens = lumens;
        }
        if let Some(colour) = self.colour {
            light.colour = colour;
        }
        if let Some(radius) = self.attenuation_radius {
            light.attenuation_radius = radius;
        }
        if let Some(casts_shadow) = self.casts_shadow {
            light.casts_shadow = casts_shadow;
        }
        if let Some(mobility) = self.mobility {
            light.mobility = mobility;
        }
        if let Some(priority) = self.priority {
            light.priority = priority;
        }
        if let Some(switch) = &self.switch {
            light.switch = Some(switch.clone());
        }
        let cone = (self.inner_angle, self.outer_angle);
        match (&mut light.shape, cone) {
            (_, (None, None)) => Ok(()),
            (
                LightShape::Spot {
                    inner_angle,
                    outer_angle,
                },
                (inner, outer),
            ) => {
                *inner_angle = inner.unwrap_or(*inner_angle);
                *outer_angle = outer.unwrap_or(*outer_angle);
                validate_cone(
                    (*inner_angle, *outer_angle),
                    (override_fields::INNER_ANGLE, override_fields::OUTER_ANGLE),
                )
            }
            (LightShape::Point, (inner, _)) => Err(InvalidValue::new(
                if inner.is_some() {
                    override_fields::INNER_ANGLE
                } else {
                    override_fields::OUTER_ANGLE
                },
                "be left out: the light is a point light, which has no cone",
            )),
        }
    }
}

/// Checks the overrides of a placed object that can be checked without its
/// model, naming each refused value with the place of its override.
pub(crate) fn validate_overrides(overrides: &[LightOverride]) -> Result<(), InvalidValue> {
    for (index, light) in overrides.iter().enumerate() {
        light
            .validate()
            .map_err(|invalid| invalid.in_element(index))?;
    }
    Ok(())
}

impl PlacedObject {
    /// The lights this copy brings into the world: those of its model's
    /// `settings`, as this copy overrides them, placed with it.
    ///
    /// # Errors
    ///
    /// Fails, naming the field and the place of the override, when an
    /// override names no light of the model, names one another override
    /// already changes, or gives a light a value it cannot take: cone
    /// angles to a point light, an inner angle wider than the outer one.
    pub fn placed_lights(
        &self,
        settings: &ModelSettings,
    ) -> Result<Vec<PlacedLight>, InvalidValue> {
        let mut lights = settings.lights.clone();
        let mut changed = vec![false; lights.len()];
        for (index, light_override) in self.lights.iter().enumerate() {
            let in_place = |invalid: InvalidValue| invalid.in_element(index);
            let target = light_override.target(&lights).map_err(in_place)?;
            let was_changed = changed.get(target).copied().unwrap_or_default();
            require(
                !was_changed,
                override_fields::LIGHT,
                "name a light no other override of this object changes",
            )
            .map_err(in_place)?;
            if let (Some(light), Some(flag)) = (lights.get_mut(target), changed.get_mut(target)) {
                light_override.apply(light).map_err(in_place)?;
                *flag = true;
            }
        }
        let world_from_local = self.world_from_local();
        Ok(lights
            .iter()
            .map(|light| light.placed(world_from_local))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::PI;

    use crate::colour::LUMINANCE_WEIGHTS;
    use crate::data::{DataError, parse_record};

    use super::*;

    /// Slack on positions and directions, for the rounding of 32-bit floats.
    const TOLERANCE: f32 = 1e-5;

    /// The field and the place in its list of the value a text is refused
    /// for.
    fn refused<T: Record>(text: &str) -> Option<(&'static str, Option<usize>)> {
        match parse_record::<T>(text) {
            Err(DataError::OutOfRange { field, element, .. }) => Some((field, element)),
            _ => None,
        }
    }

    /// Settings whose lights are `lights`.
    fn with_lights(lights: &str) -> String {
        format!("(lights: [{lights}])")
    }

    const BULB: &str = "(name: Some(\"bulb\"), shape: Point, position: (0, 0, 2), lumens: 800.0)";

    const SPOT: &str = "(name: Some(\"spot\"), shape: Spot(inner_angle: 20.0, outer_angle: 40.0), \
        position: (1, 0, 2), rotation: (90, 0, 0), lumens: 2000.0, colour: Temperature(3000.0), \
        attenuation_radius: 25.0, casts_shadow: false, mobility: Mobile, priority: true, \
        switch: Some(\"street_lamps\"), glow: Some(\"M_Lantern\"), on: false)";

    #[test]
    fn a_light_is_read_with_its_defaults() {
        let settings: ModelSettings =
            parse_record(&with_lights(&format!("{BULB}, {SPOT}"))).unwrap();
        let bulb = &settings.lights[0];
        assert_eq!(bulb.name.as_deref(), Some("bulb"));
        assert_eq!(bulb.shape, LightShape::Point);
        assert_eq!(bulb.rotation, (0.0, 0.0, 0.0));
        assert_eq!(bulb.colour, WHITE);
        assert!((bulb.attenuation_radius - DEFAULT_ATTENUATION_RADIUS).abs() < f32::EPSILON);
        assert!(bulb.casts_shadow && bulb.on && !bulb.priority);
        assert_eq!(bulb.mobility, Mobility::Immobile);
        assert_eq!((&bulb.switch, &bulb.glow), (&None, &None));
        let spot = &settings.lights[1];
        assert_eq!(spot.colour, LightColour::Temperature(3000.0));
        assert!(!spot.casts_shadow && !spot.on && spot.priority);
        assert_eq!(spot.mobility, Mobility::Mobile);
        assert_eq!(spot.switch.as_deref(), Some("street_lamps"));
        assert_eq!(spot.glow.as_deref(), Some("M_Lantern"));
        assert!(
            parse_record::<ModelSettings>(&with_lights("(shape: Point, lumens: 1.0)")).is_err()
        );
        assert!(
            parse_record::<ModelSettings>(&with_lights(
                "(shape: Point, position: (0, 0, 0), lumens: 1.0, mobility: Static)"
            ))
            .is_err()
        );
    }

    #[test]
    fn a_light_out_of_range_is_refused_with_its_field_and_its_place() {
        let light = |rest: &str| format!("(shape: Point, position: (0, 0, 0), {rest})");
        let spot = |inner: f32, outer: f32| {
            format!(
                "(shape: Spot(inner_angle: {inner:?}, outer_angle: {outer:?}), position: (0, 0, 0), lumens: 1.0)"
            )
        };
        let cases = [
            (light("lumens: -1.0"), "lights.lumens"),
            (light("lumens: 2000000.0"), "lights.lumens"),
            (light("lumens: NaN"), "lights.lumens"),
            (spot(10.0, 85.0), "lights.shape.outer_angle"),
            (spot(0.0, 0.0), "lights.shape.outer_angle"),
            (spot(30.0, 20.0), "lights.shape.inner_angle"),
            (spot(-1.0, 20.0), "lights.shape.inner_angle"),
            (
                light("lumens: 1.0, attenuation_radius: 0.0"),
                "lights.attenuation_radius",
            ),
            (
                light("lumens: 1.0, attenuation_radius: 500.0"),
                "lights.attenuation_radius",
            ),
            (
                light("lumens: 1.0, colour: Temperature(1000.0)"),
                "lights.colour",
            ),
            (
                light("lumens: 1.0, colour: Rgb(1.0, 1.5, 0.0)"),
                "lights.colour",
            ),
            (light("lumens: 1.0, switch: Some(\"\")"), "lights.switch"),
            (
                light(&format!(
                    "lumens: 1.0, switch: Some(\"{}\")",
                    "s".repeat(33)
                )),
                "lights.switch",
            ),
            (light("lumens: 1.0, glow: Some(\"\")"), "lights.glow"),
            (light("lumens: 1.0, name: Some(\" \")"), "lights.name"),
            (
                "(shape: Point, position: (0, inf, 0), lumens: 1.0)".to_owned(),
                "lights.position",
            ),
        ];
        for (wrong, field) in cases {
            // Second in the list, after a light that is right.
            let text = with_lights(&format!("{BULB}, {wrong}"));
            assert_eq!(
                refused::<ModelSettings>(&text),
                Some((field, Some(1))),
                "{wrong}"
            );
        }
        let longest = light(&format!(
            "lumens: 1.0, switch: Some(\"{}\")",
            "s".repeat(32)
        ));
        assert!(parse_record::<ModelSettings>(&with_lights(&longest)).is_ok());
        let twice = with_lights(&format!("{BULB}, {SPOT}, {BULB}"));
        assert_eq!(
            refused::<ModelSettings>(&twice),
            Some(("lights.name", Some(2)))
        );
    }

    #[test]
    fn the_refusal_of_a_light_says_its_place_and_its_line() {
        let text = format!(
            "(\n    lights: [\n        {BULB},\n        (shape: Point, position: (0, 0, 0),\n            lumens: -5.0),\n    ],\n)"
        );
        let error = parse_record::<ModelSettings>(&text).unwrap_err();
        assert_eq!(
            error.to_string(),
            "line 5: lights[1].lumens must be from 0 to 1000000 lumens"
        );
    }

    #[test]
    fn a_light_of_a_map_names_its_fields_under_light_and_has_no_glow() {
        assert_eq!(
            refused::<MapLightFile>("(light: (shape: Point, position: (0, 0, 0), lumens: -1.0))"),
            Some(("light.lumens", None))
        );
        assert_eq!(
            refused::<MapLightFile>(
                "(light: (shape: Spot(inner_angle: 1.0, outer_angle: 90.0), position: (0, 0, 0), lumens: 1.0))"
            ),
            Some(("light.shape.outer_angle", None))
        );
        assert_eq!(
            refused::<MapLightFile>(
                "(light: (shape: Point, position: (0, 0, 0), lumens: 1.0, glow: Some(\"M_Bulb\")))"
            ),
            Some(("light.glow", None))
        );
    }

    /// A copy of a model with the bulb and the spot, at `placement`, with
    /// `overrides`.
    fn copy(placement: &str, overrides: &str) -> PlacedObject {
        parse_record(&format!(
            "(model: \"samples/lamp\", {placement}, lights: [{overrides}])"
        ))
        .unwrap()
    }

    fn lamp() -> ModelSettings {
        parse_record(&with_lights(&format!("{BULB}, {SPOT}"))).unwrap()
    }

    #[test]
    fn a_copy_places_the_lights_of_its_model_turned_and_scaled_with_it() {
        let object = copy(
            "position: (10, 0, 0), rotation: (0, 0, 90), scale: (2, 2, 2)",
            "",
        );
        let lights = object.placed_lights(&lamp()).unwrap();
        assert_eq!(lights.len(), 2);
        // The spot, at (1, 0, 2) from the origin, twice as far and turned a
        // quarter around Z.
        let spot = &lights[1];
        assert!(
            spot.position
                .abs_diff_eq(Vec3::new(10.0, 2.0, 4.0), TOLERANCE),
            "{}",
            spot.position
        );
        // Turned a quarter around X, it points along +Y of the model, which
        // the copy turns to -X.
        assert!(
            spot.direction.abs_diff_eq(Vec3::NEG_X, TOLERANCE),
            "{}",
            spot.direction
        );
        // Scale changes neither how much light nor how far.
        assert!((spot.settings.lumens - 2000.0).abs() < f32::EPSILON);
        assert!((spot.settings.attenuation_radius - 25.0).abs() < f32::EPSILON);
        // A light not turned points straight down.
        assert!(lights[0].direction.abs_diff_eq(Vec3::NEG_Z, TOLERANCE));
        assert!(
            lights[0]
                .position
                .abs_diff_eq(Vec3::new(10.0, 0.0, 4.0), TOLERANCE)
        );
        // A stretched copy still points its spot along a unit direction.
        let stretched = copy("position: (0, 0, 0), scale: (1, 3, 1)", "");
        let direction = stretched.placed_lights(&lamp()).unwrap()[1].direction;
        assert!((direction.length() - 1.0).abs() < TOLERANCE);
        // A light of a map is placed from the world's origin.
        let alone = lamp().lights[1].placed(Mat4::IDENTITY);
        assert!(
            alone
                .position
                .abs_diff_eq(Vec3::new(1.0, 0.0, 2.0), TOLERANCE)
        );
        assert!(alone.direction.abs_diff_eq(Vec3::Y, TOLERANCE));
    }

    #[test]
    fn a_copy_overrides_only_what_it_names_of_the_light_it_names() {
        let object = copy(
            "position: (0, 0, 0)",
            "(light: Name(\"bulb\"), on: Some(false)), \
             (light: Index(1), lumens: Some(500.0), outer_angle: Some(60.0), switch: Some(\"porch\"))",
        );
        let lights = object.placed_lights(&lamp()).unwrap();
        assert!(!lights[0].settings.on);
        assert!((lights[0].settings.lumens - 800.0).abs() < f32::EPSILON);
        let spot = &lights[1].settings;
        assert!((spot.lumens - 500.0).abs() < f32::EPSILON);
        assert_eq!(
            spot.shape,
            LightShape::Spot {
                inner_angle: 20.0,
                outer_angle: 60.0
            }
        );
        assert_eq!(spot.switch.as_deref(), Some("porch"));
        assert_eq!(spot.colour, LightColour::Temperature(3000.0));
        // The model itself is left as it was.
        let untouched = copy("position: (0, 0, 0)", "")
            .placed_lights(&lamp())
            .unwrap();
        assert!(untouched[0].settings.on);
    }

    #[test]
    fn an_override_that_cannot_apply_is_refused_with_its_field_and_its_place() {
        let refusal = |overrides: &str| {
            copy("position: (0, 0, 0)", overrides)
                .placed_lights(&lamp())
                .map_err(|invalid| (invalid.field, invalid.element))
                .err()
        };
        let first_right = "(light: Index(0), on: Some(true)), ";
        for (wrong, field) in [
            ("(light: Name(\"lantern\"))", "lights.light"),
            ("(light: Index(2))", "lights.light"),
            (
                "(light: Name(\"bulb\"), outer_angle: Some(30.0))",
                "lights.outer_angle",
            ),
            (
                "(light: Name(\"bulb\"), inner_angle: Some(30.0))",
                "lights.inner_angle",
            ),
            (
                "(light: Name(\"spot\"), inner_angle: Some(50.0))",
                "lights.inner_angle",
            ),
            (
                "(light: Name(\"spot\"), outer_angle: Some(10.0))",
                "lights.inner_angle",
            ),
        ] {
            assert_eq!(refusal(wrong), Some((field, Some(0))), "{wrong}");
        }
        // Two overrides of one light.
        assert_eq!(
            refusal(&format!(
                "{first_right}(light: Name(\"bulb\"), lumens: Some(5.0))"
            )),
            Some(("lights.light", Some(1)))
        );
        let unknown = copy("position: (0, 0, 0)", "(light: Name(\"lantern\"))")
            .placed_lights(&lamp())
            .unwrap_err();
        assert!(
            unknown.requirement.contains("bulb, spot"),
            "{}",
            unknown.requirement
        );
        // What can be checked without the model is refused on reading.
        for (wrong, field) in [
            ("(light: Index(0), lumens: Some(-1.0))", "lights.lumens"),
            (
                "(light: Index(0), outer_angle: Some(81.0))",
                "lights.outer_angle",
            ),
            ("(light: Index(0), switch: Some(\"\"))", "lights.switch"),
            (
                "(light: Index(0), colour: Some(Temperature(30000.0)))",
                "lights.colour",
            ),
            ("(light: Name(\"\"))", "lights.light"),
        ] {
            let text = format!(
                "(model: \"samples/lamp\", position: (0, 0, 0), lights: [{first_right}{wrong}])"
            );
            assert_eq!(
                refused::<PlacedObject>(&text),
                Some((field, Some(1))),
                "{wrong}"
            );
        }
    }

    #[test]
    fn a_narrower_spot_gives_more_candela_for_the_same_lumens() {
        let point = LightShape::Point.candela(800.0);
        assert!((point - 800.0 / (4.0 * PI)).abs() < 1e-3, "{point}");
        let spot = |outer_angle: f32| {
            LightShape::Spot {
                inner_angle: 0.0,
                outer_angle,
            }
            .candela(800.0)
        };
        let expected = 800.0 / (2.0 * PI * (1.0 - 40.0_f32.to_radians().cos()));
        assert!((spot(40.0) - expected).abs() < 1e-2, "{}", spot(40.0));
        assert!(spot(20.0) > spot(40.0) && spot(40.0) > spot(80.0));
        assert!(spot(80.0) > point);
        let placed = lamp().lights[1].placed(Mat4::IDENTITY);
        assert!(
            (placed.candela()
                - LightShape::Spot {
                    inner_angle: 20.0,
                    outer_angle: 40.0
                }
                .candela(2000.0))
            .abs()
                < 1e-3
        );
    }

    #[test]
    fn a_temperature_gives_a_colour_of_luminance_one() {
        let white = LightColour::Temperature(6500.0).linear();
        assert!(white.max_element() - white.min_element() < 0.1, "{white}");
        let warm = LightColour::Temperature(2000.0).linear();
        assert!(warm.x > warm.y && warm.y > warm.z, "{warm}");
        for kelvins in [2000.0, 3000.0, 6500.0] {
            let colour = LightColour::Temperature(kelvins).linear();
            assert!(
                (colour.dot(LUMINANCE_WEIGHTS) - 1.0).abs() < 1e-4,
                "{kelvins}"
            );
        }
        assert_eq!(
            LightColour::Rgb(1.0, 0.5, 0.25).linear(),
            Vec3::new(1.0, 0.5, 0.25)
        );
        assert_eq!(
            lamp().lights[1].placed(Mat4::IDENTITY).linear_colour(),
            colour_of_temperature(3000.0)
        );
    }
}
