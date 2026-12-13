use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Datelike, Months, NaiveDate, Utc};
use chrono_tz::Tz;

use crate::days::day_bounds;

/// The calendar month a report covers (quirk 5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct YearMonth {
    first: NaiveDate,
}

impl YearMonth {
    pub fn new(year: i32, month: u32) -> Option<YearMonth> {
        NaiveDate::from_ymd_opt(year, month, 1).map(|first| YearMonth { first })
    }

    pub fn of(date: NaiveDate) -> YearMonth {
        YearMonth {
            first: date.with_day(1).expect("every month has a first day"),
        }
    }

    pub fn year(self) -> i32 {
        self.first.year()
    }

    pub fn month(self) -> u32 {
        self.first.month()
    }

    pub fn first_day(self) -> NaiveDate {
        self.first
    }

    pub fn last_day(self) -> NaiveDate {
        let next = self.first + Months::new(1);
        next.pred_opt().expect("a date before the next month")
    }

    /// Every day of the month, in order.
    pub fn days(self) -> impl Iterator<Item = NaiveDate> {
        let last = self.last_day();
        self.first.iter_days().take_while(move |day| *day <= last)
    }

    /// The instants from the first moment of the month to the first of the next, in `zone`.
    pub fn utc_range(self, zone: Tz) -> (DateTime<Utc>, DateTime<Utc>) {
        (
            day_bounds(self.first, zone).0,
            day_bounds(self.last_day(), zone).1,
        )
    }

    /// `MM.YYYY`, as the report window names the period.
    pub fn label(self) -> String {
        format!("{:02}.{}", self.month(), self.year())
    }
}

/// `YYYY-MM`.
impl fmt::Display for YearMonth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{:02}", self.year(), self.month())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeriodError(String);

impl fmt::Display for PeriodError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} is not a month: write YYYY-MM or MM.YYYY", self.0)
    }
}

impl std::error::Error for PeriodError {}

/// `YYYY-MM` or `MM.YYYY`, the two forms the Python report configuration took. Anything else
/// is an error, never a fallback to the current month.
impl FromStr for YearMonth {
    type Err = PeriodError;

    fn from_str(text: &str) -> Result<YearMonth, PeriodError> {
        let error = || PeriodError(text.to_owned());
        let (year, month) = match (text.split_once('-'), text.split_once('.')) {
            (Some((year, month)), None) => (year, month),
            (None, Some((month, year))) => (year, month),
            _ => return Err(error()),
        };
        let year = digits(year, 4).filter(|y| y.len() == 4).ok_or_else(error)?;
        let month = digits(month, 2).ok_or_else(error)?;
        YearMonth::new(
            year.parse().map_err(|_| error())?,
            month.parse().map_err(|_| error())?,
        )
        .ok_or_else(error)
    }
}

/// `part` when it is 1 to `max_len` ASCII digits.
fn digits(part: &str, max_len: usize) -> Option<&str> {
    (!part.is_empty() && part.len() <= max_len && part.bytes().all(|b| b.is_ascii_digit()))
        .then_some(part)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_python_forms_parse() {
        let march = YearMonth::new(2026, 3).unwrap();
        assert_eq!("2026-03".parse(), Ok(march));
        assert_eq!("03.2026".parse(), Ok(march));
        assert_eq!("2026-3".parse(), Ok(march));
        assert_eq!("3.2026".parse(), Ok(march));
    }

    #[test]
    fn anything_else_is_an_error() {
        for text in [
            "",
            "2026",
            "2026-13",
            "13.2026",
            "2026-00",
            "26-03",
            "2026/03",
            "2026-03-01",
            "03.2026.1",
            "März 2026",
            "2026-+3",
            " 2026-03",
        ] {
            assert!(text.parse::<YearMonth>().is_err(), "{text:?}");
        }
    }

    #[test]
    fn month_bounds_and_labels() {
        let feb = YearMonth::new(2028, 2).unwrap();
        assert_eq!(
            feb.last_day(),
            NaiveDate::from_ymd_opt(2028, 2, 29).unwrap()
        );
        assert_eq!(feb.days().count(), 29);
        assert_eq!(feb.label(), "02.2028");
        assert_eq!(feb.to_string(), "2028-02");
        let dec = YearMonth::of(NaiveDate::from_ymd_opt(2026, 12, 31).unwrap());
        assert_eq!(
            dec.last_day(),
            NaiveDate::from_ymd_opt(2026, 12, 31).unwrap()
        );
    }
}
