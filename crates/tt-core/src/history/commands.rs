use std::collections::HashMap;

use chrono::{Datelike, NaiveDate, NaiveTime, TimeDelta, Weekday};

use super::view::{DayStatus, HistoryContext, day_status};
use crate::calendar::is_weekend;
use crate::days::{day_bounds, segments};
use crate::i18n::{Lang, tr, tr_args};
use crate::model::{
    ChangeSet, EntryDraft, EntryEdit, EntryId, NewTask, Task, TaskChoice, TaskId, TaskKind,
    TimeEntry, local_to_utc, names_match,
};
use crate::reports::TimeOffKind;

/// What a history command decided.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// The data already is as asked. Show nothing.
    Unchanged,
    /// Nothing changes. Show the reason.
    Refused(Refusal),
    /// Ask the user. On yes, run the command again with the question in `confirmed`. On no,
    /// nothing changes.
    Ask(Question),
    /// Apply these changes.
    Apply(Plan),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub changes: ChangeSet,
    /// The undo record without the ids of the entries the change creates.
    undo: UndoRecord,
}

impl Plan {
    /// What reverses this plan, for Ctrl+Z, once the store applied it and returned the
    /// entries it created.
    pub fn undo_record(&self, created: &[TimeEntry]) -> UndoRecord {
        UndoRecord {
            created: created.iter().map(|e| e.id).collect(),
            ..self.undo.clone()
        }
    }
}

/// What one change did, so [`undo`] can reverse it.
#[derive(Clone, Debug, PartialEq)]
pub struct UndoRecord {
    /// The day the change was made on.
    pub date: NaiveDate,
    /// The entries the change deleted or edited, as they were before.
    pub before: Vec<TimeEntry>,
    /// The entries the change created.
    pub created: Vec<EntryId>,
}

impl UndoRecord {
    fn of(date: NaiveDate, before: Vec<TimeEntry>) -> UndoRecord {
        UndoRecord {
            date,
            before,
            created: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    CreateTask {
        name: String,
    },
    /// The name belongs to an archived task (quirk 21).
    RestoreTask {
        task: TaskId,
        name: String,
    },
    /// Work entries on the day would give way to vacation or sickness.
    ReplaceWork {
        date: NaiveDate,
        status: DayStatus,
    },
    /// The day's vacation or sickness entries would be deleted.
    ClearStatus {
        date: NaiveDate,
        status: DayStatus,
    },
    DeleteEntry {
        entry: EntryId,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Manual work entries are not allowed on holidays and Sundays. `holiday` is the
    /// holiday's name, `None` on a Sunday.
    WorkOnDayOff {
        holiday: Option<String>,
    },
    EndNotAfterStart,
    InFuture,
    EmptyTaskName,
    Overlap,
    /// Vacation and sickness cannot be set on holidays and weekends. `holiday` is the
    /// holiday's name, `None` on a weekend.
    StatusOnDayOff {
        holiday: Option<String>,
    },
}

/// How a prompt looks: the kind of message box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptKind {
    Question,
    Information,
    Warning,
    Critical,
}

impl PromptKind {
    pub fn code(self) -> &'static str {
        match self {
            PromptKind::Question => "question",
            PromptKind::Information => "information",
            PromptKind::Warning => "warning",
            PromptKind::Critical => "critical",
        }
    }
}

/// A message box as the user sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub kind: PromptKind,
    pub title: String,
    pub text: String,
}

impl Question {
    pub fn prompt(&self, lang: Lang) -> Prompt {
        let (title, text) = match self {
            Question::CreateTask { name } => (
                tr(lang, "manual_entry.create_task_title"),
                tr_args(lang, "manual_entry.create_task_msg", &[("name", name)]),
            ),
            Question::RestoreTask { name, .. } => (
                tr(lang, "task.restore_title"),
                tr_args(lang, "task.restore_message", &[("name", name)]),
            ),
            Question::ReplaceWork { date, status } => (
                tr(lang, "history.confirm_overwrite_title"),
                tr_args(
                    lang,
                    "history.confirm_overwrite_msg",
                    &[
                        ("date", &date_text(*date, lang)),
                        ("status", &status.name(lang)),
                    ],
                ),
            ),
            Question::ClearStatus { date, status } => (
                tr(lang, "history.confirm_clear_title"),
                tr_args(
                    lang,
                    "history.confirm_clear_msg",
                    &[
                        ("date", &date_text(*date, lang)),
                        ("status", &status.name(lang)),
                    ],
                ),
            ),
            Question::DeleteEntry { .. } => (
                tr(lang, "action.delete"),
                tr(lang, "history.delete_confirm").to_owned(),
            ),
        };
        Prompt {
            kind: PromptKind::Question,
            title: title.to_owned(),
            text,
        }
    }
}

