//! The history window: a month calendar colored by day status, the selected day's entries
//! and summary, the regulation warnings, and the changes the user makes there (manual entry,
//! edit, delete, day status cycle, undo).
//!
//! [`Model`] is the window's state without Slint: the month on screen, the selected day, the
//! month's day views, the undo stack, and the change that waits for an answer. Every change
//! is decided by `tt_core::history` and written through [`Store::apply`]; what the user has
//! to see comes back as a [`Reply`]. The free functions turn the day views into the texts the
//! window draws. `window.rs` fills the Slint components from them and wires the callbacks.

mod window;

#[cfg(feature = "dev-hooks")]
pub use window::dev;
pub use window::{Env, History, Msg, Out};

use chrono::{Datelike, Days, Months, NaiveDate, NaiveTime, Weekday};
use chrono_tz::Tz;
use tt_core::calendar::is_weekend;
use tt_core::days::day_bounds;
use tt_core::history::{
    DayStatus, DayView, HistoryContext, ManualEntry, Outcome, Prompt, PromptKind, Question,
    UndoRecord, cycle_day_status, day_views, delete_entry, duration_text, fetch_range, month_range,
    overtime_text, set_day_status, undo,
};
use tt_core::i18n::{Lang, tr, tr_args};
use tt_core::model::{EntryId, Preferences, Task, TimeEntry};
use tt_core::regulations::WorkRules;
use tt_core::reports::TimeOffKind;
use tt_store::{Result, Store};

/// Six weeks, Monday first: every month fits.
pub const GRID_DAYS: usize = 42;

/// The daily target the window offers, in hours, and its step.
pub const TARGET_HOURS: (f64, f64) = (1.0, 24.0);
pub const TARGET_STEP: f64 = 0.5;

/// What the history window judges days by.
pub fn context(
    prefs: &Preferences,
    zone: Tz,
    now: chrono::DateTime<chrono::Utc>,
    lang: Lang,
) -> HistoryContext {
    HistoryContext {
        zone,
        now,
        rules: WorkRules::from_prefs(prefs),
        lang,
    }
}

/// One square of the month grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub date: NaiveDate,
    /// Days of the months before and after show dimmed, without a status.
    pub in_month: bool,
    pub status: DayStatus,
    /// The holiday's name, shown while the pointer rests on the day.
    pub holiday: Option<String>,
    /// The day has a line in the regulation box.
    pub warning: bool,
    pub today: bool,
}

/// The six weeks around the month of `first`, from the views of its days.
pub fn month_grid(first: NaiveDate, views: &[DayView], today: NaiveDate) -> Vec<Cell> {
    let start = first - Days::new(u64::from(first.weekday().num_days_from_monday()));
    start
        .iter_days()
        .take(GRID_DAYS)
        .map(|date| {
            let view = views.iter().find(|v| v.date == date);
            Cell {
                date,
                in_month: date.year() == first.year() && date.month() == first.month(),
                status: view.map_or(DayStatus::Work, |v| v.status),
                holiday: view.and_then(|v| v.holiday.clone()),
                warning: view.is_some_and(|v| !v.check.violations.is_empty()),
                today: date == today,
            }
        })
        .collect()
}

/// One row of the day's table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub entry: EntryId,
    pub task: String,
    pub start: String,
    pub end: String,
    pub duration: String,
    pub notes: String,
}

/// The right side of the window and the regulation box for one day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayPanel {
    pub title: String,
    pub status: DayStatus,
    /// Why the day takes no absence: a holiday or a weekend.
    pub day_off: Option<String>,
    pub rows: Vec<Row>,
    /// Task and duration, longest first.
    pub summary: Vec<(String, String)>,
    pub total: String,
    /// Working time above the daily limit: the Total shows red.
    pub over_limit: bool,
    pub overtime: Option<String>,
    pub warnings: Vec<String>,
}

