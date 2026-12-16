//! Cases the golden fixtures do not reach. The fixtures in `tests/golden/expected*/history`
//! and `regulations` cover the Python window's own cases.

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use chrono_tz::Europe::Berlin;

use super::*;
use crate::calendar::{Calendar, State};
use crate::i18n::Lang;
use crate::model::{
    ChangeSet, EntryEdit, EntryId, Interruption, Task, TaskChoice, TaskId, TaskKind, TimeEntry,
    local_to_utc,
};
use crate::regulations::WorkRules;
use crate::reports::TimeOffKind;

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
fn an_absence_leaves_entries_that_cross_midnight() {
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
    let outcome = set_day_status(
        date("2026-03-06"),
        Some(TimeOffKind::Vacation),
        &ctx(Lang::En),
        &tasks,
        &entries,
        &[],
    );
    assert_eq!(outcome, Outcome::Ask(question.clone()));
    let Outcome::Apply(plan) = set_day_status(
        date("2026-03-06"),
        Some(TimeOffKind::Vacation),
        &ctx(Lang::En),
        &tasks,
        &entries,
        &[question],
    ) else {
        panic!("expected a plan");
    };
    assert_eq!(plan.changes.delete_entries, [EntryId(16)]);
    assert_eq!(plan.undo_record(&[]).before, [entries[1].clone()]);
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
        set_day_status(
            date("2026-03-09"),
            Some(TimeOffKind::Sickness),
            &ctx(Lang::En),
            &tasks,
            &entries,
            &[]
        ),
        Outcome::Ask(Question::ReplaceWork {
            date: date("2026-03-09"),
            status: DayStatus::Sickness
        })
    );
}

