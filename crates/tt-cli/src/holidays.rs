//! `tt-cli holidays --state BY --year 2027`: the state's holidays in that year with both
//! names, then each month's working days with the defaults, without holidays, and without
//! weekends. Tab-separated.

use std::fmt::Write;

use chrono::{Datelike, Days, Months, NaiveDate};
use tt_core::calendar::{Calendar, State};
use tt_core::i18n::Lang;

pub const USAGE: &str = "tt-cli holidays --state <BW|BY|BE|...> --year <1-9999>";

pub fn run(args: &[String]) -> Result<String, String> {
    let (state, year) = parse(args)?;
    let calendar = Calendar::new(state);
    let jan_1 = NaiveDate::from_ymd_opt(year, 1, 1).expect("years 1 to 9999 are valid");

    let mut out = String::from("date\tname_de\tname_en\n");
    for day in jan_1
        .iter_days()
        .take_while(|day| day.year() == year)
        .filter(|day| calendar.is_holiday(*day))
    {
        let name = |lang| calendar.holiday_name(day, lang).unwrap_or_default();
        writeln!(out, "{day}\t{}\t{}", name(Lang::De), name(Lang::En)).unwrap();
    }

    out.push_str("\nmonth\tworking_days\trespect_holidays_off\trespect_weekends_off\n");
    for first in (0..12).map(|n| jan_1 + Months::new(n)) {
        let last = first + Months::new(1) - Days::new(1);
        let count = |c: Calendar| c.working_days_in_range(first, last);
        let no_holidays = Calendar {
            respect_holidays: false,
            ..calendar
        };
        let no_weekends = Calendar {
            respect_weekends: false,
            ..calendar
        };
        writeln!(
            out,
            "{}\t{}\t{}\t{}",
            first.format("%Y-%m"),
            count(calendar),
            count(no_holidays),
            count(no_weekends)
        )
        .unwrap();
    }
    Ok(out)
}

fn parse(args: &[String]) -> Result<(State, i32), String> {
    let (mut state, mut year) = (None, None);
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--state" => {
                state = Some(State::from_code(value).ok_or(format!("unknown state {value:?}"))?);
            }
            "--year" => {
                year = Some(
                    value
                        .parse()
                        .ok()
                        .filter(|y| (1..=9999).contains(y))
                        .ok_or(format!("year {value:?} is not 1 to 9999"))?,
                );
            }
            _ => return Err(format!("unknown argument {flag:?}")),
        }
    }
    Ok((
        state.ok_or("--state is missing")?,
        year.ok_or("--year is missing")?,
    ))
}
