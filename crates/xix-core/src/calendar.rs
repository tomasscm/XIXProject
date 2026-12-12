//! Simulation time: dates, cadences and staggered bins.
//!
//! One tick is one day. Systems declare a [`Cadence`]; the scheduler asks each
//! cadence whether it fires today. Staggered cadences spread their entities
//! over the period: each entity has a fixed bin, and one bin runs per day.

use std::fmt;

use chrono::{Datelike, Days, NaiveDate, Weekday};
use serde::{Deserialize, Serialize};

use crate::ids::EntityId;
use crate::rng::mix64;

/// A calendar day. A thin wrapper ("newtype") around `chrono::NaiveDate`, so
/// the rest of the code depends on our small API, not on all of chrono.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Date(NaiveDate);

#[derive(Debug, thiserror::Error)]
pub enum DateError {
    #[error("invalid date {0:?} (expected YYYY-MM-DD)")]
    Parse(String),
    #[error("date {year}-{month}-{day} does not exist")]
    Invalid { year: i32, month: u32, day: u32 },
}

impl Date {
    pub fn from_ymd(year: i32, month: u32, day: u32) -> Result<Self, DateError> {
        NaiveDate::from_ymd_opt(year, month, day)
            .map(Date)
            .ok_or(DateError::Invalid { year, month, day })
    }

    /// Parses an ISO date such as `1850-06-01`.
    pub fn parse(text: &str) -> Result<Self, DateError> {
        NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d")
            .map(Date)
            .map_err(|_| DateError::Parse(text.to_owned()))
    }

    /// The next day.
    pub fn next(self) -> Self {
        self.add_days(1)
    }

    pub fn add_days(self, days: u32) -> Self {
        Date(self.0 + Days::new(u64::from(days)))
    }

    /// Whole days from `earlier` to `self` (negative if `earlier` is later).
    pub fn days_since(self, earlier: Date) -> i64 {
        (self.0 - earlier.0).num_days()
    }

    /// Absolute day count (days since 1 January of year 1). Staggered bins and
    /// "every N days" cadences use it, so their phase does not depend on the
    /// scenario's start date.
    pub fn day_number(self) -> i32 {
        self.0.num_days_from_ce()
    }

    pub fn year(self) -> i32 {
        self.0.year()
    }
    pub fn month(self) -> u32 {
        self.0.month()
    }
    pub fn day(self) -> u32 {
        self.0.day()
    }

    /// The year as a fraction, e.g. 1850.41 for 1 June 1850. For plot axes.
    pub fn as_year_fraction(self) -> f64 {
        let days_in_year = if self.0.leap_year() { 366.0 } else { 365.0 };
        f64::from(self.year()) + f64::from(self.0.ordinal0()) / days_in_year
    }

    /// Long form for the UI, e.g. "Sat 1 June 1850".
    pub fn long(self) -> String {
        self.0.format("%a %-d %B %Y").to_string()
    }

    /// US federal election day: the Tuesday after the first Monday in November.
    pub fn us_election_day(year: i32) -> Self {
        let first_monday = NaiveDate::from_weekday_of_month_opt(year, 11, Weekday::Mon, 1)
            .expect("every November has a first Monday");
        Date(first_monday).next()
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.format("%Y-%m-%d"))
    }
}

// These two impls let serde read and write a `Date` as a "YYYY-MM-DD" string
// (see the `#[serde(try_from, into)]` attribute on the struct).
impl TryFrom<String> for Date {
    type Error = DateError;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        Date::parse(&text)
    }
}
impl From<Date> for String {
    fn from(date: Date) -> String {
        date.to_string()
    }
}

/// When a system runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cadence {
    /// Every day, all entities.
    Daily,
    /// Every `days` days (synchronous: all entities on the same day).
    Every { days: u32 },
    /// On a fixed day of every month (1–28, so it exists in every month).
    Monthly { day: u32 },
    /// On a fixed date every year (not 29 February).
    Yearly { month: u32, day: u32 },
    /// Every day, but each entity only once per `period` days, on the day of
    /// its bin. Spreads expensive work evenly and avoids everyone acting on
    /// the same day.
    Staggered { period: u32 },
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum CadenceError {
    #[error("period must be at least 1 day")]
    ZeroPeriod,
    #[error("monthly day {0} must be between 1 and 28")]
    MonthDay(u32),
    #[error("yearly date {month}-{day} is not valid in every year")]
    YearDate { month: u32, day: u32 },
}

impl Cadence {
    pub fn validate(self) -> Result<(), CadenceError> {
        match self {
            Cadence::Daily => Ok(()),
            Cadence::Every { days: 0 } | Cadence::Staggered { period: 0 } => {
                Err(CadenceError::ZeroPeriod)
            }
            Cadence::Every { .. } | Cadence::Staggered { .. } => Ok(()),
            Cadence::Monthly { day } if (1..=28).contains(&day) => Ok(()),
            Cadence::Monthly { day } => Err(CadenceError::MonthDay(day)),
            Cadence::Yearly { month, day } => {
                // 2001 is not a leap year, so 29 February fails here.
                if NaiveDate::from_ymd_opt(2001, month, day).is_some() {
                    Ok(())
                } else {
                    Err(CadenceError::YearDate { month, day })
                }
            }
        }
    }