#[test]
fn an_absence_restores_an_archived_task_or_creates_one_in_the_language() {
    let archived = [task(8, "Urlaub", TaskKind::Vacation, true)];
    let planned = changes(set_day_status(
        date("2026-03-12"),
        Some(TimeOffKind::Vacation),
        &ctx(Lang::En),
        &archived,
        &[],
        &[],
    ));
    assert_eq!(
        planned.create_entries[0].task,
        TaskChoice::Restore(TaskId(8))
    );

    let planned = changes(set_day_status(
        date("2026-03-12"),
        Some(TimeOffKind::Vacation),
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
fn undo_deletes_what_the_change_created_and_puts_back_what_it_removed() {
    let tasks = [
        task(1, "Dev", TaskKind::Work, false),
        task(8, "Vacation", TaskKind::Vacation, false),
    ];
    let work = entry(25, 1, "2026-03-12 08:00", Some("2026-03-12 12:00"));
    let question = Question::ReplaceWork {
        date: date("2026-03-12"),
        status: DayStatus::Vacation,
    };
    let Outcome::Apply(plan) = set_day_status(
        date("2026-03-12"),
        Some(TimeOffKind::Vacation),
        &ctx(Lang::En),
        &tasks,
        std::slice::from_ref(&work),
        &[question],
    ) else {
        panic!("expected a plan");
    };
    let vacation = entry(114, 8, "2026-03-12 09:00", Some("2026-03-12 16:30"));
    let record = plan.undo_record(std::slice::from_ref(&vacation));
    assert_eq!(record.date, date("2026-03-12"));
    let changes = undo(&record);
    // The entry it created goes; the one it deleted comes back, also when it is still there
    // because the undo ran before, so a second run gives the same rows.
    assert_eq!(changes.delete_entries, [EntryId(114), EntryId(25)]);
    assert_eq!(changes.restore_entries, [work]);
    assert!(changes.create_entries.is_empty() && changes.edit_entries.is_empty());
}

#[test]
fn an_edit_is_checked_like_a_new_entry_but_may_overlap_its_old_self() {
    let tasks = [
        task(1, "Dev", TaskKind::Work, false),
        task(6, "Old Migration", TaskKind::Work, true),
    ];
    let mut old = entry(30, 1, "2026-03-13 08:00", Some("2026-03-13 10:00"));
    old.interruption = Interruption::Handled;
    let next = entry(31, 1, "2026-03-13 10:00", Some("2026-03-13 12:00"));
    let entries = [old.clone(), next];
    let edit = |day: &str, name: &str, start: &str, end: &str| {
        manual(day, name, start, end).decide_edit(&old, &ctx(Lang::En), &tasks, &entries, &[])
    };

    let Outcome::Apply(plan) = edit("2026-03-13", "dev", "08:30", "10:00") else {
        panic!("an edit inside its own old time applies");
    };
    assert_eq!(
        plan.changes.edit_entries,
        [EntryEdit {
            id: EntryId(30),
            task: TaskChoice::Existing(TaskId(1)),
            start: at("2026-03-13 08:30"),
            end: at("2026-03-13 10:00"),
            duration_seconds: 5_400,
            notes: Some(String::new()),
        }]
    );
    assert!(plan.changes.create_entries.is_empty() && plan.changes.delete_entries.is_empty());
    let record = plan.undo_record(&[]);
    assert_eq!(
        (record.date, record.before),
        (date("2026-03-13"), vec![old.clone()])
    );

    assert_eq!(
        edit("2026-03-13", "Dev", "08:30", "10:30"),
        Outcome::Refused(Refusal::Overlap)
    );
    assert_eq!(
        edit("2026-03-15", "Dev", "08:00", "09:00"),
        Outcome::Refused(Refusal::WorkOnDayOff { holiday: None })
    );
    assert_eq!(
        edit("2026-03-13", "Dev", "10:00", "09:00"),
        Outcome::Refused(Refusal::EndNotAfterStart)
    );
    assert_eq!(
        edit("2026-10-30", "Dev", "16:00", "18:00"),
        Outcome::Refused(Refusal::InFuture)
    );
    assert_eq!(
        edit("2026-03-13", "  ", "08:00", "09:00"),
        Outcome::Refused(Refusal::EmptyTaskName)
    );
    assert_eq!(
        edit("2026-03-13", "Old Migration", "08:00", "09:00"),
        Outcome::Ask(Question::RestoreTask {
            task: TaskId(6),
            name: "Old Migration".to_owned()
        })
    );
    assert_eq!(
        edit("2026-03-13", "Workshop", "08:00", "09:00"),
        Outcome::Ask(Question::CreateTask {
            name: "Workshop".to_owned()
        })
    );
}

#[test]
fn moving_an_entry_to_another_day_undoes_on_its_old_day() {
    let tasks = [task(1, "Dev", TaskKind::Work, false)];
    let old = entry(30, 1, "2026-03-13 08:00", Some("2026-03-13 10:00"));
    let Outcome::Apply(plan) = manual("2026-03-16", "Dev", "08:00", "10:00").decide_edit(
        &old,
        &ctx(Lang::En),
        &tasks,
        &[],
        &[],
    ) else {
        panic!("expected a plan");
    };
    assert_eq!(plan.changes.edit_entries[0].start, at("2026-03-16 08:00"));
    let changes = undo(&plan.undo_record(&[]));
    assert_eq!(changes.delete_entries, [EntryId(30)]);
    assert_eq!(changes.restore_entries, [old]);
}

#[test]
fn a_delete_asks_first_and_takes_the_whole_entry() {
    let night = entry(15, 1, "2026-03-05 22:00", Some("2026-03-06 01:30"));
    let question = Question::DeleteEntry { entry: EntryId(15) };
    assert_eq!(
        delete_entry(&night, &ctx(Lang::En), &[]),
        Outcome::Ask(question.clone())
    );
    let prompt = question.prompt(Lang::En);
    assert_eq!(
        (prompt.kind, prompt.title.as_str(), prompt.text.as_str()),
        (
            PromptKind::Question,
            "Delete",
            "Are you sure you want to delete this entry?"
        )
    );
    let Outcome::Apply(plan) = delete_entry(&night, &ctx(Lang::En), &[question]) else {
        panic!("expected a plan");
    };
    assert_eq!(plan.changes.delete_entries, [EntryId(15)]);
    let record = plan.undo_record(&[]);
    assert_eq!(record.date, date("2026-03-05"));
    let changes = undo(&record);
    assert_eq!(changes.delete_entries, [EntryId(15)]);
    assert_eq!(changes.restore_entries, [night]);
}

#[test]
fn a_new_entry_undoes_by_deleting_it() {
    let tasks = [task(1, "Dev", TaskKind::Work, false)];
    let Outcome::Apply(plan) =
        manual("2026-03-13", "Dev", "17:00", "18:00").decide(&ctx(Lang::En), &tasks, &[], &[])
    else {
        panic!("expected a plan");
    };
    let created = entry(120, 1, "2026-03-13 17:00", Some("2026-03-13 18:00"));
    let changes = undo(&plan.undo_record(&[created]));
    assert_eq!(changes.delete_entries, [EntryId(120)]);
    assert!(changes.restore_entries.is_empty());
}

#[test]
fn time_off_is_its_own_status_and_clears_after_a_question() {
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
        set_day_status(
            date("2026-03-12"),
            None,
            &ctx(Lang::En),
            &tasks,
            &entries,
            &[]
        ),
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

const DAY: &str = "2026-03-12";

/// A task of each kind: 1 work, 7 time off, 8 vacation, 9 sickness.
fn one_task_per_kind() -> [Task; 4] {
    [
        task(1, "Dev", TaskKind::Work, false),
        task(7, "Gleitzeit", TaskKind::TimeOff, false),
        task(8, "Vacation", TaskKind::Vacation, false),
        task(9, "Sickness", TaskKind::Sickness, false),
    ]
}

fn set(entries: &[TimeEntry], absence: Option<TimeOffKind>, confirmed: &[Question]) -> Outcome {
    set_day_status(
        date(DAY),
        absence,
        &ctx(Lang::En),
        &one_task_per_kind(),
        entries,
        confirmed,
    )
}

#[test]
fn a_free_day_takes_each_absence_in_one_step() {
    for (kind, task) in [
        (TimeOffKind::Vacation, 8),
        (TimeOffKind::Sickness, 9),
        (TimeOffKind::Other, 7),
    ] {
        let planned = changes(set(&[], Some(kind), &[]));
        assert!(planned.delete_entries.is_empty());
        assert_eq!(planned.create_entries.len(), 1);
        let draft = &planned.create_entries[0];
        assert_eq!(draft.task, TaskChoice::Existing(TaskId(task)));
        assert_eq!(draft.duration_seconds, 27_000);
    }
}

#[test]
fn one_absence_replaces_another_without_a_question() {
    let time_off = entry(1, 7, "2026-03-12 09:00", Some("2026-03-12 16:30"));
    let planned = changes(set(&[time_off], Some(TimeOffKind::Sickness), &[]));
    assert_eq!(planned.delete_entries, [EntryId(1)]);
    assert_eq!(
        planned.create_entries[0].task,
        TaskChoice::Existing(TaskId(9))
    );
}

#[test]
fn the_status_a_day_already_has_changes_nothing() {
    let work = entry(1, 1, "2026-03-12 08:00", Some("2026-03-12 12:00"));
    let vacation = entry(2, 8, "2026-03-12 09:00", Some("2026-03-12 16:30"));
    assert_eq!(set(&[], None, &[]), Outcome::Unchanged);
    assert_eq!(set(&[work], None, &[]), Outcome::Unchanged);
    assert_eq!(
        set(&[vacation], Some(TimeOffKind::Vacation), &[]),
        Outcome::Unchanged
    );
}

#[test]
fn clearing_an_absence_keeps_the_work_of_the_day() {
    let work = entry(1, 1, "2026-03-12 08:00", Some("2026-03-12 12:00"));
    let sick = entry(2, 9, "2026-03-12 12:00", Some("2026-03-12 16:30"));
    let entries = [work, sick.clone()];
    let question = Question::ClearStatus {
        date: date(DAY),
        status: DayStatus::Sickness,
    };
    assert_eq!(set(&entries, None, &[]), Outcome::Ask(question.clone()));
    let Outcome::Apply(plan) = set(&entries, None, &[question]) else {
        panic!("expected a plan");
    };
    assert_eq!(plan.changes.delete_entries, [EntryId(2)]);
    assert!(plan.changes.create_entries.is_empty());
    assert_eq!(plan.undo_record(&[]).before, [sick]);
}
