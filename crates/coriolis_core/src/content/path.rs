//! Paths in the content folder.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

/// What separates the folders of a path in the content, on every platform.
pub const PATH_SEPARATOR: char = '/';

/// What separates a file name from its extension.
const EXTENSION_SEPARATOR: char = '.';

/// Characters a file or folder name cannot hold on Windows.
const FORBIDDEN_CHARACTERS: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// Names Windows keeps for devices, whatever their extension.
const RESERVED_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Reason a text is not a path in the content.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("\"{path}\" is not a path in the content: {reason}")]
pub struct InvalidContentPath {
    /// The text.
    pub path: String,
    /// What is wrong with it.
    pub reason: &'static str,
}

/// Says why `name` cannot be the name of a file or a folder on both
/// Windows and Linux, if it cannot.
#[must_use]
pub fn file_name_problem(name: &str) -> Option<&'static str> {
    let stem = name.split(EXTENSION_SEPARATOR).next().unwrap_or(name);
    if name.is_empty() {
        Some("a name is empty")
    } else if name == "." || name == ".." {
        Some("it leaves its folder")
    } else if name.contains(FORBIDDEN_CHARACTERS) || name.contains(char::is_control) {
        Some("a name holds one of < > : \" / \\ | ? * or a control character")
    } else if name.ends_with([' ', EXTENSION_SEPARATOR]) || name.starts_with(' ') {
        Some("a name starts with a space, or ends with a space or a dot")
    } else if RESERVED_NAMES
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(stem))
    {
        Some("a name is one Windows keeps for itself, such as CON or NUL")
    } else {
        None
    }
}

/// Reason a path of the content leads to no file.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LocateError {
    /// Nothing has that name.
    #[error("no such file in the content")]
    Missing,
    /// Something has that name in another case. It would be found on
    /// Windows and not on Linux, so it is refused on both.
    #[error(
        "the content holds \"{found}\" where \"{written}\" is asked for: upper and lower case \
         must match exactly"
    )]
    CaseDiffers {
        /// The name asked for.
        written: String,
        /// The name the content holds.
        found: String,
    },
    /// A model exists in both variants of its format.
    #[error("the model exists both as .glb and as .gltf: keep one")]
    TwoSources,
    /// The operating system refused to read a folder or a file.
    #[error("{0}")]
    Unreadable(String),
}

/// A path under the content folder, written with `/` on every platform:
/// `samples/crate.glb`. A model is named by the path of its file without
/// its extension: `samples/crate`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContentPath(String);

impl ContentPath {
    /// Checks a path written with `/`.
    ///
    /// # Errors
    ///
    /// Fails when the path is empty, leaves the content folder, or holds a
    /// name that cannot be a file name on both Windows and Linux.
    pub fn new(path: &str) -> Result<Self, InvalidContentPath> {
        match path.split(PATH_SEPARATOR).find_map(file_name_problem) {
            Some(reason) => Err(InvalidContentPath {
                path: path.to_owned(),
                reason,
            }),
            None => Ok(Self(path.to_owned())),
        }
    }

    /// The path of a file named from this one's folder, as glTF files name
    /// their buffers and textures: `..` goes up one folder.
    ///
    /// # Errors
    ///
    /// Fails when the result is not a path in the content, as when it goes
    /// up past the content folder.
    pub fn sibling(&self, relative: &str) -> Result<Self, InvalidContentPath> {
        let mut names: Vec<&str> = self.0.split(PATH_SEPARATOR).collect();
        names.pop();
        for name in relative.split(PATH_SEPARATOR) {
            match name {
                "." => {}
                ".." => {
                    if names.pop().is_none() {
                        return Err(InvalidContentPath {
                            path: relative.to_owned(),
                            reason: "it leaves the content folder",
                        });
                    }
                }
                name => names.push(name),
            }
        }
        Self::new(&names.join(&PATH_SEPARATOR.to_string()))
    }

    /// The same path with `extension` added after a dot.
    #[must_use]
    pub fn with_extension(&self, extension: &str) -> Self {
        Self(format!("{}{EXTENSION_SEPARATOR}{extension}", self.0))
    }

