use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, Utc, Weekday};
use chrono_tz::Tz;

use super::config::{ReportOptions, TimeOffKind};
use super::period::YearMonth;
use crate::days::{DayTotals, segments};
use crate::i18n::{Lang, tr, tr_args};
use crate::model::{Accounting, AccountingId, Preferences, Task, TaskId, TaskKind, TimeEntry};
use crate::regulations::{DayBalance, WorkRules};

/// What a report is built from. `entries` must hold every entry that overlaps
/// [`YearMonth::utc_range`], and `tasks` every task, archived ones included (quirk 1).
#[derive(Clone, Copy, Debug)]
pub struct ReportInput<'a> {
    pub period: YearMonth,
    pub tasks: &'a [Task],
    pub entries: &'a [TimeEntry],
    /// Every profile; deleted ones do not book hours.
    pub accountings: &'a [Accounting],
    pub prefs: &'a Preferences,
    pub options: &'a ReportOptions,
    pub zone: Tz,
    pub now: DateTime<Utc>,
    pub lang: Lang,
}

/// The one model every report is written from.
#[derive(Clone, Debug, PartialEq)]
pub struct ReportData {
    pub period: YearMonth,
    pub lang: Lang,
    /// The accounting columns of the preferences.
    pub columns: Vec<String>,
    /// `max_daily_hours` when the daily limit is checked.
    pub daily_limit: Option<f64>,
    /// Every day of the month, in order.
    pub days: Vec<Day>,
    /// Rows whose hours make up Total Work: profiles, work without a profile, time off.
    pub counted: Vec<Row>,
    /// Breaks and excluded tasks: listed, never counted.
    pub not_counted: Vec<Row>,
    /// The dashboard's doughnut.
    pub slices: Vec<Slice>,
    /// The detailed CSV: one line per day part.
    pub lines: Vec<EntryLine>,
}

/// Seconds of time off by kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimeOff([i64; 3]);

impl TimeOff {
    pub fn get(&self, kind: TimeOffKind) -> i64 {
        self.0[kind.index()]
    }

    pub fn total(&self) -> i64 {
        self.0.iter().sum()
    }

    fn add(&mut self, kind: TimeOffKind, seconds: i64) {
        self.0[kind.index()] += seconds;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub date: NaiveDate,
    /// The holiday's name in the report's language.
    pub holiday: Option<String>,
    /// The working time the day asks for: zero on a weekend or holiday.
    pub target: i64,
    /// Working time.
    pub work: i64,
    /// Time off as recorded and configured.
    pub time_off: TimeOff,
    /// The part of the time off that counts: up to the target, sickness first.
    pub credited: TimeOff,
    /// Working time above `max_daily_hours`, when that limit is checked.
    pub over_limit: bool,
}

impl Day {
    fn balance(&self) -> DayBalance {
        DayBalance {
            totals: DayTotals {
                work: self.work,
                pause: 0,
                time_off: self.time_off.total(),
            },
            target: self.target,
        }
    }

    /// Seconds above the target, negative below it: the history window's day balance.
    pub fn overtime(&self) -> i64 {
        self.balance().overtime()
    }

    /// Total Work: working time plus credited time off.
    pub fn total(&self) -> i64 {
        self.target + self.overtime()
    }

    /// Saturday or Sunday, for the look of the Excel sheet.
    pub fn is_weekend(&self) -> bool {
        matches!(self.date.weekday(), Weekday::Sat | Weekday::Sun)
    }

    /// The time-off kind of most weight with time on the day.
    pub fn status(&self) -> Option<TimeOffKind> {
        TimeOffKind::ALL
            .into_iter()
            .find(|k| self.time_off.get(*k) > 0)
    }

    /// The time-off kind of most weight that the day credits.
    pub fn credited_status(&self) -> Option<TimeOffKind> {
        TimeOffKind::ALL
            .into_iter()
            .find(|k| self.credited.get(*k) > 0)
    }

