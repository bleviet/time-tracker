//! `history/`: the manual entry dialog and the day status steps with undo, run as the Rust
//! commands on a copy of the seed database, answering prompts as each fixture case says.

use std::path::Path;

use chrono::{NaiveDate, NaiveTime};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use tt_core::days::{day_bounds, segments};
use tt_core::history::{
    DayStatus, HistoryContext, ManualEntry, Outcome, Prompt, UndoRecord, day_status,
    set_day_status, undo,
};
use tt_core::model::TimeEntry;
use tt_core::reports::TimeOffKind;
use tt_store::Store;

use crate::Check;
use crate::scratch::Scratch;
use crate::seed::{Seed, local_now_text};
use crate::sqlite;

pub fn check(check: &mut Check) {
    manual_entries(check);
    day_status_steps(check);
}

fn cases(check: &Check, rel: &str) -> Vec<Value> {
    let fixture = check
        .golden()
        .fixture(rel)
        .map_or(Value::Null, |f| f.json());
    fixture.as_array().cloned().unwrap_or_default()
}

fn manual_entries(check: &mut Check) {
    let rel = "history/manual_entry.json";
    let scratch = Scratch::new("history-manual");
    let mut seed = Seed::open(check.golden(), &scratch);
    let results: Vec<Value> = cases(check, rel)
        .iter()
        .map(|result| {
            let case = &result["case"];
            let entry = ManualEntry {
                date: date(&case["date"]),
                task_name: text(&case["task"]).to_owned(),
                start: time(&case["start"]),
                end: time(&case["end"]),
                notes: case["notes"].as_str().unwrap_or_default().to_owned(),
            };
            let answer = case["confirm_new_task"].as_bool().unwrap_or(true);
            let before = rows(&seed.path);
            let messages = run(
                &mut seed,
                entry.date,
                answer,
                |ctx, entries, tasks, confirmed| entry.decide(ctx, tasks, entries, confirmed),
            );
            let mut result = changes(&before, &rows(&seed.path));
            result.insert("case".to_owned(), case.clone());
            result.insert("messages".to_owned(), Value::Array(messages.0));
            Value::Object(result)
        })
        .collect();
    check.value(rel, &Value::Array(results));
}

/// What the Python window's right-click made of a day: work, then vacation, then sickness,
/// then work again. The fixtures recorded those steps; the app sets a status directly.
pub fn next_absence(status: DayStatus) -> Option<TimeOffKind> {
    match status {
        DayStatus::Work | DayStatus::Holiday => Some(TimeOffKind::Vacation),
        DayStatus::Vacation => Some(TimeOffKind::Sickness),
        DayStatus::Sickness | DayStatus::TimeOff => None,
    }
}

fn day_status_steps(check: &mut Check) {
    let rel = "history/day_status.json";
    let scratch = Scratch::new("history-status");
    let mut seed = Seed::open(check.golden(), &scratch);
    let mut undo_stack: Vec<UndoRecord> = Vec::new();
    let results: Vec<Value> = cases(check, rel)
        .iter()
        .map(|result| {
            let step = &result["step"];
            let before = rows(&seed.path);
            let (messages, day) = match text(&step["action"]) {
                "cycle" => {
                    let day = date(&step["date"]);
                    let answer = step["answer"].as_str() != Some("no");
                    let (messages, undo) =
                        run(&mut seed, day, answer, |ctx, entries, tasks, confirmed| {
                            let parts = segments(entries, tasks, ctx.zone, ctx.now);
                            let next = next_absence(day_status(day, &parts, &ctx.rules.calendar));
                            set_day_status(day, next, ctx, tasks, entries, confirmed)
                        });
                    undo_stack.extend(undo);
                    (messages, day)
                }
                "undo" => {
                    let record = undo_stack.pop().expect("a change to undo");
                    seed.store.apply(&undo(&record)).expect("undo applies");
                    (Vec::new(), record.date)
                }
                other => panic!("unknown action {other}"),
            };
            let tasks = seed.store.tasks().all().unwrap();
            let entries = entries_on(&seed.store, day, &seed.context);
            let ctx = &seed.context;
            let status = day_status(
                day,
                &segments(&entries, &tasks, ctx.zone, ctx.now),
                &ctx.rules.calendar,
            );
            let mut result = changes(&before, &rows(&seed.path));
            result.insert("step".to_owned(), step.clone());
            result.insert("messages".to_owned(), Value::Array(messages));
            result.insert("status_after".to_owned(), status.code().into());
            Value::Object(result)
        })
        .collect();
    check.value(rel, &Value::Array(results));
}

