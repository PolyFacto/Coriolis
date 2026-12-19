//! The files of the cache of imported content.
//!
//! Every file of the cache starts the same way: what kind of file it is,
//! the version of its format, the files of the content it was made from
//! with their fingerprints, and the fingerprint of its own body. That is
//! enough to tell, without reading any source format, whether the file
//! can still be used.

use thiserror::Error;

use crate::bytes::{ByteError, ByteReader, ByteWriter};
use crate::content::ContentPath;
use crate::fingerprint::Fingerprint;

/// Number of bytes that say what kind of file a cache file is.
const MAGIC_LENGTH: usize = 8;

/// Fewest bytes a dependency takes in a cache file: the length of its
/// path, how it is read, whether the file existed, and its fingerprint.
const DEPENDENCY_MIN_BYTES: usize = 8 + 1 + 1 + 8;

/// How a cache file says that a dependency counts by all its bytes.
const READ_WHOLE: u8 = 0;

/// How a cache file says that a dependency counts by the settings import
/// reads in it.
const READ_IMPORT_SETTINGS: u8 = 1;

/// A kind of cache file and the version of its format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheKind {
    /// The first bytes of every file of the kind.
    pub magic: [u8; MAGIC_LENGTH],
    /// The version of the format. Files of another version are made again.
    pub version: u32,
}

/// What of a file something imported from it depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DependencyReading {
    /// All its bytes: any change is a change.
    Whole,
    /// The settings of a model that import reads: a change to a setting
    /// read only when the model is drawn changes nothing.
    ImportSettings,
}

/// A file of the content something was imported from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    /// The file.
    pub file: ContentPath,
    /// What of it counts.
    pub reading: DependencyReading,
    /// The fingerprint of what of it counts when it was read, or none when
    /// the content held no such file: an optional file that appears later
    /// is a change too. A settings file that is missing counts as the
    /// default settings, whose fingerprint is never none.
    pub fingerprint: Option<Fingerprint>,
}

/// Reason a cache file cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CacheError {
    /// The file is of another kind.
    #[error("it is not a cache file of the expected kind")]
    OtherKind,
    /// The file was written by another version of the engine.
    #[error("it has version {found} of the format, not version {expected}")]
    OtherVersion {
        /// The version of the file.
        found: u32,
        /// The version this program reads.
        expected: u32,
    },
    /// The file is cut short or its bytes were altered.
    #[error("it is damaged: {0}")]
    Damaged(#[from] ByteError),
}

/// What the start of a cache file says, and its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheFile<'a> {
    /// The files of the content it was made from.
    pub dependencies: Vec<Dependency>,
    /// What it holds, in the format of its kind.
    pub body: &'a [u8],
}

/// The bytes of a cache file of `kind` made from `dependencies`.
#[must_use]
pub fn cache_file_bytes(kind: CacheKind, dependencies: &[Dependency], body: &[u8]) -> Vec<u8> {
    let mut writer = ByteWriter::new();
    writer.raw(&kind.magic);
    writer.u32(kind.version);
    writer.count(dependencies.len());
    for dependency in dependencies {
        writer.text(dependency.file.as_str());
        writer.u8(match dependency.reading {
            DependencyReading::Whole => READ_WHOLE,
            DependencyReading::ImportSettings => READ_IMPORT_SETTINGS,
        });
        writer.bool(dependency.fingerprint.is_some());
        writer.u64(dependency.fingerprint.map_or(0, Fingerprint::number));
    }
    writer.u64(Fingerprint::of(body).number());
    writer.raw(body);
    writer.into_bytes()
}

/// Reads the start of a cache file and checks that its body is intact.
///
/// # Errors
///
/// Fails when the file is of another kind or version, is cut short, or
/// when its body no longer has the fingerprint it was written with.
pub fn read_cache_file(bytes: &[u8], kind: CacheKind) -> Result<CacheFile<'_>, CacheError> {
    let mut reader = ByteReader::new(bytes);
    if reader.raw(MAGIC_LENGTH)? != kind.magic {
        return Err(CacheError::OtherKind);
    }
    let found = reader.u32()?;
    if found != kind.version {
        return Err(CacheError::OtherVersion {
            found,
            expected: kind.version,
        });
    }
    let count = reader.count(DEPENDENCY_MIN_BYTES)?;
    let mut dependencies = Vec::with_capacity(count);
    for _ in 0..count {
        let file = ContentPath::new(reader.text()?)
            .map_err(|_| ByteError::Invalid("path of a dependency"))?;
        let reading = match reader.u8()? {
            READ_WHOLE => DependencyReading::Whole,
            READ_IMPORT_SETTINGS => DependencyReading::ImportSettings,
            _ => return Err(ByteError::Invalid("reading of a dependency").into()),
        };
        let exists = reader.bool()?;
        let fingerprint = Fingerprint::from_number(reader.u64()?);
        dependencies.push(Dependency {
            file,
            reading,
            fingerprint: exists.then_some(fingerprint),
        });
    }
    let body_fingerprint = Fingerprint::from_number(reader.u64()?);
    let body = reader.rest();
    if Fingerprint::of(body) != body_fingerprint {
        return Err(CacheError::Damaged(ByteError::Invalid("body")));
    }
    Ok(CacheFile { dependencies, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    const KIND: CacheKind = CacheKind {
        magic: *b"CORITEST",
        version: 3,
    };

    fn dependencies() -> Vec<Dependency> {
        vec![
            Dependency {
                file: ContentPath::new("samples/crate.glb").unwrap(),
                reading: DependencyReading::Whole,
                fingerprint: Some(Fingerprint::of(b"crate")),
            },
            Dependency {
                file: ContentPath::new("samples/crate.ron").unwrap(),
                reading: DependencyReading::ImportSettings,
                fingerprint: None,
            },
        ]
    }

    #[test]
    fn a_cache_file_is_read_back() {
        let bytes = cache_file_bytes(KIND, &dependencies(), b"body");
        let file = read_cache_file(&bytes, KIND).unwrap();
        assert_eq!(file.dependencies, dependencies());
        assert_eq!(file.body, b"body");
    }

    #[test]
    fn another_kind_or_version_is_told_apart() {
        let bytes = cache_file_bytes(KIND, &dependencies(), b"body");
        let other_kind = CacheKind {
            magic: *b"CORIELSE",
            ..KIND
        };
        assert_eq!(
            read_cache_file(&bytes, other_kind),
            Err(CacheError::OtherKind)
        );
        let newer = CacheKind { version: 4, ..KIND };
        assert_eq!(
            read_cache_file(&bytes, newer),
            Err(CacheError::OtherVersion {
                found: 3,
                expected: 4
            })
        );
    }

    #[test]
    fn a_damaged_file_is_refused_wherever_it_is_damaged() {
        const BODY: &[u8] = b"some body to damage";
        let bytes = cache_file_bytes(KIND, &dependencies(), BODY);
        for length in 0..bytes.len() {
            assert!(read_cache_file(&bytes[..length], KIND).is_err(), "{length}");
        }
        // Any altered byte of the body or of its fingerprint is noticed.
        let body_start = bytes.len() - BODY.len() - size_of::<u64>();
        for place in body_start..bytes.len() {
            let mut altered = bytes.clone();
            altered[place] ^= 0x40;
            assert!(read_cache_file(&altered, KIND).is_err(), "{place}");
        }
    }
}