    /// The same path without the extension of its file, when it has one.
    #[must_use]
    pub fn without_extension(&self) -> Self {
        let name_start = self.0.rfind(PATH_SEPARATOR).map_or(0, |place| place + 1);
        match self.0[name_start..].rfind(EXTENSION_SEPARATOR) {
            Some(place) if place > 0 => Self(self.0[..name_start + place].to_owned()),
            _ => self.clone(),
        }
    }

    /// The extension of the file, when it has one.
    #[must_use]
    pub fn extension(&self) -> Option<&str> {
        let stem_length = self.without_extension().0.len();
        self.0.get(stem_length + EXTENSION_SEPARATOR.len_utf8()..)
    }

    /// The path as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Where the path leads under `folder`, whether or not anything is
    /// there.
    #[must_use]
    pub fn under(&self, folder: &Path) -> PathBuf {
        let mut path = folder.to_owned();
        path.extend(self.0.split(PATH_SEPARATOR));
        path
    }

    /// Finds what the path leads to under `folder`, comparing every name
    /// exactly, as Linux does, on every platform.
    ///
    /// # Errors
    ///
    /// Fails when nothing has that name, or only in another case.
    pub fn locate(&self, folder: &Path) -> Result<PathBuf, LocateError> {
        let mut path = folder.to_owned();
        for name in self.0.split(PATH_SEPARATOR) {
            let entries = match fs::read_dir(&path) {
                Ok(entries) => entries,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    return Err(LocateError::Missing);
                }
                Err(error) => return Err(LocateError::Unreadable(error.to_string())),
            };
            let mut other_case = None;
            let mut is_found = false;
            for entry in entries.flatten() {
                let found = entry.file_name().to_string_lossy().into_owned();
                if found == name {
                    is_found = true;
                    break;
                }
                if found.to_lowercase() == name.to_lowercase() {
                    other_case = Some(found);
                }
            }
            match (is_found, other_case) {
                (true, _) => path.push(name),
                (false, Some(found)) => {
                    return Err(LocateError::CaseDiffers {
                        written: name.to_owned(),
                        found,
                    });
                }
                (false, None) => return Err(LocateError::Missing),
            }
        }
        Ok(path)
    }
}

impl fmt::Display for ContentPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> ContentPath {
        ContentPath::new(text).unwrap()
    }

    #[test]
    fn a_path_stays_in_the_content_and_holds_only_usable_names() {
        assert!(ContentPath::new("samples/crate").is_ok());
        assert!(ContentPath::new("maps/test_ground/crate 01.ron").is_ok());
        for refused in [
            "",
            "/samples",
            "samples/",
            "samples//crate",
            "../crate",
            "samples/../../crate",
            "./crate",
            "C:/crate",
            "samples\\crate",
            "samples/cra*te",
            "samples/crate.",
            "samples/ crate",
            "samples/NUL",
            "samples/con.glb",
        ] {
            assert!(ContentPath::new(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn an_extension_is_added_and_removed() {
        let model = path("samples/kit.v2/crate");
        assert_eq!(
            model.with_extension("glb"),
            path("samples/kit.v2/crate.glb")
        );
        assert_eq!(path("samples/kit.v2/crate.glb").without_extension(), model);
        assert_eq!(path("samples/kit.v2/crate.glb").extension(), Some("glb"));
        assert_eq!(model.without_extension(), model);
        assert_eq!(model.extension(), None);
        assert_eq!(path(".hidden").without_extension(), path(".hidden"));
    }

    #[test]
    fn a_file_is_named_from_the_folder_of_another() {
        let model = path("kits/walls/wall.gltf");
        assert_eq!(
            model.sibling("wall.bin").unwrap(),
            path("kits/walls/wall.bin")
        );
        assert_eq!(
            model.sibling("../shared/trim.png").unwrap(),
            path("kits/shared/trim.png")
        );
        assert_eq!(
            model.sibling("./a/b.png").unwrap(),
            path("kits/walls/a/b.png")
        );
        assert!(model.sibling("../../../trim.png").is_err());
        assert!(model.sibling("C:/trim.png").is_err());
        assert!(model.sibling("/trim.png").is_err());
    }
}
