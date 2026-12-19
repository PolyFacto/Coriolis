//! Typed data files: loading, validation and hot reload.
//!
//! Tuning values live in RON files rather than in code. A program describes
//! the content of a file with a [`Record`] type; this module reads the file,
//! checks its values and, through [`WatchedRecord`], applies a new version
//! shortly after the file is saved. A file that cannot be used never replaces
//! the values in use: the error is kept for display instead.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;
use thiserror::Error;

use crate::watch::ChangeWatcher;

/// How long a file must stay untouched before it is read again. Editors
/// often save in several writes; reading between two of them would report an
/// error that the next write fixes.
const SETTLE_TIME: Duration = Duration::from_millis(100);

/// Start of a comment that runs to the end of the line in a RON file.
const LINE_COMMENT: &str = "//";

/// Separator between the names of nested fields in [`InvalidValue::field`].
const FIELD_PATH_SEPARATOR: char = '.';

/// The content of a data file.
pub trait Record: DeserializeOwned {
    /// Checks that every value is usable, beyond having the right type.
    ///
    /// # Errors
    ///
    /// Reports the first value that is out of range.
    fn validate(&self) -> Result<(), InvalidValue>;
}

/// A value of a record that has the right type but cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidValue {
    /// Name of the field, with the fields that contain it first, separated
    /// by dots: `speeds.walk`.
    pub field: &'static str,
    /// What the value must satisfy, completing "must ...".
    pub requirement: String,
}

impl InvalidValue {
    /// Reports that `field` does not satisfy `requirement`, a phrase that
    /// completes "must ...".
    #[must_use]
    pub fn new(field: &'static str, requirement: impl Into<String>) -> Self {
        Self {
            field,
            requirement: requirement.into(),
        }
    }
}

/// Fails with `requirement` about `field` unless `is_met`.
///
/// # Errors
///
/// Fails when `is_met` is false.
pub fn require(is_met: bool, field: &'static str, requirement: &str) -> Result<(), InvalidValue> {
    if is_met {
        Ok(())
    } else {
        Err(InvalidValue::new(field, requirement))
    }
}

/// Checks that a value is a number greater than zero.
///
/// # Errors
///
/// Fails when it is not.
pub fn require_positive(value: f32, field: &'static str) -> Result<(), InvalidValue> {
    require(
        value.is_finite() && value > 0.0,
        field,
        "be greater than zero",
    )
}

/// Checks that a value is a number that is zero or more.
///
/// # Errors
///
/// Fails when it is not.
pub fn require_not_negative(value: f32, field: &'static str) -> Result<(), InvalidValue> {
    require(value.is_finite() && value >= 0.0, field, "be zero or more")
}

/// Reason a data file could not be used.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DataError {
    /// The file could not be read.
    #[error("{path} could not be read: {reason}")]
    Unreadable {
        /// The file.
        path: PathBuf,
        /// What the operating system reported.
        reason: String,
    },
    /// The text is not a valid record of the expected type.
    #[error("line {line}, column {column}: {reason}")]
    Syntax {
        /// Line of the error, counted from 1.
        line: usize,
        /// Column of the error, counted from 1.
        column: usize,
        /// What is wrong.
        reason: String,
    },
    /// The record could not be turned into text.
    #[error("the values could not be written: {reason}")]
    Unwritable {
        /// What is wrong.
        reason: String,
    },
    /// A value is out of range.
    #[error("{}{field} must {requirement}", line_prefix(*.line))]
    OutOfRange {
        /// Line of the value, counted from 1, when it could be located.
        line: Option<usize>,
        /// Name of the field.
        field: &'static str,
        /// What the value must satisfy.
        requirement: String,
    },
}

fn line_prefix(line: Option<usize>) -> String {
    line.map_or_else(String::new, |line| format!("line {line}: "))
}

/// Reads a record from the text of a data file.
///
/// # Errors
///
/// Fails when the text is not valid RON for this record, or when a value is
/// out of range.
pub fn parse_record<T: Record>(text: &str) -> Result<T, DataError> {
    let record: T = ron::from_str(text).map_err(|error| DataError::Syntax {
        line: error.span.start.line,
        column: error.span.start.col,
        reason: error.code.to_string(),
    })?;
    record.validate().map_err(|invalid| DataError::OutOfRange {
        line: line_of_field(text, invalid.field),
        field: invalid.field,
        requirement: invalid.requirement,
    })?;
    Ok(record)
}

/// Writes a record as the text of a data file, without comments, so that
/// [`parse_record`] reads the same values back. This is how values read from
/// a file by one program are handed to another.
///
/// # Errors
///
/// Fails when the record holds something the format cannot express.
pub fn record_text<T: Serialize>(record: &T) -> Result<String, DataError> {
    ron::to_string(record).map_err(|error| unwritable(&error))
}

