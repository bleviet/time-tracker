//! German public holidays per state, and working days.
//!
//! Behaves like the Python app's `CalendarService`, whose holidays come from the `holidays`
//! library. One change on purpose (quirk 18): English names come from a table here, not
//! from the OS locale.

mod rules;

use chrono::{Datelike, NaiveDate, Weekday};

use crate::i18n::Lang;

/// A German state, by its two-letter code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    BW,
    BY,
    BE,
    BB,
    HB,
    HH,
    HE,
    MV,
    NI,
    NW,
    RP,
    SL,
    SN,
    ST,
    SH,
    TH,
}

impl State {
    /// In the order of the settings dialog.
    pub const ALL: [State; 16] = {
        use State::*;
        [
            BW, BY, BE, BB, HB, HH, HE, MV, NI, NW, RP, SL, SN, ST, SH, TH,
        ]
    };

    pub fn code(self) -> &'static str {
        use State::*;
        match self {
            BW => "BW",
            BY => "BY",
            BE => "BE",
            BB => "BB",
            HB => "HB",
            HH => "HH",
            HE => "HE",
            MV => "MV",
            NI => "NI",
            NW => "NW",
            RP => "RP",
            SL => "SL",
            SN => "SN",
            ST => "ST",
            SH => "SH",
            TH => "TH",
        }
    }

    pub fn from_code(code: &str) -> Option<State> {
        State::ALL.into_iter().find(|state| state.code() == code)
    }
}

/// Which days count as working days in one state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Calendar {
    pub state: State,
    /// Holidays are days off.
    pub respect_holidays: bool,
    /// Saturdays and Sundays are days off.
    pub respect_weekends: bool,
}

impl Calendar {
    /// Holidays and weekends are days off.
    pub fn new(state: State) -> Calendar {
        Calendar {
            state,
            respect_holidays: true,
            respect_weekends: true,
        }
    }

    pub fn is_holiday(&self, date: NaiveDate) -> bool {
        rules::holidays_on(self.state, date).next().is_some()
    }

    /// The holiday's name, or `None` on other days. Two holidays on one date give both
    /// names, sorted and joined with `"; "`, as the `holidays` library does.
    pub fn holiday_name(&self, date: NaiveDate, lang: Lang) -> Option<String> {
        let mut names: Vec<&str> = rules::holidays_on(self.state, date)
            .map(|holiday| holiday.name(lang))
            .collect();
        names.sort_unstable();
        names.dedup();
        (!names.is_empty()).then(|| names.join("; "))
    }

    pub fn is_working_day(&self, date: NaiveDate) -> bool {
        !(self.respect_weekends && is_weekend(date)
            || self.respect_holidays && self.is_holiday(date))
    }

    /// Working days from `first` to `last`, both included.
    pub fn working_days_in_range(&self, first: NaiveDate, last: NaiveDate) -> usize {
        first
            .iter_days()
            .take_while(|day| *day <= last)
            .filter(|day| self.is_working_day(*day))
            .count()
    }
}

