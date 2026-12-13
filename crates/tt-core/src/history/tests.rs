//! Cases the golden fixtures do not reach. The fixtures in `tests/golden/expected*/history`
//! and `regulations` cover the Python window's own cases.

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use chrono_tz::Europe::Berlin;

use super::*;
use crate::calendar::{Calendar, State};
use crate::i18n::Lang;
use crate::model::{
    ChangeSet, EntryId, Interruption, Task, TaskChoice, TaskId, TaskKind, TimeEntry, local_to_utc,
};
use crate::regulations::WorkRules;

fn at(text: &str) -> DateTime<Utc> {
    local_to_utc(
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap(),
        Berlin,
    )
}

fn date(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn time(text: &str) -> NaiveTime {
    NaiveTime::parse_from_str(text, "%H:%M").unwrap()
}

fn ctx(lang: Lang) -> HistoryContext {
    HistoryContext {
        zone: Berlin,
        now: at("2026-10-30 17:00"),
        rules: WorkRules {
            calendar: Calendar::new(State::BY),
            target_seconds: 27_000,
            max_daily_seconds: 34_200,
            check_daily_limit: true,
            check_breaks: true,
            check_rest: false,
        },
        lang,
    }
}

fn task(id: i64, name: &str, kind: TaskKind, archived: bool) -> Task {
    Task {
        id: TaskId(id),
        name: name.to_owned(),
        description: None,
        kind,
        accounting_id: None,
        created_at: at("2026-01-01 00:00"),
        archived_at: archived.then(|| at("2026-02-01 00:00")),
    }
}

fn entry(id: i64, task: i64, start: &str, end: Option<&str>) -> TimeEntry {
    TimeEntry {
        id: EntryId(id),
        task_id: TaskId(task),
        start: at(start),
        end: end.map(at),
        duration_seconds: end.map_or(0, |end| (at(end) - at(start)).num_seconds()),
        interruption: Interruption::Uninterrupted,
        notes: Some(format!("note {id}")),
        created_at: at("2026-01-01 00:00"),
        heartbeat_at: None,
    }
}

fn manual(day: &str, name: &str, start: &str, end: &str) -> ManualEntry {
    ManualEntry {
        date: date(day),
        task_name: name.to_owned(),
        start: time(start),
        end: time(end),
        notes: String::new(),
    }
}

fn changes(outcome: Outcome) -> ChangeSet {
    match outcome {
        Outcome::Apply(plan) => plan.changes,
        other => panic!("expected changes, got {other:?}"),
    }
}

#[test]
fn a_running_entry_blocks_manual_entries_after_its_start() {
    let tasks = [task(1, "Dev", TaskKind::Work, false)];
    let entries = [entry(1, 1, "2026-10-30 13:00", None)];
    let decide = |start, end| {
        manual("2026-10-30", "Dev", start, end).decide(&ctx(Lang::En), &tasks, &entries, &[])
    };
    assert_eq!(decide("14:00", "15:00"), Outcome::Refused(Refusal::Overlap));
    assert!(matches!(decide("12:00", "13:00"), Outcome::Apply(_)));
}

#[test]
fn an_archived_name_offers_restore_and_an_active_namesake_wins() {
    let archived = [task(6, "Old Migration", TaskKind::Work, true)];
    let entry = manual("2026-03-13", " old migration ", "17:00", "18:00");
    let question = Question::RestoreTask {
        task: TaskId(6),
        name: "Old Migration".to_owned(),
    };
    assert_eq!(
        entry.decide(&ctx(Lang::En), &archived, &[], &[]),
        Outcome::Ask(question.clone())
    );
    let planned = changes(entry.decide(&ctx(Lang::En), &archived, &[], &[question]));
    assert_eq!(
        planned.create_entries[0].task,
        TaskChoice::Restore(TaskId(6))
    );

    let both = [
        archived[0].clone(),
        task(12, "OLD MIGRATION", TaskKind::Work, false),
    ];
    let planned = changes(entry.decide(&ctx(Lang::En), &both, &[], &[]));
    assert_eq!(
        planned.create_entries[0].task,
        TaskChoice::Existing(TaskId(12))
    );
}

#[test]
fn the_cycle_leaves_entries_that_cross_midnight() {
    let tasks = [
        task(1, "Dev", TaskKind::Work, false),
        task(8, "Vacation", TaskKind::Vacation, false),
    ];
    let entries = [
        entry(15, 1, "2026-03-05 22:00", Some("2026-03-06 01:30")),
        entry(16, 1, "2026-03-06 08:00", Some("2026-03-06 12:00")),
    ];
    let question = Question::ReplaceWork {
        date: date("2026-03-06"),
        status: DayStatus::Vacation,
    };
    let outcome = cycle_day_status(date("2026-03-06"), &ctx(Lang::En), &tasks, &entries, &[]);
    assert_eq!(outcome, Outcome::Ask(question.clone()));
    let Outcome::Apply(plan) = cycle_day_status(
        date("2026-03-06"),
        &ctx(Lang::En),
        &tasks,
        &entries,
        &[question],
    ) else {
        panic!("expected a plan");
    };
    assert_eq!(plan.changes.delete_entries, [EntryId(16)]);
    assert_eq!(plan.undo.unwrap().before, [entries[1].clone()]);
}

#[test]
fn going_to_sickness_asks_before_it_deletes_work() {
    let tasks = [
        task(1, "Dev", TaskKind::Work, false),
        task(8, "Vacation", TaskKind::Vacation, false),
        task(9, "Sickness", TaskKind::Sickness, false),
    ];
    let entries = [
        entry(22, 8, "2026-03-09 09:00", Some("2026-03-09 16:30")),
        entry(23, 1, "2026-03-09 17:30", Some("2026-03-09 18:00")),
    ];
    assert_eq!(
        cycle_day_status(date("2026-03-09"), &ctx(Lang::En), &tasks, &entries, &[]),
        Outcome::Ask(Question::ReplaceWork {
            date: date("2026-03-09"),
            status: DayStatus::Sickness
        })
    );
}

#[test]
fn the_cycle_restores_an_archived_vacation_task_or_creates_one_in_the_language() {
    let archived = [task(8, "Urlaub", TaskKind::Vacation, true)];
    let planned = changes(cycle_day_status(
        date("2026-03-12"),
        &ctx(Lang::En),
        &archived,
        &[],
        &[],
    ));
    assert_eq!(
        planned.create_entries[0].task,
        TaskChoice::Restore(TaskId(8))
    );

    let planned = changes(cycle_day_status(
        date("2026-03-12"),
        &ctx(Lang::De),
        &[],
        &[],
        &[],
    ));
    let draft = &planned.create_entries[0];
    let TaskChoice::Create(new) = &draft.task else {
        panic!("expected a new task, got {:?}", draft.task);
    };
    assert_eq!(
        (new.name.as_str(), new.kind),
        ("Urlaub", TaskKind::Vacation)
    );
    assert_eq!(draft.notes.as_deref(), Some("Automatisch erstellt: Urlaub"));
    assert_eq!(
        (draft.start, draft.end),
        (at("2026-03-12 09:00"), at("2026-03-12 16:30"))
    );
}

#[test]
fn undo_puts_the_day_back_and_twice_gives_the_same_rows() {
    let record = UndoRecord {
        date: date("2026-03-12"),
        before: vec![entry(25, 1, "2026-03-12 08:00", Some("2026-03-12 12:00"))],
    };
    let after_cycle = [entry(114, 8, "2026-03-12 09:00", Some("2026-03-12 16:30"))];
    let first = undo(&record, &ctx(Lang::En), &after_cycle);
    assert_eq!(first.delete_entries, [EntryId(114)]);
    assert_eq!(first.restore_entries, record.before);
    // Run again on the rows the first undo left: it deletes and restores the same entry.
    let second = undo(&record, &ctx(Lang::En), &record.before);
    assert_eq!(second.delete_entries, [EntryId(25)]);
    assert_eq!(second.restore_entries, record.before);
}

#[test]
fn time_off_is_its_own_status_and_clears_on_the_next_click() {
    let tasks = [task(3, "Gleitzeit", TaskKind::TimeOff, false)];
    let entries = [entry(1, 3, "2026-03-12 09:00", Some("2026-03-12 16:30"))];
    let views = day_views(
        date("2026-03-12"),
        date("2026-03-12"),
        &entries,
        &tasks,
        &ctx(Lang::En),
    );
    assert_eq!(views[0].status, DayStatus::TimeOff);
    assert_eq!(
        cycle_day_status(date("2026-03-12"), &ctx(Lang::En), &tasks, &entries, &[]),
        Outcome::Ask(Question::ClearStatus {
            date: date("2026-03-12"),
            status: DayStatus::TimeOff
        })
    );
}

#[test]
fn a_running_entry_from_yesterday_shows_on_both_days() {
    let tasks = [task(1, "Dev", TaskKind::Work, false)];
    let entries = [entry(1, 1, "2026-10-29 22:00", None)];
    let views = day_views(
        date("2026-10-29"),
        date("2026-10-30"),
        &entries,
        &tasks,
        &ctx(Lang::En),
    );
    let rows: Vec<(String, Option<String>, i64)> = views
        .iter()
        .flat_map(|v| &v.rows)
        .map(|r| {
            (
                r.start.format("%H:%M").to_string(),
                r.end.map(|t| t.format("%H:%M").to_string()),
                r.seconds,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("22:00".to_owned(), Some("00:00".to_owned()), 7_200),
            ("00:00".to_owned(), None, 17 * 3_600),
        ]
    );
}

#[test]
fn prompts_read_in_german() {
    let prompt = Question::ClearStatus {
        date: date("2026-03-12"),
        status: DayStatus::Sickness,
    }
    .prompt(Lang::De);
    assert_eq!(prompt.text, "Krankheit am 12.03.2026 entfernen?");
    let refusal = Refusal::WorkOnDayOff {
        holiday: Some("Karfreitag".to_owned()),
    }
    .prompt(Lang::De);
    assert_eq!(refusal.kind, PromptKind::Warning);
    assert!(
        refusal
            .text
            .starts_with("Dieser Tag ist ein Feiertag (Karfreitag).")
    );
}