    /// Does this cadence fire on `date`? If so, which entities run.
    pub fn fires(self, date: Date) -> Option<Bin> {
        // `rem_euclid` keeps the remainder non-negative (day numbers are i32).
        let dn = i64::from(date.day_number());
        match self {
            Cadence::Daily => Some(Bin::ALL),
            Cadence::Every { days } => (dn.rem_euclid(i64::from(days)) == 0).then_some(Bin::ALL),
            Cadence::Monthly { day } => (date.day() == day).then_some(Bin::ALL),
            Cadence::Yearly { month, day } => {
                (date.month() == month && date.day() == day).then_some(Bin::ALL)
            }
            Cadence::Staggered { period } => Some(Bin {
                index: dn.rem_euclid(i64::from(period)) as u32,
                period,
            }),
        }
    }
}

impl fmt::Display for Cadence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Cadence::Daily => write!(f, "daily"),
            Cadence::Every { days } => write!(f, "every {days} days"),
            Cadence::Monthly { day } => write!(f, "monthly, day {day}"),
            Cadence::Yearly { month, day } => write!(f, "yearly, {month:02}-{day:02}"),
            Cadence::Staggered { period } => write!(f, "staggered over {period} days"),
        }
    }
}

/// Which slice of the entities runs today. `period == 1` means all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bin {
    pub index: u32,
    pub period: u32,
}

impl Bin {
    pub const ALL: Bin = Bin {
        index: 0,
        period: 1,
    };

    /// Does `id` run today? Stable: an entity keeps its bin for life.
    pub fn contains(self, id: EntityId) -> bool {
        self.period == 1 || bin_of(id, self.period) == self.index
    }

    /// Days covered by one run (the period for staggered systems).
    pub fn days(self) -> u32 {
        self.period
    }
}

/// The bin of an entity for a staggered period. Hashing the id (rather than
/// `id % period`) keeps consecutive ids from landing in consecutive bins.
pub fn bin_of(id: EntityId, period: u32) -> u32 {
    const BIN_SALT: u64 = 0x5851_F42D_4C95_7F2D;
    (mix64(id.0 ^ BIN_SALT) % u64::from(period)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_parse_step_and_print() {
        let d = Date::parse("1850-06-01").unwrap();
        assert_eq!(d.to_string(), "1850-06-01");
        assert_eq!(d.next().to_string(), "1850-06-02");
        assert_eq!(d.add_days(30).to_string(), "1850-07-01");
        assert_eq!(d.add_days(30).days_since(d), 30);
        assert_eq!(d.long(), "Sat 1 June 1850");
        assert!(Date::parse("1850-02-30").is_err());
        assert!(Date::from_ymd(1850, 13, 1).is_err());
    }

    #[test]
    fn election_days() {
        // Known US election days.
        assert_eq!(Date::us_election_day(1852).to_string(), "1852-11-02");
        assert_eq!(Date::us_election_day(1860).to_string(), "1860-11-06");
        assert_eq!(Date::us_election_day(1896).to_string(), "1896-11-03");
    }

    #[test]
    fn cadences_validate() {
        assert!(Cadence::Monthly { day: 28 }.validate().is_ok());
        assert_eq!(
            Cadence::Monthly { day: 31 }.validate(),
            Err(CadenceError::MonthDay(31))
        );
        assert!(Cadence::Yearly { month: 2, day: 29 }.validate().is_err());
        assert!(Cadence::Staggered { period: 0 }.validate().is_err());
    }

    #[test]
    fn monthly_and_yearly_fire_on_their_day() {
        let start = Date::parse("1850-01-01").unwrap();
        let mut monthly = 0;
        let mut yearly = 0;
        for i in 0..365 {
            let d = start.add_days(i);
            monthly += Cadence::Monthly { day: 1 }.fires(d).is_some() as u32;
            yearly += Cadence::Yearly { month: 12, day: 31 }.fires(d).is_some() as u32;
        }
        assert_eq!(monthly, 12);
        assert_eq!(yearly, 1);
    }

    #[test]
    fn staggered_runs_every_entity_once_per_period() {
        let start = Date::parse("1850-06-01").unwrap();
        for period in [7, 30, 91] {
            let mut runs = vec![0u32; 1000];
            for day in 0..period {
                let bin = Cadence::Staggered { period }
                    .fires(start.add_days(day))
                    .unwrap();
                for (id, count) in runs.iter_mut().enumerate() {
                    *count += bin.contains(EntityId(id as u64)) as u32;
                }
            }
            assert!(runs.iter().all(|&c| c == 1), "period {period}");
        }
    }

    #[test]
    fn staggered_bins_are_roughly_even() {
        let mut sizes = [0u32; 30];
        for id in 0..30_000 {
            sizes[bin_of(EntityId(id), 30) as usize] += 1;
        }
        // Expected 1,000 per bin; allow ±15%.
        assert!(
            sizes.iter().all(|&n| (850..=1150).contains(&n)),
            "{sizes:?}"
        );
    }

    #[test]
    fn dates_round_trip_through_serde() {
        #[derive(Deserialize, Serialize)]
        struct S {
            d: Date,
        }
        let s: S = toml::from_str("d = \"1850-06-01\"").unwrap();
        assert_eq!(s.d, Date::parse("1850-06-01").unwrap());
        assert!(toml::from_str::<S>("d = \"June 1850\"").is_err());
    }
}