impl Refusal {
    pub fn prompt(&self, lang: Lang) -> Prompt {
        let warning = |title: &str, text: String| Prompt {
            kind: PromptKind::Warning,
            title: tr(lang, title).to_owned(),
            text,
        };
        let invalid_time =
            |key: &str| warning("manual_entry.invalid_time_title", tr(lang, key).to_owned());
        match self {
            Refusal::WorkOnDayOff { holiday } => warning(
                "manual_entry.day_off_title",
                match holiday {
                    Some(name) => tr_args(lang, "manual_entry.holiday_msg", &[("name", name)]),
                    None => tr(lang, "manual_entry.sunday_msg").to_owned(),
                },
            ),
            Refusal::EndNotAfterStart => invalid_time("manual_entry.invalid_time_msg_order"),
            Refusal::InFuture => invalid_time("manual_entry.invalid_time_msg_future"),
            Refusal::EmptyTaskName => warning(
                "manual_entry.invalid_task_title",
                tr(lang, "manual_entry.invalid_task_msg").to_owned(),
            ),
            Refusal::Overlap => Prompt {
                kind: PromptKind::Critical,
                title: tr(lang, "error").to_owned(),
                text: tr(lang, "manual_entry.overlap_msg").to_owned(),
            },
            Refusal::StatusOnDayOff { holiday } => Prompt {
                kind: PromptKind::Information,
                title: tr(lang, "history.cannot_change_status_title").to_owned(),
                text: match holiday {
                    Some(name) => tr_args(lang, "history.status_holiday_msg", &[("name", name)]),
                    None => tr(lang, "history.status_weekend_msg").to_owned(),
                },
            },
        }
    }
}

/// A date in a question: ISO in English, as the Python app wrote it, and `DD.MM.YYYY` in German.
fn date_text(date: NaiveDate, lang: Lang) -> String {
    match lang {
        Lang::En => date.format("%Y-%m-%d").to_string(),
        Lang::De => date.format("%d.%m.%Y").to_string(),
    }
}

/// What the manual entry dialog holds when the user presses OK.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManualEntry {
    pub date: NaiveDate,
    pub task_name: String,
    pub start: NaiveTime,
    pub end: NaiveTime,
    pub notes: String,
}

impl ManualEntry {
    /// Checks the entry and plans the new rows. `entries` must hold every entry that touches
    /// the entry's date, and `tasks` every task, archived ones included.
    pub fn decide(
        &self,
        ctx: &HistoryContext,
        tasks: &[Task],
        entries: &[TimeEntry],
        confirmed: &[Question],
    ) -> Outcome {
        self.plan(None, ctx, tasks, entries, confirmed)
    }

    /// Checks these values for `entry` as [`ManualEntry::decide`] checks a new entry, with
    /// `entry` itself left out of the overlap check, and plans the change in place. `entries`
    /// must hold every entry that touches the new date. A running entry ends here, so stop
    /// the timer first.
    pub fn decide_edit(
        &self,
        entry: &TimeEntry,
        ctx: &HistoryContext,
        tasks: &[Task],
        entries: &[TimeEntry],
        confirmed: &[Question],
    ) -> Outcome {
        self.plan(Some(entry), ctx, tasks, entries, confirmed)
    }