pub fn day_panel(view: &DayView, lang: Lang) -> DayPanel {
    let clock = |t: NaiveTime| t.format("%H:%M").to_string();
    DayPanel {
        title: long_date(view.date, lang),
        status: view.status,
        day_off: match &view.holiday {
            Some(name) => Some(tr_args(lang, "history.day_off_holiday", &[("name", name)])),
            None => is_weekend(view.date).then(|| tr(lang, "history.day_off_weekend").to_owned()),
        },
        rows: view
            .rows
            .iter()
            .map(|row| Row {
                entry: row.entry_id,
                task: row.task.clone(),
                start: clock(row.start),
                end: row
                    .end
                    .map_or_else(|| tr(lang, "history.active").to_owned(), clock),
                duration: duration_text(row.seconds),
                notes: row.notes.clone(),
            })
            .collect(),
        summary: view
            .summary
            .iter()
            .map(|t| (t.task.clone(), duration_text(t.seconds)))
            .collect(),
        total: duration_text(view.total()),
        over_limit: view.limit_exceeded(),
        overtime: view.overtime().map(overtime_text),
        warnings: view.check.violations.iter().map(|v| v.text(lang)).collect(),
    }
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

fn weekday_key(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "mon",
        Weekday::Tue => "tue",
        Weekday::Wed => "wed",
        Weekday::Thu => "thu",
        Weekday::Fri => "fri",
        Weekday::Sat => "sat",
        Weekday::Sun => "sun",
    }
}

fn month_name(date: NaiveDate, lang: Lang) -> String {
    tr(
        lang,
        &format!("month.long.{}", MONTHS[date.month0() as usize]),
    )
    .to_owned()
}

/// "Tuesday, March 3, 2026" or "Dienstag, 3. März 2026", as Qt's long date format wrote it.
pub fn long_date(date: NaiveDate, lang: Lang) -> String {
    let weekday = tr(
        lang,
        &format!("weekday.long.{}", weekday_key(date.weekday())),
    )
    .to_owned();
    tr_args(
        lang,
        "history.date_long",
        &[
            ("weekday", &weekday),
            ("day", &date.day()),
            ("month", &month_name(date, lang)),
            ("year", &date.year()),
        ],
    )
}

/// "March 2026".
pub fn month_title(first: NaiveDate, lang: Lang) -> String {
    format!("{} {}", month_name(first, lang), first.year())
}

/// The column heads of the grid, Monday first.
pub fn weekday_heads(lang: Lang) -> Vec<String> {
    [
        Weekday::Mon,
        Weekday::Tue,
        Weekday::Wed,
        Weekday::Thu,
        Weekday::Fri,
        Weekday::Sat,
        Weekday::Sun,
    ]
    .into_iter()
    .map(|day| tr(lang, &format!("weekday.short.{}", weekday_key(day))).to_owned())
    .collect()
}

/// The manual entry dialog's fields as typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Form {
    pub task: String,
    pub date: String,
    pub start: String,
    pub end: String,
    pub notes: String,
}

/// How the dialog writes a date: ISO in English, `DD.MM.YYYY` in German.
pub fn date_text(date: NaiveDate, lang: Lang) -> String {
    match lang {
        Lang::En => date.format("%Y-%m-%d").to_string(),
        Lang::De => date.format("%d.%m.%Y").to_string(),
    }
}

impl Form {
    /// The dialog for a new entry on `date`, from an hour ago to `now`, as Python filled it.
    pub fn new_entry(date: NaiveDate, now: NaiveTime, lang: Lang) -> Form {
        let clock = |t: NaiveTime| t.format("%H:%M").to_string();
        Form {
            task: String::new(),
            date: date_text(date, lang),
            start: clock(now - chrono::TimeDelta::hours(1)),
            end: clock(now),
            notes: String::new(),
        }
    }

    /// The dialog for `entry`. A running entry ends `now`.
    pub fn edit(entry: &TimeEntry, task: &str, ctx: &HistoryContext) -> Form {
        let local = |t: chrono::DateTime<chrono::Utc>| t.with_timezone(&ctx.zone);
        let start = local(entry.start);
        Form {
            task: task.to_owned(),
            date: date_text(start.date_naive(), ctx.lang),
            start: start.format("%H:%M").to_string(),
            end: local(entry.end.unwrap_or(ctx.now))
                .format("%H:%M")
                .to_string(),
            notes: entry.notes.clone().unwrap_or_default(),
        }
    }