    /// The Day Info text: the holiday first, else credited time off. Time off on a day
    /// without a target is not credited and is flagged (quirk 20).
    pub fn info(&self, lang: Lang) -> String {
        let status = self.status();
        let flag = status.filter(|_| self.target == 0).map(|kind| {
            tr_args(
                lang,
                "report.time_off_not_counted",
                &[("status", &tr(lang, kind.status_key()))],
            )
        });
        match (&self.holiday, flag) {
            (Some(name), flag) => {
                let holiday = format!("{}: {name}", tr(lang, "status.holiday"));
                match flag {
                    Some(flag) => format!("{holiday} ({flag})"),
                    None => holiday,
                }
            }
            (None, Some(flag)) => flag,
            (None, None) => status
                .map(|kind| tr(lang, kind.status_key()).to_owned())
                .unwrap_or_default(),
        }
    }
}

/// An accounting profile as a report merges it: by name and attributes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub attributes: BTreeMap<String, String>,
}

/// One row of the matrix: the tasks it covers and its seconds per day of the month.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Task names, sorted and joined with `", "`.
    pub tasks: String,
    pub profile: Option<Profile>,
    pub seconds: Vec<i64>,
    /// The kind of time off whose credited hours the row holds; `None` for a row of tasks.
    pub time_off: Option<TimeOffKind>,
}

impl Row {
    pub fn total(&self) -> i64 {
        self.seconds.iter().sum()
    }

