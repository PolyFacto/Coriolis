//! The file of a material in the content.

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Deserializer};

use crate::content::{
    ContentPath, InvalidContentPath, LocateError, PATH_SEPARATOR, PlacedCollision,
};
use crate::data::{InvalidValue, Record, load_record, require, require_positive};

/// The folder of the content that holds one file per material.
pub const MATERIALS_DIRECTORY: &str = "materials";

/// The extension of the file of a material.
pub const MATERIAL_EXTENSION: &str = "ron";

/// What is set once on a material and shared by every model that wears
/// it: the content of the file named after the material. A material is
/// recognised by its name in Blender.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialSettings {
    /// The name of its surface type, one of the list of surface types.
    pub surface: String,
    /// The thickness, in centimetres, of what the material covers when it
    /// is a sheet: a shell or a plane that stands for something thin, such
    /// as a crate, sheet metal or a pane. Each face a round crosses then
    /// costs that thickness. Left out, the material is solid: the matter
    /// between the face a round enters and the face it leaves is measured
    /// on the model.
    #[serde(default, deserialize_with = "written_bare")]
    pub sheet_thickness_cm: Option<f32>,
}

/// Reads a value that a file either leaves out or writes as it is, without
/// the `Some(...)` the format otherwise asks for.
fn written_bare<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f32>, D::Error> {
    f32::deserialize(deserializer).map(Some)
}

impl Record for MaterialSettings {
    fn validate(&self) -> Result<(), InvalidValue> {
        require(
            !self.surface.trim().is_empty(),
            "surface",
            "name a surface type",
        )?;
        self.sheet_thickness_cm.map_or(Ok(()), |thickness| {
            require_positive(thickness, "sheet_thickness_cm")
        })
    }
}

/// The file of the material named `name`.
///
/// # Errors
///
/// Fails when the name cannot be a file name.
pub fn material_file(name: &str) -> Result<ContentPath, InvalidContentPath> {
    ContentPath::new(&format!(
        "{MATERIALS_DIRECTORY}{PATH_SEPARATOR}{name}.{MATERIAL_EXTENSION}"
    ))
}

/// What the content says of some materials, as read from their files.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MaterialFiles {
    /// Each material, in the order of the names, with what its file sets:
    /// nothing when it has no file, and the reason when its file cannot
    /// be used.
    pub materials: Vec<(String, Result<Option<MaterialSettings>, String>)>,
}

impl MaterialFiles {
    /// Reads the file of each of `materials`, once each.
    #[must_use]
    pub fn read<'a>(content: &Path, materials: impl IntoIterator<Item = &'a str>) -> Self {
        let names: BTreeSet<&str> = materials.into_iter().collect();
        Self {
            materials: names
                .into_iter()
                .map(|name| (name.to_owned(), read_material(content, name)))
                .collect(),
        }
    }

    /// Reads the file of each material the triangles of `placed` wear.
    #[must_use]
    pub fn of_placed(content: &Path, placed: &[PlacedCollision]) -> Self {
        Self::read(
            content,
            placed
                .iter()
                .flat_map(|object| object.collision.mesh().materials())
                .map(|run| run.material.as_str()),
        )
    }
}

/// Reads the file of the material named `name`, or nothing when the
/// content holds no such file.
///
/// # Errors
///
/// Fails with the reason when the file exists and cannot be used.
pub fn read_material(content: &Path, name: &str) -> Result<Option<MaterialSettings>, String> {
    let file = material_file(name).map_err(|error| error.reason.to_owned())?;
    match file.locate(content) {
        Ok(path) => load_record(&path)
            .map(Some)
            .map_err(|error| error.to_string()),
        Err(LocateError::Missing) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{DataError, parse_record};

    #[test]
    fn a_material_is_solid_unless_its_file_declares_a_sheet() {
        let solid: MaterialSettings = parse_record(r#"(surface: "wood")"#).unwrap();
        assert_eq!(solid.sheet_thickness_cm, None);
        // The thickness is written as it is.
        let sheet: MaterialSettings =
            parse_record(r#"(surface: "wood", sheet_thickness_cm: 2.0)"#).unwrap();
        assert_eq!(sheet.sheet_thickness_cm, Some(2.0));
        for thickness in ["0.0", "-1.0", "NaN", "inf"] {
            let refused = parse_record::<MaterialSettings>(&format!(
                r#"(surface: "wood", sheet_thickness_cm: {thickness})"#
            ));
            assert!(
                matches!(
                    refused,
                    Err(DataError::OutOfRange {
                        field: "sheet_thickness_cm",
                        ..
                    })
                ),
                "{thickness}: {refused:?}"
            );
        }
        assert!(parse_record::<MaterialSettings>(r#"(surface: "wood", thickness: 2.0)"#).is_err());
    }
}
