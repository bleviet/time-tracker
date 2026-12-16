use std::collections::HashMap;

use chrono::{DateTime, Days, NaiveDate, NaiveTime, Utc};
use chrono_tz::Tz;

use crate::calendar::Calendar;
use crate::days::{DaySegment, day_bounds, segments};
use crate::i18n::{Lang, tr};
use crate::model::{EntryId, Task, TaskId, TaskKind, TimeEntry};
use crate::regulations::{DayCheck, WorkRules, check_day};
use crate::reports::TimeOffKind;

/// What the history window works with besides the data: zone, clock, rules, language.
#[derive(Clone, Copy, Debug)]
pub struct HistoryContext {
    pub zone: Tz,
    pub now: DateTime<Utc>,
    pub rules: WorkRules,
    pub lang: Lang,
}

/// The color of a day in the calendar. Later variants win when a day has several.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DayStatus {
    Work,
    Holiday,
    TimeOff,
    Vacation,
    Sickness,
}

impl DayStatus {
    pub fn code(self) -> &'static str {
        match self {
            DayStatus::Work => "work",
            DayStatus::Holiday => "holiday",
            DayStatus::TimeOff => "time_off",
            DayStatus::Vacation => "vacation",
            DayStatus::Sickness => "sickness",
        }
    }

    pub fn name(self, lang: Lang) -> &'static str {
        let key = match self {
            DayStatus::Work => "status.work",
            DayStatus::Holiday => "status.holiday",
            DayStatus::TimeOff => "status.time_off",
            DayStatus::Vacation => "status.vacation",
            DayStatus::Sickness => "status.sickness",
        };
        tr(lang, key)
    }
}

/// The status of a day of this absence, or of a work day.
impl From<Option<TimeOffKind>> for DayStatus {
    fn from(absence: Option<TimeOffKind>) -> DayStatus {
        match absence {
            None => DayStatus::Work,
            Some(TimeOffKind::Vacation) => DayStatus::Vacation,
            Some(TimeOffKind::Sickness) => DayStatus::Sickness,
            Some(TimeOffKind::Other) => DayStatus::TimeOff,
        }
    }
}

/// The status of `date` from the kinds of its segments and the calendar (quirk 19): sickness,
/// then vacation, then other time off, then a holiday, else work.
pub fn day_status(date: NaiveDate, segments: &[DaySegment], calendar: &Calendar) -> DayStatus {
    let holiday = calendar.is_holiday(date).then_some(DayStatus::Holiday);
    segments
        .iter()
        .filter(|s| s.date == date)
        .filter_map(|s| match s.kind {
            TaskKind::Sickness => Some(DayStatus::Sickness),
            TaskKind::Vacation => Some(DayStatus::Vacation),
            TaskKind::TimeOff => Some(DayStatus::TimeOff),
            TaskKind::Work | TaskKind::Pause => None,
        })
        .chain(holiday)
        .max()
        .unwrap_or(DayStatus::Work)
}

/// One row of the day's table: the part of an entry on that day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryRow {
    pub entry_id: EntryId,
    pub task_id: TaskId,
    pub task: String,
    /// Local time where the part starts.
    pub start: NaiveTime,
    /// Local time where the part ends, or `None` while the entry runs.
    pub end: Option<NaiveTime>,
    pub seconds: i64,
    pub notes: String,
}

/// One task's time on the day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskTotal {
    pub task_id: TaskId,
    pub task: String,
    pub seconds: i64,
}

/// Everything the history window shows for one day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayView {
    pub date: NaiveDate,
    pub status: DayStatus,
    /// The holiday's name in the context's language.
    pub holiday: Option<String>,
    /// By start time.
    pub rows: Vec<EntryRow>,
    /// Longest first; ties keep the order of the rows.
    pub summary: Vec<TaskTotal>,
    pub check: DayCheck,
}

impl DayView {
    /// The day's total: work and time off. Pause is listed in the summary but not counted.
    pub fn total(&self) -> i64 {
        self.check.balance.counted()
    }

    /// Seconds above the day's target, when there are any.
    pub fn overtime(&self) -> Option<i64> {
        Some(self.check.balance.overtime()).filter(|over| *over > 0)
    }

    pub fn limit_exceeded(&self) -> bool {
        self.check.limit_exceeded()
    }
}

/// The instants `day_views` needs entries for: everything that touches the day before
/// `first` (for the rest-period check) through `last`.
pub fn fetch_range(first: NaiveDate, last: NaiveDate, zone: Tz) -> (DateTime<Utc>, DateTime<Utc>) {
    let before = first.pred_opt().expect("a date after the start of time");
    (day_bounds(before, zone).0, day_bounds(last, zone).1)
}

