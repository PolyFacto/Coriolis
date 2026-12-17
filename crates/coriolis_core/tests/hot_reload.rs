//! Hot reload of a data file, against the real file system.

#![expect(
    clippy::unwrap_used,
    reason = "a helper that cannot prepare its test should fail it"
)]
#![expect(
    clippy::float_cmp,
    reason = "values are read back exactly as they were written"
)]

use std::fs;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use coriolis_core::data::{DataError, InvalidValue, Record, WatchedRecord};
use serde::Deserialize;

/// Longest wait for a saved file to be applied. The engine's promise is under
/// a second; the test allows more so a busy CI machine does not fail it.
const PATIENCE: Duration = Duration::from_secs(10);

/// Pause between two polls, about one frame.
const POLL_INTERVAL: Duration = Duration::from_millis(16);

#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Tuning {
    speed: f32,
}

impl Record for Tuning {
    fn validate(&self) -> Result<(), InvalidValue> {
        if self.speed > 0.0 {
            Ok(())
        } else {
            Err(InvalidValue::new("speed", "be greater than zero"))
        }
    }
}

const FALLBACK: Tuning = Tuning { speed: 1.0 };

/// A file of its own for each test, in Cargo's directory for test files.
fn file_for(test: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("hot_reload");
    fs::create_dir_all(&directory).unwrap();
    directory.join(format!("{test}.ron"))
}

/// Polls until `done` holds; panics when it takes too long.
fn poll_until(record: &mut WatchedRecord<Tuning>, done: impl Fn(&WatchedRecord<Tuning>) -> bool) {
    let start = Instant::now();
    while !done(record) {
        assert!(start.elapsed() < PATIENCE, "the file was not read again");
        thread::sleep(POLL_INTERVAL);
        record.poll();
    }
}

#[test]
fn saving_the_file_applies_its_values() {
    let path = file_for("applies");
    fs::write(&path, "(speed: 4.0)").unwrap();
    let mut record = WatchedRecord::open(&path, FALLBACK);
    assert_eq!(record.value().speed, 4.0);
    assert!(record.status().watch_error.is_none());
    let first_load = record.status().last_reload.unwrap();

    fs::write(&path, "(speed: 5.5)").unwrap();
    poll_until(&mut record, |record| record.value().speed == 5.5);
    assert!(record.status().last_error.is_none());
    assert!(record.status().last_reload.unwrap() > first_load);
}

#[test]
fn a_bad_file_keeps_the_previous_values_and_reports_the_error() {
    let path = file_for("keeps");
    fs::write(&path, "(speed: 4.0)").unwrap();
    let mut record = WatchedRecord::open(&path, FALLBACK);

    fs::write(&path, "(\n    speed: -2.0,\n)").unwrap();
    poll_until(&mut record, |record| record.status().last_error.is_some());
    assert_eq!(record.value().speed, 4.0);
    assert!(matches!(
        record.status().last_error,
        Some(DataError::OutOfRange { line: Some(2), .. })
    ));

    fs::write(&path, "(speed: oops)").unwrap();
    poll_until(&mut record, |record| {
        matches!(record.status().last_error, Some(DataError::Syntax { .. }))
    });
    assert_eq!(record.value().speed, 4.0);

    fs::write(&path, "(speed: 3.0)").unwrap();
    poll_until(&mut record, |record| record.value().speed == 3.0);
    assert!(record.status().last_error.is_none());
}

#[test]
fn an_unusable_file_at_start_falls_back_and_is_still_watched() {
    let path = file_for("fallback");
    fs::write(&path, "not a record").unwrap();
    let mut record = WatchedRecord::open(&path, FALLBACK);
    assert_eq!(record.value(), &FALLBACK);
    assert!(record.status().last_error.is_some());
    assert!(record.status().last_reload.is_none());

    fs::write(&path, "(speed: 2.0)").unwrap();
    poll_until(&mut record, |record| record.value().speed == 2.0);
}