/// Writes a record as the text of a data file kept in the repository: one
/// value a line, indented, so that a change to one value is one changed
/// line. [`parse_record`] reads the same values back.
///
/// # Errors
///
/// Fails when the record holds something the format cannot express.
pub fn readable_record_text<T: Serialize>(record: &T) -> Result<String, DataError> {
    ron::ser::to_string_pretty(record, ron::ser::PrettyConfig::default())
        .map_err(|error| unwritable(&error))
}

/// The error of a record the format cannot express.
fn unwritable(error: &ron::Error) -> DataError {
    DataError::Unwritable {
        reason: error.to_string(),
    }
}

/// Reads a record from a data file.
///
/// # Errors
///
/// Fails when the file cannot be read, is not valid RON for this record, or
/// holds a value that is out of range.
pub fn load_record<T: Record>(path: &Path) -> Result<T, DataError> {
    let text = fs::read_to_string(path).map_err(|error| DataError::Unreadable {
        path: path.to_owned(),
        reason: error.to_string(),
    })?;
    parse_record(&text)
}

/// Finds the line, counted from 1, where a field is given its value.
///
/// Each name of the dotted path is looked for after the previous one, so
/// `speeds.walk` finds the `walk` that follows `speeds`.
fn line_of_field(text: &str, field: &str) -> Option<usize> {
    let mut names = field.split(FIELD_PATH_SEPARATOR).peekable();
    for (index, line) in text.lines().enumerate() {
        let code = line.split(LINE_COMMENT).next().unwrap_or(line);
        let mut rest = code;
        while let Some(name) = names.peek() {
            let Some(after) = after_field_name(rest, name) else {
                break;
            };
            rest = after;
            names.next();
        }
        if names.peek().is_none() {
            return Some(index + 1);
        }
    }
    None
}

/// The text that follows `name:` in `code`, when `name` appears there as a
/// whole field name.
fn after_field_name<'a>(code: &'a str, name: &str) -> Option<&'a str> {
    let is_identifier = |character: char| character.is_alphanumeric() || character == '_';
    let mut search_from = 0;
    while let Some(found) = code.get(search_from..)?.find(name) {
        let start = search_from + found;
        let end = start + name.len();
        let starts_a_word = !code[..start].ends_with(is_identifier);
        if let Some(after) = code[end..].trim_start().strip_prefix(':')
            && starts_a_word
        {
            return Some(after);
        }
        search_from = end;
    }
    None
}

/// Outcome of the latest attempts to read a watched file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReloadStatus {
    /// When the values in use were last replaced by the file's.
    pub last_reload: Option<Instant>,
    /// Why the file's current content is not in use, if it is not.
    pub last_error: Option<DataError>,
    /// Why saving the file will not be noticed, if watching it failed.
    pub watch_error: Option<String>,
}

/// A record kept in step with its data file.
///
/// The file is read again shortly after it changes. The owner decides when
/// by calling [`WatchedRecord::poll`], which lets a simulation apply new values
/// between two steps and never during one.
#[derive(Debug)]
pub struct WatchedRecord<T> {
    path: PathBuf,
    value: T,
    status: ReloadStatus,
    /// Says when the file changed, unless watching it failed.
    watcher: Option<ChangeWatcher>,
}

impl<T: Record> WatchedRecord<T> {
    /// Reads `path` and starts watching it.
    ///
    /// When the file cannot be used, `fallback` is used instead and the
    /// error is kept in the [`ReloadStatus`]; the file is watched all the
    /// same, so fixing it is enough to apply it.
    #[must_use]
    pub fn open(path: impl Into<PathBuf>, fallback: T) -> Self {
        let path = path.into();
        let mut status = ReloadStatus::default();
        let value = match load_record(&path) {
            Ok(value) => {
                status.last_reload = Some(Instant::now());
                value
            }
            Err(error) => {
                status.last_error = Some(error);
                fallback
            }
        };
        let watcher = match ChangeWatcher::file(&path, SETTLE_TIME) {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                status.watch_error = Some(error.to_string());
                None
            }
        };
        Self {
            path,
            value,
            status,
            watcher,
        }
    }

    /// Applies the file's new content if it changed and has settled.
    ///
    /// Returns whether the values in use were replaced.
    pub fn poll(&mut self) -> bool {
        self.watcher.as_mut().is_some_and(ChangeWatcher::poll) && self.reload()
    }

    /// Reads the file now. Returns whether the values in use were replaced.
    pub fn reload(&mut self) -> bool {
        match load_record(&self.path) {
            Ok(value) => {
                self.value = value;
                self.status.last_reload = Some(Instant::now());
                self.status.last_error = None;
                true
            }
            Err(error) => {
                self.status.last_error = Some(error);
                false
            }
        }
    }

    /// The values in use.
    #[must_use]
    pub fn value(&self) -> &T {
        &self.value
    }

    /// The file being watched.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Outcome of the latest attempts to read the file.
    #[must_use]
    pub fn status(&self) -> &ReloadStatus {
        &self.status
    }
}

