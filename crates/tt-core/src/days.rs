//! Time entries cut into local calendar days: the one place that decides which day a second
//! of tracked time belongs to.
//!
//! The history window, the timer's daily total, and the reports all count per day through
//! [`segments`], so they agree on every rule below.
//!
//! - An entry counts on each local day it touches, split at local midnight (quirk 10).
//! - A running entry counts from its start up to `now` (quirk 12).
//! - Entries of archived tasks count like any other (quirk 1).
//! - Days and shares come from UTC instants, so a day with a DST switch has 23 or 25 hours
//!   (quirk 15).
//! - A closed entry counts its recorded `duration_seconds`, which can differ from end minus
//!   start (a dropped lock, quirk 13, or a Python DST night). The recorded seconds are
//!   spread over the entry's days in proportion to the real time it spent on each, in whole
//!   seconds that add up to the recorded duration exactly.

use std::collections::HashMap;

use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use chrono_tz::Tz;

use crate::model::{EntryId, Task, TaskId, TaskKind, TimeEntry, local_to_utc};

/// The part of one entry that falls on one local day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DaySegment {
    pub date: NaiveDate,
    pub entry_id: EntryId,
    pub task_id: TaskId,
    pub kind: TaskKind,
    /// Where this part starts, at or after the start of `date`.
    pub start: DateTime<Utc>,
    /// Where this part ends, at or before the end of `date`.
    pub end: DateTime<Utc>,
    /// The seconds this part counts: its share of the entry's recorded duration.
    pub seconds: i64,
    /// The entry is still running, and this part ends at `now`.
    pub running: bool,
}

/// The instants where `date` begins and ends in `zone`, as a half-open range.
pub fn day_bounds(date: NaiveDate, zone: Tz) -> (DateTime<Utc>, DateTime<Utc>) {
    let next = date.succ_opt().expect("a date before the end of time");
    (day_start(date, zone), day_start(next, zone))
}

/// The first instant of `date`. Where a zone skips midnight, the day starts at the switch.
fn day_start(date: NaiveDate, zone: Tz) -> DateTime<Utc> {
    local_to_utc(date.and_time(NaiveTime::MIN), zone)
}

/// Every entry cut into its local days, sorted by date, then start, then entry id.
///
/// `tasks` gives each entry's kind and must hold archived tasks too. An entry whose task is
/// missing counts as work, so no tracked time disappears.
pub fn segments(
    entries: &[TimeEntry],
    tasks: &[Task],
    zone: Tz,
    now: DateTime<Utc>,
) -> Vec<DaySegment> {
    let kinds: HashMap<TaskId, TaskKind> = tasks.iter().map(|t| (t.id, t.kind)).collect();
    let mut out = Vec::new();
    for entry in entries {
        let kind = kinds.get(&entry.task_id).copied().unwrap_or(TaskKind::Work);
        split(entry, kind, zone, now, &mut out);
    }
    out.sort_by_key(|s| (s.date, s.start, s.entry_id));
    out
}

fn split(
    entry: &TimeEntry,
    kind: TaskKind,
    zone: Tz,
    now: DateTime<Utc>,
    out: &mut Vec<DaySegment>,
) {
    let running = entry.is_running();
    let end = entry.end.unwrap_or(now).max(entry.start);
    let micros = |from: DateTime<Utc>, to: DateTime<Utc>| -> i128 {
        i128::from(
            (to - from)
                .num_microseconds()
                .expect("an entry shorter than 290,000 years"),
        )
    };
    let span = micros(entry.start, end);
    let recorded = if running {
        (end - entry.start).num_seconds()
    } else {
        entry.duration_seconds.max(0)
    };
    // Each part gets floor(recorded * elapsed / span) minus what earlier parts got, so the
    // shares are whole seconds that add up to `recorded`.
    let share_until = |elapsed: i128| -> i64 {
        if span == 0 {
            recorded
        } else {
            i64::try_from(i128::from(recorded) * elapsed / span).expect("at most `recorded`")
        }
    };
    let mut date = entry.start.with_timezone(&zone).date_naive();
    let mut from = entry.start;
    let mut counted = 0;
    loop {
        let (_, day_end) = day_bounds(date, zone);
        let to = end.min(day_end);
        let share = share_until(micros(entry.start, to));
        out.push(DaySegment {
            date,
            entry_id: entry.id,
            task_id: entry.task_id,
            kind,
            start: from,
            end: to,
            seconds: share - counted,
            running: running && to == end,
        });
        counted = share;
        if to >= end {
            break;
        }
        from = to;
        date = date.succ_opt().expect("a date before the end of time");
    }
}