pub fn is_weekend(date: NaiveDate) -> bool {
    matches!(date.weekday(), Weekday::Sat | Weekday::Sun)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn names(state: State, day: &str) -> [Option<String>; 2] {
        let calendar = Calendar::new(state);
        Lang::ALL.map(|lang| calendar.holiday_name(date(day), lang))
    }

    #[test]
    fn state_codes_round_trip() {
        for state in State::ALL {
            assert_eq!(State::from_code(state.code()), Some(state));
        }
        assert_eq!(State::from_code("by"), None);
        assert_eq!(State::from_code("Augsburg"), None);
    }

    // Expected values in these tests come from the Python app's CalendarService with
    // holidays 0.89 under en_US.UTF-8, for dates the golden fixtures (2020 to 2035) miss.

    #[test]
    fn two_holidays_on_one_date_give_both_names_sorted() {
        assert_eq!(
            names(State::BY, "2008-05-01"),
            [
                Some("Ascension Day; Labor Day".to_owned()),
                Some("Christi Himmelfahrt; Erster Mai".to_owned()),
            ]
        );
    }

    #[test]
    fn the_same_holiday_from_two_rules_gives_one_name() {
        assert_eq!(
            names(State::BB, "2017-10-31"),
            [
                Some("Reformation Day".to_owned()),
                Some("Reformationstag".to_owned()),
            ]
        );
        assert!(Calendar::new(State::BY).is_holiday(date("2017-10-31")));
        assert!(!Calendar::new(State::BY).is_holiday(date("2018-10-31")));
    }

    #[test]
    fn holidays_exist_from_1991_to_2100_only() {
        let by = Calendar::new(State::BY);
        assert!(!by.is_holiday(date("1990-10-03")));
        assert!(by.is_holiday(date("1991-01-01")));
        assert!(by.is_holiday(date("2100-12-25")));
        assert!(!by.is_holiday(date("2101-01-01")));
        assert_eq!(by.holiday_name(date("1990-01-01"), Lang::De), None);
    }

    #[test]
    fn repentance_day_is_national_until_1994_then_saxony_only() {
        assert!(Calendar::new(State::BY).is_holiday(date("1994-11-16")));
        assert!(!Calendar::new(State::BY).is_holiday(date("1995-11-22")));
        assert!(Calendar::new(State::SN).is_holiday(date("1995-11-22")));
    }

    #[test]
    fn working_days_follow_the_two_switches() {
        // May 2026 in Bavaria: 21 weekdays, 31 days, holidays on Fri 1, Thu 14, Mon 25.
        let (first, last) = (date("2026-05-01"), date("2026-05-31"));
        let count = |respect_holidays, respect_weekends| {
            Calendar {
                state: State::BY,
                respect_holidays,
                respect_weekends,
            }
            .working_days_in_range(first, last)
        };
        assert_eq!(count(true, true), 18);
        assert_eq!(count(false, true), 21);
        assert_eq!(count(true, false), 28);
        assert_eq!(count(false, false), 31);
        let by = Calendar::new(State::BY);
        assert_eq!(by.working_days_in_range(last, first), 0);
        assert_eq!(by.working_days_in_range(first, first), 0);
        assert!(by.is_working_day(date("2026-05-04")));
    }

    /// The PR 3 perf check: everything the golden calendar fixtures hold, for 16 states and
    /// 2020 to 2035, must take under 50 ms. Run it in release:
    /// `cargo test -p tt-core --release -- --ignored --nocapture calendar_perf`
    #[test]
    #[ignore = "timing; run in release"]
    fn calendar_perf() {
        use std::hint::black_box;
        use std::time::Instant;

        let (first, last) = (date("2020-01-01"), date("2035-12-31"));
        let fixture_content = || {
            let mut holidays = 0;
            let mut working_days = 0;
            for state in State::ALL {
                let calendar = Calendar::new(state);
                for day in first.iter_days().take_while(|day| *day <= last) {
                    if calendar.is_holiday(day) {
                        holidays += 1;
                        for lang in Lang::ALL {
                            black_box(calendar.holiday_name(day, lang));
                        }
                    }
                }
                let month_starts = std::iter::successors(Some(first), |month| {
                    month.checked_add_months(chrono::Months::new(1))
                });
                for month in month_starts.take_while(|month| *month <= last) {
                    let month_last = month + chrono::Months::new(1) - chrono::Days::new(1);
                    for (respect_holidays, respect_weekends) in
                        [(true, true), (false, true), (true, false)]
                    {
                        let c = Calendar {
                            state,
                            respect_holidays,
                            respect_weekends,
                        };
                        working_days += c.working_days_in_range(month, month_last);
                    }
                }
            }
            (holidays, working_days)
        };

        let mut runs_ms: Vec<f64> = (0..20)
            .map(|_| {
                let start = Instant::now();
                let (holidays, _) = black_box(fixture_content());
                assert_eq!(holidays, 2784, "the fixtures list 2784 holidays");
                start.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        runs_ms.sort_by(f64::total_cmp);
        let median = (runs_ms[9] + runs_ms[10]) / 2.0;
        println!(
            "calendar_perf: 20 runs, min {:.2} ms, median {median:.2} ms, max {:.2} ms",
            runs_ms[0], runs_ms[19]
        );
        assert!(median < 50.0, "median {median:.2} ms is not under 50 ms");
    }
}