    /// The doughnut slice a counted row's hours go to.
    pub fn slice_label(&self) -> SliceLabel {
        match (self.time_off, &self.profile) {
            (Some(kind), _) => SliceLabel::TimeOff(kind),
            (None, Some(profile)) => SliceLabel::Profile(profile.name.clone()),
            (None, None) => SliceLabel::NoAccounting,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SliceLabel {
    Profile(String),
    NoAccounting,
    TimeOff(TimeOffKind),
}

impl SliceLabel {
    pub fn text(&self, lang: Lang) -> String {
        match self {
            SliceLabel::Profile(name) => name.clone(),
            SliceLabel::NoAccounting => tr(lang, "report.dashboard.no_accounting").to_owned(),
            SliceLabel::TimeOff(kind) => tr(lang, kind.status_key()).to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slice {
    pub label: SliceLabel,
    pub seconds: i64,
}

/// The part of one entry on one day, for the detailed CSV.
#[derive(Clone, Debug, PartialEq)]
pub struct EntryLine {
    pub task: String,
    pub profile: Option<Profile>,
    /// Local time where the part starts.
    pub start: NaiveDateTime,
    pub seconds: i64,
    pub notes: String,
}

/// Where a task's hours go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bucket {
    Work,
    TimeOff(TimeOffKind),
    /// Breaks and excluded tasks.
    NotCounted,
}

impl ReportData {
    pub fn build(input: &ReportInput) -> ReportData {
        Builder::new(input).build()
    }

    /// Total Work of the month.
    pub fn total(&self) -> i64 {
        self.days.iter().map(Day::total).sum()
    }

    /// A Time Off series is drawn only in a month with credited other time off.
    pub fn has_other_time_off(&self) -> bool {
        self.days
            .iter()
            .any(|d| d.credited.get(TimeOffKind::Other) > 0)
    }
}

struct Builder<'a> {
    input: &'a ReportInput<'a>,
    dates: Vec<NaiveDate>,
    /// Tasks by id.
    tasks: Vec<&'a Task>,
    profiles: HashMap<AccountingId, Profile>,
    /// Seconds per task per day of the month.
    seconds: HashMap<TaskId, Vec<i64>>,
}

impl<'a> Builder<'a> {
    fn new(input: &'a ReportInput<'a>) -> Builder<'a> {
        let dates: Vec<NaiveDate> = input.period.days().collect();
        let mut tasks: Vec<&Task> = input.tasks.iter().collect();
        tasks.sort_by_key(|t| t.id);
        let profiles = input
            .accountings
            .iter()
            .filter(|a| a.is_active)
            .map(|a| {
                let profile = Profile {
                    name: a.name.clone(),
                    attributes: a.attributes.clone(),
                };
                (a.id, profile)
            })
            .collect();
        let first = input.period.first_day();
        let mut seconds: HashMap<TaskId, Vec<i64>> = HashMap::new();
        for segment in segments(input.entries, input.tasks, input.zone, input.now) {
            if YearMonth::of(segment.date) == input.period {
                let day = (segment.date - first).num_days() as usize;
                seconds
                    .entry(segment.task_id)
                    .or_insert_with(|| vec![0; dates.len()])[day] += segment.seconds;
            }
        }
        Builder {
            input,
            dates,
            tasks,
            profiles,
            seconds,
        }
    }

    fn bucket(&self, task: &Task) -> Bucket {
        if self.input.options.excluded.contains(&task.id) {
            return Bucket::NotCounted;
        }
        match (task.kind, TimeOffKind::of(task.kind)) {
            (TaskKind::Pause, _) => Bucket::NotCounted,
            (_, Some(kind)) => Bucket::TimeOff(kind),
            (_, None) => Bucket::Work,
        }
    }

    fn task_seconds(&self, task: TaskId, day: usize) -> i64 {
        self.seconds.get(&task).map_or(0, |s| s[day])
    }

    fn in_month(&self, task: TaskId) -> i64 {
        self.seconds.get(&task).map_or(0, |s| s.iter().sum())
    }

    /// A row names every active task, and archived tasks with time in the month.
    fn listed(&self, task: &Task) -> bool {
        !task.is_archived() || self.in_month(task.id) > 0
    }

    fn profile(&self, task: &Task) -> Option<&Profile> {
        task.accounting_id.and_then(|id| self.profiles.get(&id))
    }

    fn build(self) -> ReportData {
        let input = self.input;
        let rules = WorkRules::from_prefs(input.prefs);
        let days: Vec<Day> = self
            .dates
            .iter()
            .enumerate()
            .map(|(i, &date)| self.day(i, date, &rules))
            .collect();
        let mut counted = self.rows_by_profile(Bucket::Work);
        for kind in TimeOffKind::ALL {
            let mut names: BTreeSet<String> = self
                .tasks
                .iter()
                .filter(|t| self.bucket(t) == Bucket::TimeOff(kind) && self.listed(t))
                .map(|t| t.name.clone())
                .collect();
            names.extend(
                input
                    .options
                    .time_off
                    .iter()
                    .filter(|t| t.kind == kind)
                    .map(|t| t.name.clone()),
            );
            counted.push(Row {
                tasks: join(names),
                profile: None,
                seconds: days.iter().map(|d| d.credited.get(kind)).collect(),
                time_off: Some(kind),
            });
        }
        counted.retain(|row| row.total() > 0);
        let mut not_counted = self.rows_by_profile(Bucket::NotCounted);
        not_counted.retain(|row| row.total() > 0);
        ReportData {
            period: input.period,
            lang: input.lang,
            columns: input.prefs.accounting_columns.clone(),
            daily_limit: rules
                .check_daily_limit
                .then_some(input.prefs.max_daily_hours),
            slices: self.slices(&days),
            lines: self.lines(),
            days,
            counted,
            not_counted,
        }
    }

    fn day(&self, i: usize, date: NaiveDate, rules: &WorkRules) -> Day {
        let mut work = 0;
        let mut time_off = TimeOff::default();
        for task in &self.tasks {
            let seconds = self.task_seconds(task.id, i);
            match self.bucket(task) {
                Bucket::Work => work += seconds,
                Bucket::TimeOff(kind) => time_off.add(kind, seconds),
                Bucket::NotCounted => {}
            }
        }
        for config in &self.input.options.time_off {
            if config.days.contains(&date) {
                time_off.add(config.kind, config.seconds);
            }
        }
        let target = rules.target_on(date);
        let mut credited = TimeOff::default();
        let mut left = target;
        for kind in TimeOffKind::ALL {
            let credit = time_off.get(kind).min(left).max(0);
            credited.add(kind, credit);
            left -= credit;
        }
        Day {
            date,
            holiday: rules.calendar.holiday_name(date, self.input.lang),
            target,
            work,
            time_off,
            credited,
            over_limit: rules.check_daily_limit && work > rules.max_daily_seconds,
        }
    }

    /// One row per profile, sorted by name, then the row of tasks without one.
    fn rows_by_profile(&self, bucket: Bucket) -> Vec<Row> {
        let mut rows: Vec<(Option<&Profile>, BTreeSet<String>, Vec<i64>)> = Vec::new();
        for task in &self.tasks {
            if self.bucket(task) != bucket || !self.listed(task) {
                continue;
            }
            let profile = self.profile(task);
            let index = match rows.iter().position(|(p, _, _)| *p == profile) {
                Some(index) => index,
                None => {
                    rows.push((profile, BTreeSet::new(), vec![0; self.dates.len()]));
                    rows.len() - 1
                }
            };
            let (_, names, seconds) = &mut rows[index];
            names.insert(task.name.clone());
            for (day, cell) in seconds.iter_mut().enumerate() {
                *cell += self.task_seconds(task.id, day);
            }
        }
        rows.sort_by(|(a, _, _), (b, _, _)| match (a, b) {
            (Some(a), Some(b)) => a.name.cmp(&b.name),
            (a, b) => b.is_some().cmp(&a.is_some()),
        });
        rows.into_iter()
            .map(|(profile, names, seconds)| Row {
                tasks: join(names),
                profile: profile.cloned(),
                seconds,
                time_off: None,
            })
            .collect()
    }

    /// Slices in the order of the lowest task id with time; configured time off after.
    fn slices(&self, days: &[Day]) -> Vec<Slice> {
        let mut slices: Vec<Slice> = Vec::new();
        let mut add =
            |label: SliceLabel, seconds: i64| match slices.iter_mut().find(|s| s.label == label) {
                Some(slice) => slice.seconds += seconds,
                None => slices.push(Slice { label, seconds }),
            };
        for task in self.tasks.iter().filter(|t| self.in_month(t.id) > 0) {
            match self.bucket(task) {
                Bucket::Work => {
                    let label = match self.profile(task) {
                        Some(profile) => SliceLabel::Profile(profile.name.clone()),
                        None => SliceLabel::NoAccounting,
                    };
                    add(label, self.in_month(task.id));
                }
                // Credited hours are added below; this only places the slice.
                Bucket::TimeOff(kind) => add(SliceLabel::TimeOff(kind), 0),
                Bucket::NotCounted => {}
            }
        }
        for kind in [
            TimeOffKind::Vacation,
            TimeOffKind::Sickness,
            TimeOffKind::Other,
        ] {
            if self.input.options.time_off.iter().any(|t| t.kind == kind) {
                add(SliceLabel::TimeOff(kind), 0);
            }
        }
        for kind in TimeOffKind::ALL {
            let credited: i64 = days.iter().map(|d| d.credited.get(kind)).sum();
            if credited > 0 {
                add(SliceLabel::TimeOff(kind), credited);
            }
        }
        slices.retain(|s| s.seconds > 0);
        slices
    }

    /// Day parts of every task with time in the month, tasks by id, parts latest first.
    /// Excluded tasks have no lines (quirk 3).
    fn lines(&self) -> Vec<EntryLine> {
        let input = self.input;
        let notes: HashMap<_, _> = input
            .entries
            .iter()
            .map(|e| (e.id, e.notes.as_deref().unwrap_or_default()))
            .collect();
        let mut parts = segments(input.entries, input.tasks, input.zone, input.now);
        parts.retain(|s| YearMonth::of(s.date) == input.period);
        parts.sort_by_key(|s| std::cmp::Reverse((s.start, s.entry_id)));
        let mut lines = Vec::new();
        for task in &self.tasks {
            if input.options.excluded.contains(&task.id) || self.in_month(task.id) <= 0 {
                continue;
            }
            for part in parts.iter().filter(|s| s.task_id == task.id) {
                lines.push(EntryLine {
                    task: task.name.clone(),
                    profile: self.profile(task).cloned(),
                    start: part.start.with_timezone(&input.zone).naive_local(),
                    seconds: part.seconds,
                    notes: notes
                        .get(&part.entry_id)
                        .copied()
                        .unwrap_or_default()
                        .to_owned(),
                });
            }
        }
        lines
    }
}

fn join(names: BTreeSet<String>) -> String {
    names.into_iter().collect::<Vec<_>>().join(", ")
}
