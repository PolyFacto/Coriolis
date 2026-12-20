//! The world's clock: the date and the hour of a raid.
//!
//! The server keeps it and tells every client, so that all players see the
//! same sky; a client never sets it. How the hour of a raid is chosen and
//! how fast it runs are the game's rules: the game sets the clock through
//! the server, and the engine's sample scenes set it from a data file.
//!
//! The hour is the local solar time of the map, from 0 to 24: at 12 the sun
//! is at its highest. Time zones are the game's affair.

use coriolis_core::bytes::{ByteError, ByteReader, ByteWriter};
use coriolis_core::data::{InvalidValue, require};
use serde::{Deserialize, Serialize};

use crate::calendar::CalendarDate;

/// Hours in a day.
pub const HOURS_PER_DAY: f64 = 24.0;

/// Seconds in an hour.
const SECONDS_PER_HOUR: f64 = 3600.0;

/// Fastest the world's hours may pass, in hours of the world per real hour:
/// one hour of the world each real second.
pub const MAX_SPEED: f32 = 3600.0;

/// A moment of the world: a day and the hour of that day.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorldTime {
    /// The day.
    pub date: CalendarDate,
    /// The local solar time, from 0 included to 24 excluded.
    pub hour: f64,
}

impl WorldTime {
    /// This moment moved by `hours`, forwards or backwards, into the days
    /// after or before it when the hour goes past midnight. A change that
    /// is not a number leaves it where it is.
    #[must_use]
    pub fn advanced(self, hours: f64) -> Self {
        if !hours.is_finite() {
            return self;
        }
        let total = self.hour + hours;
        let mut days = (total / HOURS_PER_DAY).floor();
        let mut hour = total - days * HOURS_PER_DAY;
        // Rounding may land a hair below a whole day on exactly 24.
        if hour >= HOURS_PER_DAY {
            hour -= HOURS_PER_DAY;
            days += 1.0;
        }
        let mut date = self.date;
        while days >= 1.0 {
            date = date.next();
            days -= 1.0;
        }
        while days <= -1.0 {
            date = date.previous();
            days += 1.0;
        }
        Self {
            date,
            hour: hour.max(0.0),
        }
    }
}

/// What the clock is set to: a moment, how fast it runs and whether it is
/// stopped. The game sets it through the server; the sample scenes read it
/// from the `clock` block of `data/server.ron`.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClockSetting {
    /// The day.
    pub date: CalendarDate,
    /// The local solar time, from 0 included to 24 excluded.
    pub hour: f64,
    /// How many hours of the world pass in one real hour, from 0 to
    /// [`MAX_SPEED`]: 1 runs as the real clock, 12 makes a whole day in two
    /// real hours.
    pub speed: f32,
    /// Whether the clock stands still, to judge a light that does not move.
    pub frozen: bool,
}

impl ClockSetting {
    /// The moment the clock is set to.
    #[must_use]
    pub fn time(&self) -> WorldTime {
        WorldTime {
            date: self.date,
            hour: self.hour,
        }
    }

    /// Checks every value, naming it as the `clock` block of a data file
    /// does: `clock.date`, `clock.hour`, `clock.speed`.
    ///
    /// # Errors
    ///
    /// Reports a date that does not exist or is out of the years accepted,
    /// an hour outside 0 to 24, or a speed outside 0 to [`MAX_SPEED`].
    pub fn validate(&self) -> Result<(), InvalidValue> {
        self.date.validate_as("clock.date")?;
        require(
            (0.0..HOURS_PER_DAY).contains(&self.hour),
            "clock.hour",
            "be from 0 to 24, 24 excluded",
        )?;
        require(
            (0.0..=MAX_SPEED).contains(&self.speed),
            "clock.speed",
            &format!("be from 0 to {MAX_SPEED} hours of the world per real hour"),
        )
    }
}

/// The clock as the server keeps it and its clients are told: the moment it
/// showed at one simulation step, and how it runs from there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldClock {
    /// The moment at [`Self::step`].
    pub start: WorldTime,
    /// The simulation step the moment refers to.
    pub step: u32,
    /// How many hours of the world pass in one real hour.
    pub speed: f32,
    /// Whether the clock stands still.
    pub frozen: bool,
}

impl WorldClock {
    /// The clock set to `setting` at simulation step `step`.
    #[must_use]
    pub fn new(setting: &ClockSetting, step: u32) -> Self {
        Self {
            start: setting.time(),
            step,
            speed: setting.speed,
            frozen: setting.frozen,
        }
    }

    /// Hours of the world that pass in one real second; zero when frozen.
    #[must_use]
    pub fn hours_per_second(&self) -> f64 {
        if self.frozen {
            0.0
        } else {
            f64::from(self.speed) / SECONDS_PER_HOUR
        }
    }

