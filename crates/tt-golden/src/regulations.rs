//! `regulations/`: the history window's view of every day of a month on the seed database.

use serde_json::{Map, Value, json};
use tt_core::history::{
    DayView, HistoryContext, day_views, duration_text, fetch_range, month_range, overtime_text,
};
use tt_core::i18n::{Lang, tr};
use tt_store::Store;

use crate::Check;
use crate::scratch::Scratch;
use crate::seed::Seed;

pub fn check(check: &mut Check) {
    let scratch = Scratch::new("regulations");
    let seed = Seed::open(check.golden(), &scratch);
    for fixture in check.golden().fixtures("regulations") {
        let month = fixture
            .rel
            .strip_prefix("regulations/daily_")
            .and_then(|rest| rest.strip_suffix(".json"))
            .unwrap_or_else(|| panic!("{} is not regulations/daily_YYYY-MM.json", fixture.rel));
        let actual = month_json(&seed.store, &seed.context, month);
        check.value(&fixture.rel, &actual);
    }
}

fn month_json(store: &Store, ctx: &HistoryContext, month: &str) -> Value {
    let (year, month) = month.split_once('-').expect("YYYY-MM");
    let (first, last) = month_range(year.parse().unwrap(), month.parse().unwrap())
        .unwrap_or_else(|| panic!("{year}-{month} is not a month"));
    let (from, to) = fetch_range(first, last, ctx.zone);
    let entries = store.entries().overlapping(from, to).unwrap();
    let tasks = store.tasks().all().unwrap();
    let days: Map<String, Value> = day_views(first, last, &entries, &tasks, ctx)
        .iter()
        .map(|view| (view.date.to_string(), day_json(view, ctx.lang)))
        .collect();
    Value::Object(days)
}

/// The keys `generate.py` `day_view` reads from the Python window.
fn day_json(view: &DayView, lang: Lang) -> Value {
    let clock = |t: chrono::NaiveTime| t.format("%H:%M").to_string();
    let violations: Vec<String> = view.check.violations.iter().map(|v| v.text(lang)).collect();
    json!({
        "weekday": view.date.format("%a").to_string(),
        "status": view.status.code(),
        "holiday": view.holiday,
        "entries": view.rows.iter().map(|row| json!([
            row.task,
            clock(row.start),
            row.end.map_or_else(|| tr(lang, "history.active").to_owned(), clock),
            duration_text(row.seconds),
            row.notes,
        ])).collect::<Vec<_>>(),
        "summary": view.summary.iter()
            .map(|total| json!([total.task, duration_text(total.seconds)]))
            .collect::<Vec<_>>(),
        "total": duration_text(view.total()),
        "overtime": view.overtime().map(overtime_text),
        "limit_exceeded": view.limit_exceeded(),
        "violations": violations,
        "calendar_violations": violations,
    })
}