    fn plan(
        &self,
        editing: Option<&TimeEntry>,
        ctx: &HistoryContext,
        tasks: &[Task],
        entries: &[TimeEntry],
        confirmed: &[Question],
    ) -> Outcome {
        if let Some(refusal) = refuse_work_on(self.date, ctx) {
            return Outcome::Refused(refusal);
        }
        if self.start >= self.end {
            return Outcome::Refused(Refusal::EndNotAfterStart);
        }
        let start = local_to_utc(self.date.and_time(self.start), ctx.zone);
        let end = local_to_utc(self.date.and_time(self.end), ctx.zone);
        if end > ctx.now {
            return Outcome::Refused(Refusal::InFuture);
        }
        let name = self.task_name.trim();
        if name.is_empty() {
            return Outcome::Refused(Refusal::EmptyTaskName);
        }
        // A running entry lasts until further notice.
        if entries
            .iter()
            .filter(|e| editing.is_none_or(|old| old.id != e.id))
            .any(|e| e.start < end && e.end.is_none_or(|e_end| e_end > start))
        {
            return Outcome::Refused(Refusal::Overlap);
        }
        let task = match find_task(tasks, |t| names_match(&t.name, name)) {
            Found::Active(id) => TaskChoice::Existing(id),
            Found::Archived(task) => {
                let question = Question::RestoreTask {
                    task: task.id,
                    name: task.name.clone(),
                };
                if !confirmed.contains(&question) {
                    return Outcome::Ask(question);
                }
                TaskChoice::Restore(task.id)
            }
            Found::None => {
                let question = Question::CreateTask {
                    name: name.to_owned(),
                };
                if !confirmed.contains(&question) {
                    return Outcome::Ask(question);
                }
                TaskChoice::Create(NewTask::new(name, ctx.now))
            }
        };
        // A time skipped by the spring DST switch can put the end first.
        let duration_seconds = (end - start).num_seconds().max(0);
        let notes = Some(self.notes.clone());
        Outcome::Apply(match editing {
            None => Plan {
                changes: ChangeSet {
                    create_entries: vec![EntryDraft {
                        task,
                        start,
                        end,
                        duration_seconds,
                        notes,
                        created_at: ctx.now,
                    }],
                    ..ChangeSet::default()
                },
                undo: UndoRecord::of(self.date, Vec::new()),
            },
            Some(old) => Plan {
                changes: ChangeSet {
                    edit_entries: vec![EntryEdit {
                        id: old.id,
                        task,
                        start,
                        end,
                        duration_seconds,
                        notes,
                    }],
                    ..ChangeSet::default()
                },
                undo: UndoRecord::of(local_date(old, ctx), vec![old.clone()]),
            },
        })
    }
}

/// Why no work can be booked on `date`, if it is a holiday or a Sunday: the first check of a
/// manual entry, which the window also makes before it opens the dialog.
pub fn refuse_work_on(date: NaiveDate, ctx: &HistoryContext) -> Option<Refusal> {
    let calendar = &ctx.rules.calendar;
    (calendar.is_holiday(date) || date.weekday() == Weekday::Sun).then(|| Refusal::WorkOnDayOff {
        holiday: calendar.holiday_name(date, ctx.lang),
    })
}

/// Deletes `entry` from the day's table, after asking: the whole entry, both parts of one
/// across midnight. Stop the timer first when it runs, so the undo puts back a closed entry.
pub fn delete_entry(entry: &TimeEntry, ctx: &HistoryContext, confirmed: &[Question]) -> Outcome {
    let question = Question::DeleteEntry { entry: entry.id };
    if !confirmed.contains(&question) {
        return Outcome::Ask(question);
    }
    Outcome::Apply(Plan {
        changes: ChangeSet {
            delete_entries: vec![entry.id],
            ..ChangeSet::default()
        },
        undo: UndoRecord::of(local_date(entry, ctx), vec![entry.clone()]),
    })
}

/// The local date an entry starts on.
fn local_date(entry: &TimeEntry, ctx: &HistoryContext) -> NaiveDate {
    entry.start.with_timezone(&ctx.zone).date_naive()
}

enum Found<'t> {
    Active(TaskId),
    Archived(&'t Task),
    None,
}

/// The first active task that matches, else the first archived one, by id.
fn find_task<'t>(tasks: &'t [Task], matches: impl Fn(&Task) -> bool) -> Found<'t> {
    let mut candidates: Vec<&Task> = tasks.iter().filter(|t| matches(t)).collect();
    candidates.sort_by_key(|t| (t.is_archived(), t.id));
    match candidates.first() {
        Some(task) if !task.is_archived() => Found::Active(task.id),
        Some(task) => Found::Archived(task),
        None => Found::None,
    }
}

/// The closed entries that lie wholly on `date`. Day status changes replace these.
/// An entry across midnight, or one still running, stays: part of it belongs elsewhere.
fn entries_within(date: NaiveDate, ctx: &HistoryContext, entries: &[TimeEntry]) -> Vec<TimeEntry> {
    let (day_start, day_end) = day_bounds(date, ctx.zone);
    entries
        .iter()
        .filter(|e| e.start >= day_start && e.end.is_some_and(|end| end <= day_end))
        .cloned()
        .collect()
}