/// Runs a command until it refuses or applies, recording each prompt. A question is answered
/// with `answer`: yes runs the command again with the question confirmed, no stops.
fn run(
    seed: &mut Seed,
    day: NaiveDate,
    answer: bool,
    decide: impl Fn(
        &HistoryContext,
        &[TimeEntry],
        &[tt_core::model::Task],
        &[tt_core::history::Question],
    ) -> Outcome,
) -> (Vec<Value>, Option<UndoRecord>) {
    let mut confirmed = Vec::new();
    let mut messages = Vec::new();
    loop {
        let tasks = seed.store.tasks().all().unwrap();
        let entries = entries_on(&seed.store, day, &seed.context);
        match decide(&seed.context, &entries, &tasks, &confirmed) {
            Outcome::Unchanged => return (messages, None),
            Outcome::Refused(refusal) => {
                messages.push(message(&refusal.prompt(seed.context.lang), &seed.context));
                return (messages, None);
            }
            Outcome::Ask(question) => {
                messages.push(message(&question.prompt(seed.context.lang), &seed.context));
                if !answer {
                    return (messages, None);
                }
                confirmed.push(question);
            }
            Outcome::Apply(plan) => {
                let created = seed.store.apply(&plan.changes).expect("changes apply");
                return (messages, Some(plan.undo_record(&created)));
            }
        }
    }
}

fn entries_on(store: &Store, day: NaiveDate, ctx: &HistoryContext) -> Vec<TimeEntry> {
    let (from, to) = day_bounds(day, ctx.zone);
    store.entries().overlapping(from, to).unwrap()
}

fn message(prompt: &Prompt, ctx: &HistoryContext) -> Value {
    json!({
        "at": local_now_text(ctx),
        "box": prompt.kind.code(),
        "kind": "message_box",
        "title": prompt.title,
        "text": prompt.text,
    })
}

/// Every row of `tasks` and `time_entries`, read through a second connection.
fn rows(path: &Path) -> Value {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    sqlite::tables(&conn).unwrap()
}

/// Rows added and removed per table, compared whole, as `generate.py` `changes` does.
fn changes(before: &Value, after: &Value) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    for table in ["tasks", "time_entries"] {
        let (old, new) = (rows_of(before, table), rows_of(after, table));
        let added: Vec<&Value> = new.iter().filter(|r| !old.contains(r)).collect();
        let removed: Vec<&Value> = old.iter().filter(|r| !new.contains(r)).collect();
        out.insert(format!("{table}_added"), json!(added));
        out.insert(format!("{table}_removed"), json!(removed));
    }
    out
}

fn rows_of<'v>(tables: &'v Value, table: &str) -> &'v [Value] {
    tables[table].as_array().map_or(&[], Vec::as_slice)
}

fn text(value: &Value) -> &str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("{value} is not text"))
}

fn date(value: &Value) -> NaiveDate {
    text(value)
        .parse()
        .unwrap_or_else(|e| panic!("{value}: {e}"))
}

fn time(value: &Value) -> NaiveTime {
    NaiveTime::parse_from_str(text(value), "%H:%M").unwrap_or_else(|e| panic!("{value}: {e}"))
}
