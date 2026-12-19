//! What remembers who drew each reference image: the graphics card, its
//! driver and the day the owner validated it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use coriolis_core::data::{DataError, InvalidValue, Record, load_record, readable_record_text};
use coriolis_render::DeviceInfo;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Name of the file, beside the reference images.
pub(crate) const RECORD_FILE: &str = "references.ron";

/// What the file says first, before its values.
const RECORD_HEADER: &str = "// Who drew each reference image beside this file, and the day the owner \
validated it.\n// Written by `coriolis_client --reference-images --accept`: do not edit by hand.\n";

/// Seconds in a day.
const SECONDS_PER_DAY: u64 = 86_400;

/// Days from 0000-03-01 to 1970-01-01 in the proleptic Gregorian calendar:
/// counting from a March makes the leap day the last day of a year.
const DAYS_FROM_YEAR_ZERO_MARCH: i64 = 719_468;

/// Days in an era of 400 years, after which the calendar repeats.
const DAYS_PER_ERA: i64 = 146_097;

/// Years in an era.
const YEARS_PER_ERA: i64 = 400;

/// Days in a year that is not a leap year.
const DAYS_PER_YEAR: i64 = 365;

/// Days in four years, one of them a leap year.
const DAYS_PER_FOUR_YEARS: i64 = 1_460;

/// Days in a century that ends with a year that is not a leap year.
const DAYS_PER_CENTURY: i64 = 36_524;

/// Years between two leap years, and years in a century.
const LEAP_YEAR_EVERY: i64 = 4;
const YEARS_PER_CENTURY: i64 = 100;

/// The months of a year counted from March fall in runs of five that
/// together last 153 days: what turns a day of such a year into its month.
const MONTH_RUN_MONTHS: i64 = 5;
const MONTH_RUN_DAYS: i64 = 153;
const MONTH_ROUNDING: i64 = 2;

/// March, the first month of a year counted from March, and the months
/// of the calendar year that come before it.
const MARCH: i64 = 3;
const MONTHS_FROM_MARCH_TO_DECEMBER: i64 = 10;
const MONTHS_PER_YEAR: i64 = 12;

/// Who drew one reference image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Drawer {
    /// Name of the graphics card.
    pub(crate) card: String,
    /// Name and version of its driver.
    pub(crate) driver: String,
    /// Day the owner validated the image, as year-month-day.
    pub(crate) validated: String,
}

impl Drawer {
    /// Whether `device` is the card and driver that drew the image.
    pub(crate) fn drew_with(&self, device: &DeviceInfo) -> bool {
        self.card == device.name && self.driver == device.driver
    }
}

/// The file that remembers who drew each reference image.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct References {
    /// Who drew the image of each view, by the name of the view.
    pub(crate) views: BTreeMap<String, Drawer>,
}

/// The record of who drew the references cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{} cannot be used: {error}", path.display())]
pub(crate) struct RecordError {
    /// The file.
    pub(crate) path: PathBuf,
    /// What is wrong with it.
    pub(crate) error: DataError,
}

impl Record for References {
    fn validate(&self) -> Result<(), InvalidValue> {
        Ok(())
    }
}

impl References {
    /// Reads the file in `folder`. A folder without one holds no reference
    /// yet.
    pub(crate) fn load(folder: &Path) -> Result<Self, RecordError> {
        let path = folder.join(RECORD_FILE);
        if !path.exists() {
            return Ok(Self::default());
        }
        load_record(&path).map_err(|error| RecordError { path, error })
    }

    /// The text of the file.
    pub(crate) fn text(&self) -> Result<String, DataError> {
        Ok(format!("{RECORD_HEADER}{}", readable_record_text(self)?))
    }

    /// Records that `device` drew the image of `view`, validated on
    /// `day`, in place of what drew it before.
    pub(crate) fn accept(&mut self, view: &str, device: &DeviceInfo, day: &str) {
        self.views.insert(
            view.to_owned(),
            Drawer {
                card: device.name.clone(),
                driver: device.driver.clone(),
                validated: day.to_owned(),
            },
        );
    }

    /// The views among `views` whose reference another card or driver
    /// than `device` drew, with what drew it.
    pub(crate) fn drawn_elsewhere<'a>(
        &'a self,
        views: impl IntoIterator<Item = &'a str>,
        device: &DeviceInfo,
    ) -> Vec<(&'a str, &'a Drawer)> {
        views
            .into_iter()
            .filter_map(|view| Some((view, self.views.get(view)?)))
            .filter(|(_, drawer)| !drawer.drew_with(device))
            .collect()
    }
}

