//! The file of a material in the content.

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::content::{
    ContentPath, InvalidContentPath, LocateError, PATH_SEPARATOR, PlacedCollision,
};
use crate::data::{InvalidValue, Record, load_record, require};

/// The folder of the content that holds one file per material.
pub const MATERIALS_DIRECTORY: &str = "materials";

/// The extension of the file of a material.
pub const MATERIAL_EXTENSION: &str = "ron";

/// What is set once on a material and shared by every model that wears
/// it: the content of the file named after the material. A material is
/// recognised by its name in Blender.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialSettings {
    /// The name of its surface type, one of the list of surface types.
    pub surface: String,
}

impl Record for MaterialSettings {
    fn validate(&self) -> Result<(), InvalidValue> {
        require(
            !self.surface.trim().is_empty(),
            "surface",
            "name a surface type",
        )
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
#[derive(Debug, Clone, PartialEq, Eq, Default)]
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