/// The right-click on a calendar day: work, then vacation, then sickness, then work again.
/// Arguments as for [`set_day_status`].
pub fn cycle_day_status(
    date: NaiveDate,
    ctx: &HistoryContext,
    tasks: &[Task],
    entries: &[TimeEntry],
    confirmed: &[Question],
) -> Outcome {
    let parts = segments(entries, tasks, ctx.zone, ctx.now);
    let next = match day_status(date, &parts, &ctx.rules.calendar) {
        DayStatus::Work | DayStatus::Holiday => Some(TimeOffKind::Vacation),
        DayStatus::Vacation => Some(TimeOffKind::Sickness),
        DayStatus::Sickness | DayStatus::TimeOff => None,
    };
    set_day_status(date, next, ctx, tasks, entries, confirmed)
}

/// Makes `date` a day of `absence`, or a work day for `None`. `entries` must hold every entry
/// that touches `date`, and `tasks` every task.
///
/// An absence replaces the day's entries, and asks first when work is among them. Going back
/// to a work day deletes the absence, after asking, and keeps the work.
pub fn set_day_status(
    date: NaiveDate,
    absence: Option<TimeOffKind>,
    ctx: &HistoryContext,
    tasks: &[Task],
    entries: &[TimeEntry],
    confirmed: &[Question],
) -> Outcome {
    let calendar = &ctx.rules.calendar;
    if calendar.is_holiday(date) || is_weekend(date) {
        return Outcome::Refused(Refusal::StatusOnDayOff {
            holiday: calendar.holiday_name(date, ctx.lang),
        });
    }
    let current = day_status(date, &segments(entries, tasks, ctx.zone, ctx.now), calendar);
    let next = DayStatus::from(absence);
    if next == current {
        return Outcome::Unchanged;
    }
    let kinds: HashMap<TaskId, TaskKind> = tasks.iter().map(|t| (t.id, t.kind)).collect();
    let is_absence = |e: &TimeEntry| {
        kinds
            .get(&e.task_id)
            .is_some_and(|kind| TimeOffKind::of(*kind).is_some())
    };
    let mut replaced = entries_within(date, ctx, entries);
    let question = match absence {
        None => {
            replaced.retain(is_absence);
            if replaced.is_empty() {
                return Outcome::Unchanged;
            }
            Some(Question::ClearStatus {
                date,
                status: current,
            })
        }
        Some(_) if !replaced.iter().all(is_absence) => {
            Some(Question::ReplaceWork { date, status: next })
        }
        Some(_) => None,
    };
    if let Some(question) = question.filter(|q| !confirmed.contains(q)) {
        return Outcome::Ask(question);
    }
    let create_entries = absence
        .map(|absence| {
            let kind = absence.task_kind();
            let task = match find_task(tasks, |t| t.kind == kind) {
                Found::Active(id) => TaskChoice::Existing(id),
                Found::Archived(task) => TaskChoice::Restore(task.id),
                Found::None => TaskChoice::Create(NewTask {
                    kind,
                    ..NewTask::new(next.name(ctx.lang), ctx.now)
                }),
            };
            let start = local_to_utc(
                date.and_time(NaiveTime::from_hms_opt(9, 0, 0).expect("09:00")),
                ctx.zone,
            );
            let seconds = ctx.rules.target_seconds;
            EntryDraft {
                task,
                start,
                end: start + TimeDelta::seconds(seconds),
                duration_seconds: seconds,
                notes: Some(tr_args(
                    ctx.lang,
                    "history.auto_note",
                    &[("status", &next.name(ctx.lang))],
                )),
                created_at: ctx.now,
            }
        })
        .into_iter()
        .collect();
    Outcome::Apply(Plan {
        changes: ChangeSet {
            delete_entries: replaced.iter().map(|e| e.id).collect(),
            create_entries,
            ..ChangeSet::default()
        },
        undo: UndoRecord::of(date, replaced),
    })
}

/// Reverses the change of `record`: deletes the entries it created and puts back the ones it
/// deleted or edited, with their ids and every column. Entries the timer or a later change
/// wrote stay. Applying it twice gives the same rows.
pub fn undo(record: &UndoRecord) -> ChangeSet {
    ChangeSet {
        delete_entries: record
            .created
            .iter()
            .copied()
            .chain(record.before.iter().map(|e| e.id))
            .collect(),
        restore_entries: record.before.clone(),
        ..ChangeSet::default()
    }
}