/// The day `days` days after 1970-01-01, as year-month-day.
fn civil_date(days: i64) -> String {
    let shifted = days + DAYS_FROM_YEAR_ZERO_MARCH;
    let era = shifted.div_euclid(DAYS_PER_ERA);
    let day_of_era = shifted.rem_euclid(DAYS_PER_ERA);
    let year_of_era = (day_of_era - day_of_era / DAYS_PER_FOUR_YEARS
        + day_of_era / DAYS_PER_CENTURY
        - day_of_era / (DAYS_PER_ERA - 1))
        / DAYS_PER_YEAR;
    let day_of_year = day_of_era
        - (DAYS_PER_YEAR * year_of_era + year_of_era / LEAP_YEAR_EVERY
            - year_of_era / YEARS_PER_CENTURY);
    let month_from_march = (MONTH_RUN_MONTHS * day_of_year + MONTH_ROUNDING) / MONTH_RUN_DAYS;
    let day =
        day_of_year - (MONTH_RUN_DAYS * month_from_march + MONTH_ROUNDING) / MONTH_RUN_MONTHS + 1;
    let (month, year_shift) = if month_from_march < MONTHS_FROM_MARCH_TO_DECEMBER {
        (month_from_march + MARCH, 0)
    } else {
        (month_from_march + MARCH - MONTHS_PER_YEAR, 1)
    };
    let year = year_of_era + era * YEARS_PER_ERA + year_shift;
    format!("{year:04}-{month:02}-{day:02}")
}

/// Today, as year-month-day, in universal time.
pub(crate) fn today() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    civil_date(i64::try_from(seconds / SECONDS_PER_DAY).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::parse_record;

    use super::*;

    fn device(name: &str, driver: &str) -> DeviceInfo {
        DeviceInfo {
            name: name.to_owned(),
            driver: driver.to_owned(),
        }
    }

    #[test]
    fn days_become_dates_of_the_calendar() {
        assert_eq!(civil_date(0), "1970-01-01");
        assert_eq!(civil_date(-1), "1969-12-31");
        assert_eq!(civil_date(11_016), "2000-02-29");
        assert_eq!(civil_date(11_017), "2000-03-01");
        assert_eq!(civil_date(20_806), "2026-12-19");
        assert_eq!(today().len(), "2026-12-19".len());
    }

    #[test]
    fn the_record_is_written_and_read_back_unchanged() {
        let mut references = References::default();
        let card = device("NVIDIA GeForce RTX 4070 Ti", "NVIDIA 616.92");
        references.accept("avenue", &card, "2026-12-19");
        references.accept("room", &card, "2026-12-19");
        let text = references.text().unwrap();
        assert!(text.starts_with("//"));
        assert_eq!(parse_record::<References>(&text).unwrap(), references);
    }

    #[test]
    fn accepting_replaces_only_the_view_named() {
        let mut references = References::default();
        let old = device("Old card", "Old driver");
        let new = device("New card", "New driver");
        references.accept("avenue", &old, "2026-01-01");
        references.accept("room", &old, "2026-01-01");
        references.accept("room", &new, "2026-12-19");
        assert!(references.views["avenue"].drew_with(&old));
        assert!(references.views["room"].drew_with(&new));
        assert_eq!(references.views["room"].validated, "2026-12-19");
    }

    #[test]
    fn views_drawn_by_another_card_or_driver_are_told() {
        let mut references = References::default();
        let card = device("Card", "Driver 1");
        references.accept("avenue", &card, "2026-12-19");
        references.accept("room", &device("Card", "Driver 2"), "2026-12-19");
        let elsewhere = references.drawn_elsewhere(["avenue", "room", "street"], &card);
        let names: Vec<&str> = elsewhere.iter().map(|(view, _)| *view).collect();
        assert_eq!(names, ["room"]);
        assert_eq!(elsewhere[0].1.driver, "Driver 2");
    }

    #[test]
    fn a_folder_without_record_holds_no_reference_and_a_damaged_one_is_named() {
        let folder = std::env::temp_dir().join("coriolis_reference_record");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(RECORD_FILE);
        let _ = std::fs::remove_file(&path);
        assert_eq!(References::load(&folder).unwrap(), References::default());
        std::fs::write(&path, "(views: {\"avenue\": (card: 3)})").unwrap();
        let error = References::load(&folder).unwrap_err().to_string();
        assert!(error.contains(RECORD_FILE), "{error}");
        std::fs::remove_file(&path).unwrap();
    }
}