    /// The entry the fields describe, or the message about the field that does not parse.
    /// Dates read as `YYYY-MM-DD` or `DD.MM.YYYY` in either language, times as `H:MM`.
    pub fn parse(&self, lang: Lang) -> std::result::Result<ManualEntry, Prompt> {
        let warning = |title: &str, text: String| Prompt {
            kind: PromptKind::Warning,
            title: tr(lang, title).to_owned(),
            text,
        };
        let text = self.date.trim();
        let date = NaiveDate::parse_from_str(text, "%Y-%m-%d")
            .or_else(|_| NaiveDate::parse_from_str(text, "%d.%m.%Y"))
            .map_err(|_| {
                let format = match lang {
                    Lang::En => "YYYY-MM-DD",
                    Lang::De => "TT.MM.JJJJ",
                };
                warning(
                    "manual_entry.invalid_date_title",
                    tr_args(
                        lang,
                        "manual_entry.invalid_date_msg",
                        &[("format", &format)],
                    ),
                )
            })?;
        let time = |text: &str| {
            NaiveTime::parse_from_str(text.trim(), "%H:%M").map_err(|_| {
                warning(
                    "manual_entry.invalid_time_title",
                    tr(lang, "manual_entry.invalid_time_msg_format").to_owned(),
                )
            })
        };
        Ok(ManualEntry {
            date,
            task_name: self.task.clone(),
            start: time(&self.start)?,
            end: time(&self.end)?,
            notes: self.notes.clone(),
        })
    }
}

/// A change to the entries, as the user asked for it.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Add(ManualEntry),
    Edit(EntryId, ManualEntry),
    Delete(EntryId),
    /// An absence on the day, or a work day for `None`.
    SetStatus(NaiveDate, Option<TimeOffKind>),
    Cycle(NaiveDate),
}

impl Change {
    /// Whether the change comes from the manual entry dialog, which closes once it applies.
    fn is_form(&self) -> bool {
        matches!(self, Change::Add(_) | Change::Edit(..))
    }
}

/// What the shell shows after a call into the [`Model`].
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Nothing,
    /// Entries changed: redraw, and reload the timer window's day.
    Changed,
    /// The manual entry dialog's change applied: as [`Reply::Changed`], and close the dialog.
    Saved,
    /// Nothing changed; show why.
    Message(Prompt),
    /// Ask; the answer goes to [`Model::answer`].
    Ask(Prompt),
    /// The change edits or deletes the running entry: stop the timer, then call
    /// [`Model::resume`], so the change applies to the closed entry and its undo puts back
    /// a closed entry.
    StopTimer,
}

#[derive(Clone, Debug, PartialEq)]
struct Pending {
    change: Change,
    /// The questions answered yes.
    confirmed: Vec<Question>,
    timer_stopped: bool,
}

/// The history window's state.
#[derive(Debug)]
pub struct Model {
    /// The first day of the month on screen.
    first: NaiveDate,
    selected: NaiveDate,
    tasks: Vec<Task>,
    /// Every entry that touches the month or the day before it.
    entries: Vec<TimeEntry>,
    views: Vec<DayView>,
    undo: Vec<UndoRecord>,
    pending: Option<Pending>,
}

impl Model {
    /// The window on the month of `date`, with `date` selected.
    pub fn open(date: NaiveDate, store: &Store, ctx: &HistoryContext) -> Result<Model> {
        let mut model = Model {
            first: first_of(date),
            selected: date,
            tasks: Vec::new(),
            entries: Vec::new(),
            views: Vec::new(),
            undo: Vec::new(),
            pending: None,
        };
        model.reload(store, ctx)?;
        Ok(model)
    }

    pub fn first(&self) -> NaiveDate {
        self.first
    }

    pub fn selected(&self) -> NaiveDate {
        self.selected
    }

    /// One view per day of the month on screen.
    pub fn views(&self) -> &[DayView] {
        &self.views
    }