    /// The moment the clock shows `seconds` of simulated time after
    /// [`Self::step`], or before it when negative.
    #[must_use]
    pub fn time_after(&self, seconds: f64) -> WorldTime {
        self.start.advanced(seconds * self.hours_per_second())
    }

    /// The moment the clock shows at simulation step `step`, each step
    /// lasting `step_seconds`. Step numbers wrap around: a step less than
    /// half the range before [`Self::step`] is in its past.
    #[must_use]
    pub fn time_at(&self, step: u32, step_seconds: f64) -> WorldTime {
        self.time_after(self.steps_to(step) * step_seconds)
    }

    /// The same clock, referred to simulation step `step`: it shows the
    /// same moments at every step.
    #[must_use]
    pub fn at_step(&self, step: u32, step_seconds: f64) -> Self {
        Self {
            start: self.time_at(step, step_seconds),
            step,
            ..*self
        }
    }

    /// The clock moved by `hours` at simulation step `step`, forwards or
    /// backwards, running on as before from there.
    #[must_use]
    pub fn scrolled(&self, step: u32, step_seconds: f64, hours: f64) -> Self {
        let here = self.at_step(step, step_seconds);
        Self {
            start: here.start.advanced(hours),
            ..here
        }
    }

    /// Number of steps from [`Self::step`] to `step`, negative before it.
    fn steps_to(&self, step: u32) -> f64 {
        #[expect(
            clippy::cast_possible_wrap,
            reason = "the difference of two wrapping step numbers is read as signed on purpose"
        )]
        let steps = step.wrapping_sub(self.step) as i32;
        f64::from(steps)
    }

    /// Writes the clock to a packet.
    pub fn encode(&self, writer: &mut ByteWriter) {
        writer.u16(u16::try_from(self.start.date.year).unwrap_or(u16::MAX));
        writer.u8(u8::try_from(self.start.date.month).unwrap_or(u8::MAX));
        writer.u8(u8::try_from(self.start.date.day).unwrap_or(u8::MAX));
        writer.u64(self.start.hour.to_bits());
        writer.u32(self.step);
        writer.f32(self.speed);
        writer.bool(self.frozen);
    }

    /// Reads a clock from a packet.
    ///
    /// # Errors
    ///
    /// Fails when the packet is too short, or holds a date, an hour or a
    /// speed a clock cannot be set to.
    pub fn decode(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        let date = CalendarDate {
            year: i32::from(reader.u16()?),
            month: u32::from(reader.u8()?),
            day: u32::from(reader.u8()?),
        };
        let hour = f64::from_bits(reader.u64()?);
        let step = reader.u32()?;
        let speed = reader.f32()?;
        let frozen = reader.bool()?;
        let setting = ClockSetting {
            date,
            hour,
            speed,
            frozen,
        };
        setting
            .validate()
            .map_err(|_| ByteError::Invalid("world clock"))?;
        Ok(Self::new(&setting, step))
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::bytes::{ByteReader, ByteWriter};

    use super::*;

    /// Duration of a step at 60 steps per second.
    const STEP_SECONDS: f64 = 1.0 / 60.0;
    /// Steps in a real hour at that rate.
    const STEPS_PER_HOUR: u32 = 216_000;

    fn date(year: i32, month: u32, day: u32) -> CalendarDate {
        CalendarDate { year, month, day }
    }

    fn setting(hour: f64, speed: f32, frozen: bool) -> ClockSetting {
        ClockSetting {
            date: date(2026, 12, 20),
            hour,
            speed,
            frozen,
        }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn the_hour_advances_at_its_speed() {
        let clock = WorldClock::new(&setting(14.0, 12.0, false), 100);
        assert_eq!(
            clock.time_at(100, STEP_SECONDS),
            setting(14.0, 12.0, false).time()
        );
        // A real hour later, twelve hours of the world have passed.
        let later = clock.time_at(100 + STEPS_PER_HOUR / 12, STEP_SECONDS);
        assert!(close(later.hour, 15.0), "{later:?}");
        let real_time = clock.time_after(SECONDS_PER_HOUR / 2.0);
        assert!(close(real_time.hour, 20.0), "{real_time:?}");
        let as_the_real_clock = WorldClock::new(&setting(14.0, 1.0, false), 0);
        assert!(close(
            as_the_real_clock.time_at(STEPS_PER_HOUR, STEP_SECONDS).hour,
            15.0
        ));
    }

    #[test]
    fn a_frozen_clock_or_one_at_speed_zero_stands_still() {
        for clock in [
            WorldClock::new(&setting(6.5, 12.0, true), 7),
            WorldClock::new(&setting(6.5, 0.0, false), 7),
        ] {
            assert!(close(
                clock.time_at(7 + STEPS_PER_HOUR, STEP_SECONDS).hour,
                6.5
            ));
            assert!(close(clock.time_after(-1000.0).hour, 6.5));
        }
    }

    #[test]
    fn the_hour_wraps_past_midnight_to_the_next_date_and_back() {
        let evening = WorldTime {
            date: date(2026, 12, 31),
            hour: 23.0,
        };
        let morning = evening.advanced(2.5);
        assert_eq!(morning.date, date(2027, 1, 1));
        assert!(close(morning.hour, 1.5));
        assert_eq!(morning.advanced(-2.5).date, date(2026, 12, 31));
        assert!(close(morning.advanced(-2.5).hour, 23.0));
        let three_days_on = evening.advanced(72.0);
        assert_eq!(three_days_on.date, date(2027, 1, 3));
        assert!(close(three_days_on.hour, 23.0));
        let midnight = evening.advanced(1.0);
        assert_eq!(midnight.date, date(2027, 1, 1));
        assert!(midnight.hour.abs() < 1e-9);
        assert_eq!(evening.advanced(f64::NAN), evening);

        let clock = WorldClock::new(&setting(22.0, 3600.0, false), 0);
        let next_day = clock.time_at(60 * 4, STEP_SECONDS);
        assert_eq!(next_day.date, date(2026, 12, 21));
        assert!(close(next_day.hour, 2.0), "{next_day:?}");
    }

    #[test]
    fn steps_before_the_reference_are_in_its_past_even_across_the_wrap() {
        let clock = WorldClock::new(&setting(1.0, 3600.0, false), 30);
        let before = clock.time_at(30_u32.wrapping_sub(120), STEP_SECONDS);
        assert_eq!(before.date, date(2026, 12, 19));
        assert!(close(before.hour, 23.0), "{before:?}");
        let wrapped = WorldClock::new(&setting(1.0, 3600.0, false), u32::MAX - 29);
        assert!(close(wrapped.time_at(30, STEP_SECONDS).hour, 2.0));
    }

    #[test]
    fn a_clock_referred_to_another_step_shows_the_same_moments() {
        let clock = WorldClock::new(&setting(9.0, 12.0, false), 1_000);
        let rebased = clock.at_step(50_000, STEP_SECONDS);
        assert_eq!(rebased.step, 50_000);
        for step in [0, 1_000, 49_999, 50_000, 900_000] {
            let (a, b) = (
                clock.time_at(step, STEP_SECONDS),
                rebased.time_at(step, STEP_SECONDS),
            );
            assert_eq!(a.date, b.date);
            assert!(close(a.hour, b.hour), "{a:?} {b:?}");
        }
        let scrolled = clock.scrolled(2_000, STEP_SECONDS, -10.0);
        let at = clock.time_at(2_000, STEP_SECONDS);
        assert!(close(scrolled.start.hour, at.advanced(-10.0).hour));
        assert_eq!(scrolled.step, 2_000);
        assert!((scrolled.speed - clock.speed).abs() < f32::EPSILON);
    }

    #[test]
    fn settings_out_of_range_are_refused_with_the_name_of_the_field() {
        assert!(setting(14.0, 12.0, false).validate().is_ok());
        let field = |setting: ClockSetting| setting.validate().map_err(|error| error.field);
        assert_eq!(field(setting(24.0, 12.0, false)), Err("clock.hour"));
        assert_eq!(field(setting(-0.5, 12.0, false)), Err("clock.hour"));
        assert_eq!(field(setting(f64::NAN, 12.0, false)), Err("clock.hour"));
        assert_eq!(field(setting(1.0, -1.0, false)), Err("clock.speed"));
        assert_eq!(
            field(setting(1.0, MAX_SPEED + 1.0, false)),
            Err("clock.speed")
        );
        assert_eq!(field(setting(1.0, f32::NAN, false)), Err("clock.speed"));
        let wrong_date = ClockSetting {
            date: date(2026, 2, 30),
            ..setting(1.0, 1.0, false)
        };
        assert_eq!(field(wrong_date), Err("clock.date"));
    }

    #[test]
    fn a_clock_is_read_back_as_it_was_written_and_nonsense_is_refused() {
        let clock = WorldClock::new(&setting(17.123_456_789, 12.0, true), 4_000_000_000);
        let mut writer = ByteWriter::new();
        clock.encode(&mut writer);
        let bytes = writer.into_bytes();
        let read = WorldClock::decode(&mut ByteReader::new(&bytes)).unwrap();
        assert_eq!(read, clock);

        let mut writer = ByteWriter::new();
        WorldClock {
            start: WorldTime {
                date: date(2026, 2, 30),
                hour: 1.0,
            },
            ..clock
        }
        .encode(&mut writer);
        let bytes = writer.into_bytes();
        assert!(WorldClock::decode(&mut ByteReader::new(&bytes)).is_err());
    }
}