/// One day's seconds by what they count as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DayTotals {
    /// Working time: tasks of kind [`TaskKind::Work`].
    pub work: i64,
    /// Breaks the user tracked as a task. Not working time.
    pub pause: i64,
    /// Vacation, sickness, and other paid time off.
    pub time_off: i64,
}

impl DayTotals {
    /// The totals of the segments on `date`.
    pub fn on<'a>(
        date: NaiveDate,
        segments: impl IntoIterator<Item = &'a DaySegment>,
    ) -> DayTotals {
        let mut totals = DayTotals::default();
        for segment in segments.into_iter().filter(|s| s.date == date) {
            let bucket = match segment.kind {
                TaskKind::Work => &mut totals.work,
                TaskKind::Pause => &mut totals.pause,
                TaskKind::Vacation | TaskKind::Sickness | TaskKind::TimeOff => &mut totals.time_off,
            };
            *bucket += segment.seconds;
        }
        totals
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Interruption;
    use chrono::NaiveDateTime;
    use chrono_tz::Europe::Berlin;

    fn at(text: &str) -> DateTime<Utc> {
        local_to_utc(
            NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap(),
            Berlin,
        )
    }

    fn date(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn entry(id: i64, start: &str, end: Option<&str>, duration_seconds: i64) -> TimeEntry {
        TimeEntry {
            id: EntryId(id),
            task_id: TaskId(1),
            start: at(start),
            end: end.map(at),
            duration_seconds,
            interruption: Interruption::Uninterrupted,
            notes: None,
            created_at: at("2026-01-01 00:00"),
            heartbeat_at: None,
        }
    }

    fn task(id: i64, kind: TaskKind, archived: bool) -> Task {
        Task {
            id: TaskId(id),
            name: format!("task {id}"),
            description: None,
            kind,
            accounting_id: None,
            created_at: at("2026-01-01 00:00"),
            archived_at: archived.then(|| at("2026-02-01 00:00")),
        }
    }

    fn work_task() -> Vec<Task> {
        vec![task(1, TaskKind::Work, false)]
    }

    /// (date, local start, local end, seconds) per segment.
    fn pieces(segments: &[DaySegment]) -> Vec<(String, String, String, i64)> {
        let local = |t: DateTime<Utc>| t.with_timezone(&Berlin).format("%m-%d %H:%M").to_string();
        segments
            .iter()
            .map(|s| (s.date.to_string(), local(s.start), local(s.end), s.seconds))
            .collect()
    }

    #[test]
    fn entry_within_one_day_is_one_segment_with_its_recorded_seconds() {
        let segments = segments(
            &[entry(
                1,
                "2026-03-02 08:00",
                Some("2026-03-02 12:00"),
                14_400,
            )],
            &work_task(),
            Berlin,
            at("2026-10-30 17:00"),
        );
        assert_eq!(
            pieces(&segments),
            [(
                "2026-03-02".into(),
                "03-02 08:00".into(),
                "03-02 12:00".into(),
                14_400
            )]
        );
        assert!(!segments[0].running);
    }

    #[test]
    fn entry_across_midnight_splits_at_local_midnight() {
        // 22:00 to 01:30: two hours on the first day, ninety minutes on the next.
        let segments = segments(
            &[entry(
                15,
                "2026-03-05 22:00",
                Some("2026-03-06 01:30"),
                12_600,
            )],
            &work_task(),
            Berlin,
            at("2026-10-30 17:00"),
        );
        assert_eq!(
            pieces(&segments),
            [
                (
                    "2026-03-05".into(),
                    "03-05 22:00".into(),
                    "03-06 00:00".into(),
                    7_200
                ),
                (
                    "2026-03-06".into(),
                    "03-06 00:00".into(),
                    "03-06 01:30".into(),
                    5_400
                ),
            ]
        );
    }

    #[test]
    fn entry_ending_at_midnight_stays_on_its_day() {
        let segments = segments(
            &[entry(
                1,
                "2026-03-05 22:00",
                Some("2026-03-06 00:00"),
                7_200,
            )],
            &work_task(),
            Berlin,
            at("2026-10-30 17:00"),
        );
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].date, date("2026-03-05"));
    }

    #[test]
    fn recorded_shortfall_spreads_in_proportion_and_sums_exactly() {
        // 23:00 to 01:00 with 3,599 s recorded of 7,200: each hour gets half, rounded down
        // on the first part, and the parts add up to the recorded seconds.
        let segments = segments(
            &[entry(
                1,
                "2026-03-05 23:00",
                Some("2026-03-06 01:00"),
                3_599,
            )],
            &work_task(),
            Berlin,
            at("2026-10-30 17:00"),
        );
        let seconds: Vec<i64> = segments.iter().map(|s| s.seconds).collect();
        assert_eq!(seconds, [1_799, 1_800]);
    }

    #[test]
    fn parts_add_up_to_the_recorded_duration_for_any_length() {
        // 20:00 on 03-05 to 07:13 on 03-08, with several recorded durations.
        for recorded in [0, 1, 7, 86_399, 100_000, 200_000, 400_000] {
            let segments = segments(
                &[entry(
                    1,
                    "2026-03-05 20:00",
                    Some("2026-03-08 07:13"),
                    recorded,
                )],
                &work_task(),
                Berlin,
                at("2026-10-30 17:00"),
            );
            assert_eq!(segments.len(), 4);
            assert_eq!(segments.iter().map(|s| s.seconds).sum::<i64>(), recorded);
            assert!(segments.iter().all(|s| s.seconds >= 0));
        }
    }

    #[test]
    fn running_entry_counts_up_to_now_on_each_day() {
        // Running since 22:00 yesterday; now is 09:30. The stored 60 s are a stale save.
        let segments = segments(
            &[entry(113, "2026-10-29 22:00", None, 60)],
            &work_task(),
            Berlin,
            at("2026-10-30 09:30"),
        );
        assert_eq!(
            pieces(&segments),
            [
                (
                    "2026-10-29".into(),
                    "10-29 22:00".into(),
                    "10-30 00:00".into(),
                    7_200
                ),
                (
                    "2026-10-30".into(),
                    "10-30 00:00".into(),
                    "10-30 09:30".into(),
                    34_200
                ),
            ]
        );
        assert_eq!(
            segments.iter().map(|s| s.running).collect::<Vec<_>>(),
            [false, true]
        );
    }

    #[test]
    fn running_entry_that_starts_after_now_counts_nothing() {
        let segments = segments(
            &[entry(1, "2026-10-30 18:00", None, 0)],
            &work_task(),
            Berlin,
            at("2026-10-30 17:00"),
        );
        assert_eq!(segments.len(), 1);
        assert_eq!(
            (segments[0].seconds, segments[0].start),
            (0, segments[0].end)
        );
    }

    #[test]
    fn day_lengths_follow_dst() {
        // 2026-03-29 has 23 hours in Berlin and 2026-10-25 has 25.
        for (day, hours) in [("2026-03-29", 23), ("2026-10-25", 25), ("2026-03-02", 24)] {
            let (start, end) = day_bounds(date(day), Berlin);
            assert_eq!((end - start).num_hours(), hours, "{day}");
        }
        // An entry over the whole short day is cut at both midnights.
        let segments = segments(
            &[entry(
                1,
                "2026-03-28 23:00",
                Some("2026-03-30 01:00"),
                25 * 3600,
            )],
            &work_task(),
            Berlin,
            at("2026-10-30 17:00"),
        );
        let seconds: Vec<i64> = segments.iter().map(|s| s.seconds).collect();
        assert_eq!(seconds, [3_600, 23 * 3600, 3_600]);
    }

    #[test]
    fn dst_night_keeps_its_recorded_seconds() {
        // The Python app recorded two hours for a night that lasted one real hour.
        let segments = segments(
            &[entry(
                71,
                "2026-03-29 01:30",
                Some("2026-03-29 03:30"),
                7_200,
            )],
            &work_task(),
            Berlin,
            at("2026-10-30 17:00"),
        );
        assert_eq!((segments[0].end - segments[0].start).num_seconds(), 3_600);
        assert_eq!(segments[0].seconds, 7_200);
    }

    #[test]
    fn archived_tasks_count_with_their_kind_and_unknown_tasks_count_as_work() {
        let tasks = [task(1, TaskKind::Vacation, true)];
        let mut orphan = entry(2, "2026-03-09 08:00", Some("2026-03-09 09:00"), 3_600);
        orphan.task_id = TaskId(99);
        let segments = segments(
            &[
                entry(1, "2026-03-09 09:00", Some("2026-03-09 17:00"), 28_800),
                orphan,
            ],
            &tasks,
            Berlin,
            at("2026-10-30 17:00"),
        );
        assert_eq!(
            segments.iter().map(|s| s.kind).collect::<Vec<_>>(),
            [TaskKind::Work, TaskKind::Vacation]
        );
        assert_eq!(
            DayTotals::on(date("2026-03-09"), &segments),
            DayTotals {
                work: 3_600,
                pause: 0,
                time_off: 28_800
            }
        );
    }

    #[test]
    fn negative_recorded_duration_counts_as_zero() {
        let segments = segments(
            &[entry(1, "2026-03-02 08:00", Some("2026-03-02 09:00"), -5)],
            &work_task(),
            Berlin,
            at("2026-10-30 17:00"),
        );
        assert_eq!(segments[0].seconds, 0);
    }
}
