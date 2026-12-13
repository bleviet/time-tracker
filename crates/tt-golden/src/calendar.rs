use std::iter::successors;

use chrono::{Datelike, Days, Months, NaiveDate};
use serde_json::{Map, Value, json};
use tt_core::calendar::{Calendar, State};
use tt_core::i18n::Lang;

use crate::Check;

/// For each state, over the fixture's period: every holiday with both names, and per month
/// the working days with the defaults, without holidays, and without weekends.
pub fn check(check: &mut Check) {
    for state in State::ALL {
        let rel = format!("calendar/{}.json", state.code());
        let actual = check.golden().fixture(&rel).map_or(Value::Null, |f| {
            let expected = f.json();
            let day = |key: &str| -> NaiveDate {
                let text = expected[key].as_str().unwrap_or_default();
                text.parse()
                    .unwrap_or_else(|e| panic!("{rel} {key} {text:?}: {e}"))
            };
            calendar(state, day("first_day"), day("last_day"))
        });
        check.value(&rel, &actual);
    }
}

fn calendar(state: State, first: NaiveDate, last: NaiveDate) -> Value {
    let calendar = Calendar::new(state);
    let holidays: Vec<Value> = first
        .iter_days()
        .take_while(|day| *day <= last)
        .filter(|day| calendar.is_holiday(*day))
        .map(|day| {
            json!({
                "date": day.to_string(),
                "name_de": calendar.holiday_name(day, Lang::De),
                "name_en": calendar.holiday_name(day, Lang::En),
            })
        })
        .collect();
    let no_holidays = Calendar {
        respect_holidays: false,
        ..calendar
    };
    let no_weekends = Calendar {
        respect_weekends: false,
        ..calendar
    };
    let months: Map<String, Value> = successors(first.with_day(1), |month| {
        month.checked_add_months(Months::new(1))
    })
    .take_while(|month| *month <= last)
    .map(|month| {
        let month_last = month + Months::new(1) - Days::new(1);
        let count = |c: Calendar| c.working_days_in_range(month, month_last);
        let counts = json!({
            "working_days": count(calendar),
            "working_days_respect_holidays_off": count(no_holidays),
            "working_days_respect_weekends_off": count(no_weekends),
        });
        (month.format("%Y-%m").to_string(), counts)
    })
    .collect();
    json!({
        "state": state.code(),
        "first_day": first.to_string(),
        "last_day": last.to_string(),
        "holidays": holidays,
        "months": months,
    })
}
