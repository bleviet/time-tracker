//! Today's entries and the recent tasks, read after every change so the views can count
//! the running time each second without reading the database.

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use chrono_tz::Tz;
use tt_core::days::{DayTotals, day_bounds, segments};
use tt_core::model::{Task, TaskId, TimeEntry};
use tt_store::Store;

/// How far back the recent tasks reach.
const RECENT_DAYS: i64 = 30;

#[derive(Clone, Debug, Default)]
pub struct Day {
    pub date: NaiveDate,
    /// Every task, archived ones included.
    pub tasks: Vec<Task>,
    /// The entries that touch `date`, the running one included.
    pub entries: Vec<TimeEntry>,
    /// Active tasks by their latest entry, newest first.
    pub recent: Vec<TaskId>,
}

impl Day {
    pub fn load(store: &Store, zone: Tz, now: DateTime<Utc>) -> tt_store::Result<Day> {
        let date = now.with_timezone(&zone).date_naive();
        let (from, to) = day_bounds(date, zone);
        let tasks = store.tasks().all()?;
        let entries = store.entries().overlapping(from, to)?;
        let lately = store
            .entries()
            .overlapping(from - TimeDelta::days(RECENT_DAYS), to)?;
        let recent = recent(&lately, &tasks);
        Ok(Day {
            date,
            tasks,
            entries,
            recent,
        })
    }

    /// The seconds `task` counts today and today's working time, with the running entry
    /// counted up to `upto`. Counted through `tt_core::days`, like every daily total.
    pub fn totals(&self, zone: Tz, upto: DateTime<Utc>, task: Option<TaskId>) -> (i64, i64) {
        let today: Vec<_> = segments(&self.entries, &self.tasks, zone, upto)
            .into_iter()
            .filter(|s| s.date == self.date)
            .collect();
        let task_seconds = task.map_or(0, |id| {
            today
                .iter()
                .filter(|s| s.task_id == id)
                .map(|s| s.seconds)
                .sum()
        });
        (task_seconds, DayTotals::on(self.date, &today).work)
    }
}

fn recent(entries: &[TimeEntry], tasks: &[Task]) -> Vec<TaskId> {
    let mut by_start: Vec<&TimeEntry> = entries.iter().collect();
    by_start.sort_by_key(|e| std::cmp::Reverse((e.start, e.id)));
    let active = |id: TaskId| tasks.iter().any(|t| t.id == id && !t.is_archived());
    let mut ids: Vec<TaskId> = Vec::new();
    for entry in by_start {
        if active(entry.task_id) && !ids.contains(&entry.task_id) {
            ids.push(entry.task_id);
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use chrono_tz::Europe::Berlin;
    use tt_core::model::NewTask;
    use tt_core::timer::{Event, TimerRules};

    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    #[test]
    fn counts_the_running_entry_up_to_now_and_orders_recent_tasks() {
        let mut store = Store::open_in_memory().unwrap();
        let start = at("2026-03-10T08:00:00Z");
        for name in ["Dev", "Meetings", "Archived"] {
            store.tasks().create(&NewTask::new(name, start)).unwrap();
        }
        let rules = TimerRules::from_prefs(&Default::default(), Berlin);
        let (mut timer, _) = store.start_timer(rules, start).unwrap();
        store
            .timer_event(&mut timer, &Event::Start(TaskId(3)), start)
            .unwrap();
        let switch = start + TimeDelta::minutes(10);
        store
            .timer_event(&mut timer, &Event::Start(TaskId(1)), switch)
            .unwrap();
        let later = switch + TimeDelta::minutes(30);
        store
            .timer_event(&mut timer, &Event::Start(TaskId(2)), later)
            .unwrap();
        store.tasks().archive(TaskId(3), later).unwrap();

        let now = later + TimeDelta::seconds(90);
        let day = Day::load(&store, Berlin, now).unwrap();
        assert_eq!(day.recent, [TaskId(2), TaskId(1)]);
        assert_eq!(day.totals(Berlin, now, Some(TaskId(2))), (90, 41 * 60 + 30));
        assert_eq!(day.totals(Berlin, now, None).0, 0);
    }
}