/// The view of every day from `first` to `last`. `entries` must hold what overlaps
/// [`fetch_range`], and `tasks` every task, archived ones included (quirk 1).
pub fn day_views(
    first: NaiveDate,
    last: NaiveDate,
    entries: &[TimeEntry],
    tasks: &[Task],
    ctx: &HistoryContext,
) -> Vec<DayView> {
    let segments = segments(entries, tasks, ctx.zone, ctx.now);
    let names: HashMap<TaskId, &str> = tasks.iter().map(|t| (t.id, t.name.as_str())).collect();
    let notes: HashMap<EntryId, &str> = entries
        .iter()
        .map(|e| (e.id, e.notes.as_deref().unwrap_or_default()))
        .collect();
    let name = |id: TaskId| {
        names
            .get(&id)
            .map_or_else(|| format!("#{}", id.0), |n| (*n).to_owned())
    };
    let local = |t: DateTime<Utc>| t.with_timezone(&ctx.zone).time();

    first
        .iter_days()
        .take_while(|date| *date <= last)
        .map(|date| {
            let on_day = segments.iter().filter(|s| s.date == date);
            let rows: Vec<EntryRow> = on_day
                .clone()
                .map(|s| EntryRow {
                    entry_id: s.entry_id,
                    task_id: s.task_id,
                    task: name(s.task_id),
                    start: local(s.start),
                    end: (!s.running).then(|| local(s.end)),
                    seconds: s.seconds,
                    notes: notes
                        .get(&s.entry_id)
                        .copied()
                        .unwrap_or_default()
                        .to_owned(),
                })
                .collect();
            let mut summary: Vec<TaskTotal> = Vec::new();
            for segment in on_day {
                match summary.iter_mut().find(|t| t.task_id == segment.task_id) {
                    Some(total) => total.seconds += segment.seconds,
                    None => summary.push(TaskTotal {
                        task_id: segment.task_id,
                        task: name(segment.task_id),
                        seconds: segment.seconds,
                    }),
                }
            }
            summary.sort_by_key(|t| std::cmp::Reverse(t.seconds));
            DayView {
                date,
                status: day_status(date, &segments, &ctx.rules.calendar),
                holiday: ctx.rules.calendar.holiday_name(date, ctx.lang),
                rows,
                summary,
                check: check_day(date, &segments, &ctx.rules),
            }
        })
        .collect()
}

/// The first and last day of a month.
pub fn month_range(year: i32, month: u32) -> Option<(NaiveDate, NaiveDate)> {
    let first = NaiveDate::from_ymd_opt(year, month, 1)?;
    let last = first.checked_add_months(chrono::Months::new(1))? - Days::new(1);
    Some((first, last))
}

/// A duration as `HH:MM`, rounded to the nearest minute, half to even, as the Python window
/// rounds.
pub fn duration_text(seconds: i64) -> String {
    let (whole, rest) = (seconds.div_euclid(60), seconds.rem_euclid(60));
    let minutes = match rest {
        31.. => whole + 1,
        30 => whole + whole % 2,
        _ => whole,
    };
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// Overtime as `+HH:MM`, with the minutes cut off, as the Python window shows it.
pub fn overtime_text(seconds: i64) -> String {
    let minutes = seconds / 60;
    format!("+{:02}:{:02}", minutes / 60, minutes % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_round_half_to_even_minutes() {
        let cases = [
            (0, "00:00"),
            (29, "00:00"),
            (30, "00:00"),
            (31, "00:01"),
            (90, "00:02"),
            (150, "00:02"),
            (13_800, "03:50"),
            (41_400, "11:30"),
            (360_000, "100:00"),
        ];
        for (seconds, text) in cases {
            assert_eq!(duration_text(seconds), text, "{seconds}");
        }
    }

    #[test]
    fn overtime_cuts_off_seconds() {
        assert_eq!(overtime_text(3_599), "+00:59");
        assert_eq!(overtime_text(9_000), "+02:30");
    }

    #[test]
    fn month_range_covers_the_month() {
        let day = |text: &str| text.parse::<NaiveDate>().unwrap();
        assert_eq!(
            month_range(2026, 2),
            Some((day("2026-02-01"), day("2026-02-28")))
        );
        assert_eq!(
            month_range(2026, 12),
            Some((day("2026-12-01"), day("2026-12-31")))
        );
        assert_eq!(month_range(2026, 13), None);
    }
}