/// Reads a data file and keeps in step with it. `built_in`, the text of the
/// file as it was when the program was built, is used for as long as the
/// file itself cannot be. What is wrong with the file is logged.
///
/// # Errors
///
/// Fails when the built-in text itself is unusable.
pub fn watch_with_built_in<T: Record>(
    path: impl Into<PathBuf>,
    built_in: &str,
) -> Result<WatchedRecord<T>, DataError> {
    let record = WatchedRecord::open(path, parse_record(built_in)?);
    let file = record.path().display();
    if let Some(error) = &record.status().last_error {
        tracing::warn!("{file} is not in use, built-in values are: {error}");
    }
    if let Some(error) = &record.status().watch_error {
        tracing::warn!("changes to {file} will not be noticed: {error}");
    }
    Ok(record)
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, PartialEq, Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    struct Speeds {
        walk: f32,
        sprint: f32,
    }

    #[derive(Debug, PartialEq, Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    struct Sample {
        walk: f32,
        speeds: Speeds,
    }

    impl Record for Sample {
        fn validate(&self) -> Result<(), InvalidValue> {
            if self.speeds.walk <= 0.0 {
                return Err(InvalidValue::new("speeds.walk", "be greater than zero"));
            }
            if self.speeds.sprint < self.speeds.walk {
                return Err(InvalidValue::new(
                    "speeds.sprint",
                    "be at least speeds.walk",
                ));
            }
            Ok(())
        }
    }

    const VALID: &str =
        "(\n    walk: 1.0,\n    speeds: (\n        walk: 4.0,\n        sprint: 6.5,\n    ),\n)";

    #[test]
    fn a_valid_file_becomes_a_record() {
        let sample: Sample = parse_record(VALID).unwrap();
        assert_eq!(
            sample,
            Sample {
                walk: 1.0,
                speeds: Speeds {
                    walk: 4.0,
                    sprint: 6.5
                }
            }
        );
    }

    #[test]
    fn a_record_written_as_text_is_read_back_unchanged() {
        let sample: Sample = parse_record(VALID).unwrap();
        let text = record_text(&sample).unwrap();
        assert_eq!(parse_record::<Sample>(&text).unwrap(), sample);
    }

    #[test]
    fn a_record_written_readably_puts_one_value_a_line() {
        let sample: Sample = parse_record(VALID).unwrap();
        let text = readable_record_text(&sample).unwrap();
        assert_eq!(parse_record::<Sample>(&text).unwrap(), sample);
        assert!(
            text.lines().any(|line| line.trim() == "sprint: 6.5,"),
            "{text}"
        );
    }

    #[test]
    fn a_syntax_error_reports_its_line() {
        let text = VALID.replace("sprint: 6.5", "sprint: fast");
        let error = parse_record::<Sample>(&text).unwrap_err();
        assert!(
            matches!(error, DataError::Syntax { line: 5, .. }),
            "{error:?}"
        );
        assert!(error.to_string().starts_with("line 5"));
    }

    #[test]
    fn an_unknown_or_missing_field_is_an_error() {
        let unknown = VALID.replace("sprint", "sprnt");
        assert!(matches!(
            parse_record::<Sample>(&unknown),
            Err(DataError::Syntax { .. })
        ));
        let missing = VALID.replace("sprint: 6.5,", "");
        assert!(matches!(
            parse_record::<Sample>(&missing),
            Err(DataError::Syntax { .. })
        ));
    }

    #[test]
    fn an_out_of_range_value_reports_the_line_of_its_field() {
        let text = VALID.replace("walk: 4.0", "walk: -4.0");
        let error = parse_record::<Sample>(&text).unwrap_err();
        assert_eq!(
            error,
            DataError::OutOfRange {
                line: Some(4),
                field: "speeds.walk",
                requirement: "be greater than zero".to_owned(),
            }
        );
        assert_eq!(
            error.to_string(),
            "line 4: speeds.walk must be greater than zero"
        );
    }

    #[test]
    fn field_lines_skip_comments_and_longer_names() {
        let text = "(\n  // speeds: (walk: 0)\n  sidewalk: 1,\n  speeds: (walk: 2),\n)";
        assert_eq!(line_of_field(text, "speeds.walk"), Some(4));
        assert_eq!(line_of_field(text, "walk"), Some(4));
        assert_eq!(line_of_field(text, "speeds.crawl"), None);
    }

    #[test]
    fn a_missing_file_is_reported_with_its_path() {
        let path = Path::new("no/such/file.ron");
        let error = load_record::<Sample>(path).unwrap_err();
        assert!(matches!(&error, DataError::Unreadable { path: reported, .. } if reported == path));
    }
}
