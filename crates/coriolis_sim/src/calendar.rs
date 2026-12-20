//! Dates of the world's calendar, shared by its clock and by astronomy.
//!
//! The Gregorian calendar, as the date of a raid is written in data files and
//! sent by the server. Only the years astronomy's formulas hold for are
//! accepted.

use coriolis_core::data::{InvalidValue, require};
use serde::{Deserialize, Serialize};

/// First year a date may be in.
pub const FIRST_YEAR: i32 = 1900;
/// Last year a date may be in: the low-precision formulas of the positions of
/// the sun and the moon hold for a few centuries around 2000.
pub const LAST_YEAR: i32 = 2100;

/// Months in a year.
const MONTHS: u32 = 12;
/// Days in each month of a common year, January first.
const DAYS_IN_MONTHS: [u32; MONTHS as usize] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
/// February, which gains a day in a leap year.
const FEBRUARY: u32 = 2;
/// A year divisible by this is a leap year...
const LEAP_CYCLE: i32 = 4;
/// ...unless it is divisible by this...
const CENTURY: i32 = 100;
/// ...unless it is also divisible by this.
const LEAP_CENTURY_CYCLE: i32 = 400;

/// A day of the Gregorian calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CalendarDate {
    /// The year, from [`FIRST_YEAR`] to [`LAST_YEAR`].
    pub year: i32,
    /// The month, 1 for January to 12 for December.
    pub month: u32,
    /// The day of the month, from 1.
    pub day: u32,
}

impl CalendarDate {
    /// Whether `year` has a 29th of February.
    #[must_use]
    pub fn is_leap_year(year: i32) -> bool {
        (year % LEAP_CYCLE == 0 && year % CENTURY != 0) || year % LEAP_CENTURY_CYCLE == 0
    }

    /// The number of days of `month` (1 to 12) in `year`; zero for a month
    /// that does not exist.
    #[must_use]
    pub fn days_in_month(year: i32, month: u32) -> u32 {
        let Some(days) = month
            .checked_sub(1)
            .and_then(|place| DAYS_IN_MONTHS.get(place as usize))
        else {
            return 0;
        };
        if month == FEBRUARY && Self::is_leap_year(year) {
            days + 1
        } else {
            *days
        }
    }

    /// Checks that the date exists and lies within the years accepted,
    /// naming `field`, the date's place in its data file, if not.
    ///
    /// # Errors
    ///
    /// Reports a year out of range, a month that is not 1 to 12 or a day the
    /// month does not have.
    pub fn validate_as(&self, field: &'static str) -> Result<(), InvalidValue> {
        require(
            (FIRST_YEAR..=LAST_YEAR).contains(&self.year),
            field,
            &format!("have a year from {FIRST_YEAR} to {LAST_YEAR}"),
        )?;
        require(
            (1..=MONTHS).contains(&self.month),
            field,
            "have a month from 1 to 12",
        )?;
        require(
            (1..=Self::days_in_month(self.year, self.month)).contains(&self.day),
            field,
            "have a day its month has",
        )
    }

    /// The day after this one.
    #[must_use]
    pub fn next(self) -> Self {
        if self.day < Self::days_in_month(self.year, self.month) {
            Self {
                day: self.day + 1,
                ..self
            }
        } else if self.month < MONTHS {
            Self {
                month: self.month + 1,
                day: 1,
                ..self
            }
        } else {
            Self {
                year: self.year + 1,
                month: 1,
                day: 1,
            }
        }
    }

    /// The day before this one.
    #[must_use]
    pub fn previous(self) -> Self {
        if self.day > 1 {
            Self {
                day: self.day - 1,
                ..self
            }
        } else if self.month > 1 {
            let month = self.month - 1;
            Self {
                month,
                day: Self::days_in_month(self.year, month),
                ..self
            }
        } else {
            Self {
                year: self.year - 1,
                month: MONTHS,
                day: Self::days_in_month(self.year - 1, MONTHS),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u32, day: u32) -> CalendarDate {
        CalendarDate { year, month, day }
    }

    #[test]
    fn leap_years_follow_the_gregorian_rule() {
        assert!(CalendarDate::is_leap_year(2024));
        assert!(!CalendarDate::is_leap_year(2026));
        assert!(!CalendarDate::is_leap_year(1900));
        assert!(CalendarDate::is_leap_year(2000));
        assert_eq!(CalendarDate::days_in_month(2024, 2), 29);
        assert_eq!(CalendarDate::days_in_month(2026, 2), 28);
        assert_eq!(CalendarDate::days_in_month(2026, 13), 0);
        assert_eq!(CalendarDate::days_in_month(2026, 0), 0);
    }

    #[test]
    fn days_follow_each_other_across_months_and_years() {
        assert_eq!(date(2026, 12, 20).next(), date(2026, 12, 21));
        assert_eq!(date(2026, 1, 31).next(), date(2026, 2, 1));
        assert_eq!(date(2024, 2, 28).next(), date(2024, 2, 29));
        assert_eq!(date(2026, 2, 28).next(), date(2026, 3, 1));
        assert_eq!(date(2026, 12, 31).next(), date(2027, 1, 1));
        assert_eq!(date(2027, 1, 1).previous(), date(2026, 12, 31));
        assert_eq!(date(2024, 3, 1).previous(), date(2024, 2, 29));
        let mut day = date(2023, 1, 1);
        for _ in 0..(365 + 366) {
            assert_eq!(day.next().previous(), day);
            day = day.next();
        }
        assert_eq!(day, date(2025, 1, 1));
    }

    #[test]
    fn dates_that_do_not_exist_are_refused() {
        assert!(date(2026, 12, 20).validate_as("start.date").is_ok());
        assert!(date(2024, 2, 29).validate_as("start.date").is_ok());
        for wrong in [
            date(2026, 2, 29),
            date(2026, 13, 1),
            date(2026, 0, 1),
            date(2026, 4, 0),
            date(1899, 12, 31),
            date(2101, 1, 1),
        ] {
            assert_eq!(
                wrong.validate_as("start.date").map_err(|error| error.field),
                Err("start.date"),
                "{wrong:?}"
            );
        }
    }
}