    pub fn selected_view(&self) -> Option<&DayView> {
        self.views.iter().find(|v| v.date == self.selected)
    }

    /// Every task, archived ones included.
    pub fn tasks(&self) -> &[Task] {
        &self.tasks
    }

    pub fn entry(&self, id: EntryId) -> Option<&TimeEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn task_name(&self, entry: &TimeEntry) -> String {
        self.tasks
            .iter()
            .find(|t| t.id == entry.task_id)
            .map_or_else(|| format!("#{}", entry.task_id.0), |t| t.name.clone())
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether a question waits for its answer. New changes wait too.
    pub fn asking(&self) -> bool {
        self.pending.is_some()
    }

    /// Reads the month again: after the timer or another window wrote, or the rules changed.
    pub fn reload(&mut self, store: &Store, ctx: &HistoryContext) -> Result<()> {
        let (first, last) =
            month_range(self.first.year(), self.first.month()).expect("the first of a month");
        let (from, to) = fetch_range(first, last, ctx.zone);
        self.tasks = store.tasks().all()?;
        self.entries = store.entries().overlapping(from, to)?;
        self.views = day_views(first, last, &self.entries, &self.tasks, ctx);
        Ok(())
    }

    /// Selects `date`, showing its month.
    pub fn select(&mut self, date: NaiveDate, store: &Store, ctx: &HistoryContext) -> Result<()> {
        self.selected = date;
        if first_of(date) != self.first {
            self.first = first_of(date);
            self.reload(store, ctx)?;
        }
        Ok(())
    }

    /// Shows the month `months` away and selects the same day there, or its last day.
    pub fn shift_month(&mut self, months: i32, store: &Store, ctx: &HistoryContext) -> Result<()> {
        let shift = Months::new(months.unsigned_abs());
        let first = if months < 0 {
            self.first.checked_sub_months(shift)
        } else {
            self.first.checked_add_months(shift)
        };
        let Some(first) = first else {
            return Ok(());
        };
        let (_, last) = month_range(first.year(), first.month()).expect("the first of a month");
        let day = first + Days::new(u64::from(self.selected.day0()));
        self.select(day.min(last), store, ctx)
    }

    /// Starts `change`. While a question waits, it is ignored.
    pub fn change(
        &mut self,
        change: Change,
        store: &mut Store,
        ctx: &HistoryContext,
    ) -> Result<Reply> {
        if self.pending.is_some() {
            return Ok(Reply::Nothing);
        }
        self.run(
            Pending {
                change,
                confirmed: Vec::new(),
                timer_stopped: false,
            },
            store,
            ctx,
        )
    }

    /// The answer to the question of the last [`Reply::Ask`].
    pub fn answer(&mut self, yes: bool, store: &mut Store, ctx: &HistoryContext) -> Result<Reply> {
        match self.pending.take() {
            Some(pending) if yes => self.run(pending, store, ctx),
            _ => Ok(Reply::Nothing),
        }
    }

    /// Runs the change of the last [`Reply::StopTimer`] again, now that the timer stopped.
    pub fn resume(&mut self, store: &mut Store, ctx: &HistoryContext) -> Result<Reply> {
        match self.pending.take() {
            Some(pending) => self.run(
                Pending {
                    timer_stopped: true,
                    ..pending
                },
                store,
                ctx,
            ),
            None => Ok(Reply::Nothing),
        }
    }

    /// Drops the change that waits, when the timer could not stop.
    pub fn cancel(&mut self) {
        self.pending = None;
    }

    /// Reverses the last change and shows its day.
    pub fn undo(&mut self, store: &mut Store, ctx: &HistoryContext) -> Result<Reply> {
        if self.pending.is_some() {
            return Ok(Reply::Nothing);
        }
        let Some(record) = self.undo.pop() else {
            return Ok(Reply::Nothing);
        };
        store.apply(&undo(&record))?;
        self.select(record.date, store, ctx)?;
        self.reload(store, ctx)?;
        Ok(Reply::Changed)
    }

    fn run(&mut self, pending: Pending, store: &mut Store, ctx: &HistoryContext) -> Result<Reply> {
        let tasks = store.tasks().all()?;
        let on = |date: NaiveDate| {
            let (from, to) = day_bounds(date, ctx.zone);
            store.entries().overlapping(from, to)
        };
        let confirmed = &pending.confirmed;
        let (outcome, target) = match &pending.change {
            Change::Add(form) => (form.decide(ctx, &tasks, &on(form.date)?, confirmed), None),
            Change::Edit(id, form) => {
                let Some(entry) = store.entries().get(*id)? else {
                    return self.vanished(store, ctx);
                };
                let outcome = form.decide_edit(&entry, ctx, &tasks, &on(form.date)?, confirmed);
                (outcome, Some(entry))
            }
            Change::Delete(id) => {
                let Some(entry) = store.entries().get(*id)? else {
                    return self.vanished(store, ctx);
                };
                (delete_entry(&entry, ctx, confirmed), Some(entry))
            }
            Change::SetStatus(date, absence) => (
                set_day_status(*date, *absence, ctx, &tasks, &on(*date)?, confirmed),
                None,
            ),
            Change::Cycle(date) => (
                cycle_day_status(*date, ctx, &tasks, &on(*date)?, confirmed),
                None,
            ),
        };
        match outcome {
            Outcome::Unchanged => Ok(Reply::Nothing),
            Outcome::Refused(refusal) => Ok(Reply::Message(refusal.prompt(ctx.lang))),
            Outcome::Ask(question) => {
                let prompt = question.prompt(ctx.lang);
                let mut pending = pending;
                pending.confirmed.push(question);
                self.pending = Some(pending);
                Ok(Reply::Ask(prompt))
            }
            Outcome::Apply(_)
                if !pending.timer_stopped && target.is_some_and(|e| e.is_running()) =>
            {
                self.pending = Some(pending);
                Ok(Reply::StopTimer)
            }
            Outcome::Apply(plan) => {
                let created = store.apply(&plan.changes)?;
                self.undo.push(plan.undo_record(&created));
                let shown = match &pending.change {
                    Change::Add(form) | Change::Edit(_, form) => form.date,
                    Change::Delete(_) | Change::SetStatus(..) | Change::Cycle(_) => self.selected,
                };
                self.select(shown, store, ctx)?;
                self.reload(store, ctx)?;
                Ok(if pending.change.is_form() {
                    Reply::Saved
                } else {
                    Reply::Changed
                })
            }
        }
    }

    /// The entry went away meanwhile (another window, an undo): show the month as it is.
    fn vanished(&mut self, store: &Store, ctx: &HistoryContext) -> Result<Reply> {
        self.reload(store, ctx)?;
        Ok(Reply::Changed)
    }
}

fn first_of(date: NaiveDate) -> NaiveDate {
    date.with_day(1).expect("every month has a first day")
}

/// A change to the regulation box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RuleEdit {
    /// One step up (`+1`) or down (`-1`).
    Target(i32),
    Limit(bool),
    Breaks(bool),
    Rest(bool),
}

/// The preferences after `edit`. The target stays within [`TARGET_HOURS`] on the half hour.
pub fn edit_rules(prefs: &Preferences, edit: RuleEdit) -> Preferences {
    let mut prefs = prefs.clone();
    match edit {
        RuleEdit::Target(steps) => {
            let half_hours = (prefs.work_hours_per_day / TARGET_STEP).round() + f64::from(steps);
            prefs.work_hours_per_day =
                (half_hours * TARGET_STEP).clamp(TARGET_HOURS.0, TARGET_HOURS.1);
        }
        RuleEdit::Limit(on) => prefs.enable_german_compliance = on,
        RuleEdit::Breaks(on) => prefs.check_breaks = on,
        RuleEdit::Rest(on) => prefs.check_rest_periods = on,
    }
    prefs
}

/// The daily target as Qt's spin box showed it: "7.50", "7,50".
pub fn target_text(hours: f64, lang: Lang) -> String {
    let text = format!("{hours:.2}");
    match lang {
        Lang::En => text,
        Lang::De => text.replace('.', ","),
    }
}

#[cfg(test)]
mod tests;
