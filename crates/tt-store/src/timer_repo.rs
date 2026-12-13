//! Runs `tt_core::timer` on the database: reads the [`Books`] for each event, applies the
//! timer's writes in one transaction, and returns the effects for the app to show.
//!
//! The app keeps the [`Timer`] and passes it to every call:
//!
//! ```ignore
//! let (mut timer, effects) = store.start_timer(rules, Utc::now())?;
//! // on every lock, unlock, click, and once a second:
//! let effects = store.timer_event(&mut timer, &Event::Tick, Utc::now())?;
//! ```

use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;
use rusqlite::params;
use tt_core::days::day_bounds;
use tt_core::model::{Interruption, NewTimeEntry, Task};
use tt_core::timer::{Books, Effect, Event, OpenEntry, Timer, TimerRules, Write};

use crate::sql::{Instant, Interrupt};
use crate::{Result, Store, StoreError};

/// The books the timer read for its last event, and what they depend on.
pub(crate) struct TimerBooks {
    key: BooksKey,
    books: Books,
}

#[derive(Clone, Copy, PartialEq)]
struct BooksKey {
    zone: Tz,
    date: NaiveDate,
    /// The connection's count of changed rows when the books were read. Every write
    /// through the store raises it.
    changes: u64,
}

impl Store {
    /// Runs the startup steps of [`Timer::startup`] and returns the idle timer with what to
    /// show.
    pub fn start_timer(
        &mut self,
        rules: TimerRules,
        now: DateTime<Utc>,
    ) -> Result<(Timer, Vec<Effect>)> {
        let books = self.books(&rules, now)?;
        let (timer, step) = Timer::startup(rules, &books.books, now);
        self.write(&step.writes)?;
        self.timer_books = Some(books);
        Ok((timer, step.effects))
    }

    /// Hands `event`, which happened at `now`, to `timer` and applies its writes in one
    /// transaction. On an error nothing is written and `timer` is unchanged.
    ///
    /// When a typed name created or restored a task, the result holds
    /// [`Effect::TaskAdded`], and the event runs once more to start that task.
    pub fn timer_event(
        &mut self,
        timer: &mut Timer,
        event: &Event,
        now: DateTime<Utc>,
    ) -> Result<Vec<Effect>> {
        let mut shown = Vec::new();
        for _ in 0..2 {
            let books = self.books(timer.rules(), now)?;
            let mut next = timer.clone();
            let step = next.handle(event, now, &books.books);
            let added = self.write(&step.writes)?;
            self.timer_books = Some(books);
            *timer = next;
            shown.extend(step.effects);
            if added.is_empty() {
                break;
            }
            shown.extend(added.into_iter().map(Effect::TaskAdded));
        }
        Ok(shown)
    }

    /// Every task, and the entries that touch the local day of `now`. A running entry
    /// touches every day from its start on, so every entry left open is in.
    ///
    /// The books of the last event are read again only when the day changed or anything
    /// wrote to the database since, so a tick reads nothing.
    fn books(&mut self, rules: &TimerRules, now: DateTime<Utc>) -> Result<TimerBooks> {
        let key = BooksKey {
            zone: rules.zone,
            date: now.with_timezone(&rules.zone).date_naive(),
            changes: self.conn.total_changes(),
        };
        if let Some(cached) = self.timer_books.take().filter(|c| c.key == key) {
            return Ok(cached);
        }
        let (from, to) = day_bounds(key.date, key.zone);
        Ok(TimerBooks {
            key,
            books: Books {
                tasks: self.tasks().all()?,
                entries: self.entries().overlapping(from, to)?,
            },
        })
    }

    /// Applies `writes` in one transaction and returns the tasks they created or restored.
    fn write(&mut self, writes: &[Write]) -> Result<Vec<Task>> {
        if writes.is_empty() {
            return Ok(Vec::new());
        }
        self.transaction(|store| {
            let mut added = Vec::new();
            for write in writes {
                match write {
                    Write::Open { task, start } => {
                        store.entries().create(&NewTimeEntry {
                            task_id: *task,
                            start: *start,
                            end: None,
                            duration_seconds: 0,
                            interruption: Interruption::Uninterrupted,
                            notes: None,
                            created_at: *start,
                            heartbeat_at: Some(*start),
                        })?;
                    }
                    Write::Heartbeat { entry, at } => store.update_open(
                        entry,
                        "heartbeat_utc = ?3, duration_seconds = ?4",
                        params![Instant(*at), entry.seconds_until(*at)],
                    )?,
                    Write::Close { entry, end } => store.update_open(
                        entry,
                        "end_utc = ?3, duration_seconds = ?4, heartbeat_utc = NULL",
                        params![Instant(*end), entry.seconds_until(*end)],
                    )?,
                    Write::MarkHandled { entry } => store.update_open(
                        entry,
                        "interruption = ?3",
                        params![Interrupt(Interruption::Handled)],
                    )?,
                    Write::CreateTask(new) => added.push(store.tasks().create(new)?),
                    Write::RestoreTask(id) => {
                        store.tasks().unarchive(*id)?;
                        added.extend(store.tasks().get(*id)?);
                    }
                }
            }
            Ok(added)
        })
    }

    /// Sets `columns` on the running entry `entry`. `?1` and `?2` are its task and start;
    /// `values` fill `?3` on.
    fn update_open(
        &self,
        entry: &OpenEntry,
        columns: &str,
        values: &[&dyn rusqlite::ToSql],
    ) -> Result<()> {
        let since = Instant(entry.since);
        let key: [&dyn rusqlite::ToSql; 2] = [&entry.task.0, &since];
        let all: Vec<&dyn rusqlite::ToSql> =
            key.into_iter().chain(values.iter().copied()).collect();
        let changed = self
            .conn
            .prepare_cached(&format!(
                "UPDATE time_entries SET {columns} \
                 WHERE task_id = ?1 AND start_utc = ?2 AND end_utc IS NULL"
            ))?
            .execute(all.as_slice())?;
        match changed {
            0 => Err(StoreError::NoRunningEntry {
                task: entry.task.0,
                since: entry.since,
            }),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;
    use chrono_tz::Europe::Berlin;
    use tt_core::model::{NewTask, Preferences, TaskId};

    use super::*;

    #[test]
    fn a_tick_writes_nothing_but_the_heartbeat_every_ten_seconds() {
        let mut store = Store::open_in_memory().unwrap();
        let start: DateTime<Utc> = "2026-03-10T08:00:00Z".parse().unwrap();
        store.tasks().create(&NewTask::new("Dev", start)).unwrap();
        let rules = TimerRules::from_prefs(&Preferences::default(), Berlin);
        let (mut timer, _) = store.start_timer(rules, start).unwrap();
        store
            .timer_event(&mut timer, &Event::Start(TaskId(1)), start)
            .unwrap();
        let mut written = Vec::new();
        for second in 1..=60 {
            let before = store.conn.total_changes();
            let now = start + TimeDelta::seconds(second);
            store.timer_event(&mut timer, &Event::Tick, now).unwrap();
            let rows = store.conn.total_changes() - before;
            if rows > 0 {
                written.push((second, rows));
            }
        }
        // One row, the running entry's heartbeat, every tenth second; nothing otherwise.
        let every_tenth: Vec<(i64, u64)> = (1..=6).map(|n| (n * 10, 1)).collect();
        assert_eq!(written, every_tenth);
    }
}
