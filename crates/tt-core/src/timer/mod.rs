//! The timer that the tray and the timer window drive, as a state machine.
//!
//! [`Timer::handle`] takes one [`Event`], the instant it happened, and the [`Books`] the
//! database holds for that day. It returns a [`Step`]: the [`Write`]s to apply in one
//! transaction and the [`Effect`]s to show. It never reads a clock, the database, or the UI.
//! `tt_store` runs it on the database. `tests/golden/DEVIATIONS.md` "Timer" lists the rules
//! where it differs from the Python app.
//!
//! - An entry's recorded time is its end minus its start, from UTC instants (quirk 15). A
//!   lock never leaves a gap inside an entry: the locked time counts in full, or the entry
//!   ends where the lock began and a new one starts.
//! - A lock shorter than the threshold counts as work. A longer one asks, or applies
//!   `unlock_default` when `ask_on_unlock` is off (quirks 13 and 14).
//! - The running entry gets a heartbeat every 10 seconds, at a lock, and at a resume. After a
//!   crash, startup closes it at its last heartbeat (quirk 16).
//! - Totals come from [`crate::days`]: the task's time and the day's time on the local day
//!   of the event, archived tasks included (quirks 1 and 10).

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use chrono_tz::Tz;

use crate::calendar::Calendar;
use crate::days::{DayTotals, segments};
use crate::i18n::{Lang, tr, tr_args};
use crate::model::{NewTask, Preferences, Task, TaskId, TimeEntry, UnlockDefault, names_match};
use crate::regulations::{DayBalance, WorkRules, hours};

#[cfg(test)]
mod tests;

/// How often a running entry confirms in the database that it is still tracked.
pub const HEARTBEAT: TimeDelta = TimeDelta::seconds(10);

/// The preferences the timer follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimerRules {
    /// The zone that decides which local day an instant belongs to.
    pub zone: Tz,
    /// The calendar, the daily target, and the daily limit.
    pub work: WorkRules,
    /// Pause the running entry while the screen is locked (`auto_pause_on_lock`).
    pub pause_on_lock: bool,
    /// Ask what a lock of at least `threshold` was (`ask_on_unlock`).
    pub ask_on_unlock: bool,
    /// Shorter locks count as work without a question (`auto_pause_threshold_minutes`).
    pub threshold: TimeDelta,
    /// What a long lock counts as when the timer does not ask (`unlock_default`).
    pub unlock_default: Away,
}

impl TimerRules {
    pub fn from_prefs(prefs: &Preferences, zone: Tz) -> TimerRules {
        TimerRules {
            zone,
            work: WorkRules::from_prefs(prefs),
            pause_on_lock: prefs.auto_pause_on_lock,
            ask_on_unlock: prefs.ask_on_unlock,
            threshold: TimeDelta::minutes(i64::from(prefs.auto_pause_threshold_minutes)),
            unlock_default: prefs.unlock_default.into(),
        }
    }

    fn date(&self, at: DateTime<Utc>) -> NaiveDate {
        at.with_timezone(&self.zone).date_naive()
    }
}

/// What the time the screen was locked counts as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Away {
    /// Work on the paused task: the entry goes on as if the screen had not locked.
    Work,
    /// A break: the entry ends where the lock began, and a new one starts.
    Break,
}

impl From<UnlockDefault> for Away {
    fn from(default: UnlockDefault) -> Away {
        match default {
            UnlockDefault::Work => Away::Work,
            UnlockDefault::Break => Away::Break,
        }
    }
}

/// The running entry, known by its task and start. It is the only entry without an end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenEntry {
    pub task: TaskId,
    pub since: DateTime<Utc>,
}

impl OpenEntry {
    /// The seconds the entry records when it ends at `end`: whole seconds of real time.
    pub fn seconds_until(&self, end: DateTime<Utc>) -> i64 {
        (end - self.since).num_seconds().max(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Running {
        entry: OpenEntry,
        /// The last heartbeat written.
        heartbeat_at: DateTime<Utc>,
        /// Where the target and limit were last checked.
        checked_at: DateTime<Utc>,
    },
    /// The screen is locked, or unlocked with the question about the locked time open.
    Paused {
        entry: OpenEntry,
        locked_at: DateTime<Utc>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Track this task. A running entry ends first.
    Start(TaskId),
    /// Track the task with this name, as typed in the timer window. Names match under
    /// Unicode case folding (quirk 22). An archived task asks [`Effect::AskRestore`]; the
    /// app sends the event again with `restore` set to the answer. An unknown name creates a
    /// task.
    StartByName {
        name: String,
        restore: Option<bool>,
    },
    Stop,
    /// Sent about once a second.
    Tick,
    Lock,
    /// `choice` is `None` when the screen unlocks. After [`Effect::AskAway`], the app sends
    /// the event again with the user's answer.
    Unlock {
        choice: Option<Away>,
    },
}

/// What the timer reads for one event: every task, archived ones included, and the entries
/// that touch the local day of the event, the running entry included.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Books {
    pub tasks: Vec<Task>,
    pub entries: Vec<TimeEntry>,
}

impl Books {
    fn task(&self, id: TaskId) -> Option<&Task> {
        self.tasks.iter().find(|task| task.id == id)
    }
}

/// A database change. The writes of one step go in one transaction, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Write {
    /// A new running entry: no end, no duration yet, and a heartbeat at its start.
    Open {
        task: TaskId,
        start: DateTime<Utc>,
    },
    /// The running entry is still tracked at `at`. Its duration is brought up to `at` too.
    Heartbeat {
        entry: OpenEntry,
        at: DateTime<Utc>,
    },
    /// The entry ends at `end` and records [`OpenEntry::seconds_until`]. Its heartbeat is
    /// cleared.
    Close {
        entry: OpenEntry,
        end: DateTime<Utc>,
    },
    /// The user said the locked time was work: the interruption is handled.
    MarkHandled {
        entry: OpenEntry,
    },
    CreateTask(NewTask),
    RestoreTask(TaskId),
}

/// Something the app shows or reacts to.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Started {
        task: TaskId,
    },
    /// `total_seconds` is the task's time today, the ended entry included.
    Stopped {
        task: TaskId,
        total_seconds: i64,
    },
    Paused {
        task: TaskId,
    },
    Resumed {
        task: TaskId,
    },
    /// The timer text: the task and its time today.
    Tick(TickText),
    /// Today's time reached today's target. Shown as a tray message.
    TargetReached {
        target_seconds: i64,
    },
    /// Today's working time reached the daily limit. Shown as a tray message.
    LimitReached {
        limit_seconds: i64,
    },
    /// Show the interruption dialog: the screen was locked this long.
    AskAway {
        away: TimeDelta,
    },
    /// Ask whether to restore the archived task the typed name belongs to.
    AskRestore {
        task: TaskId,
        name: String,
    },
    /// A task joined the active tasks, because a typed name created or restored it. The
    /// store adds this effect, because only it knows a new task's id.
    TaskAdded(Task),
    Tray(TrayMessage),
}

impl Effect {
    /// The tray message this effect shows: title and body.
    pub fn tray_text(&self, lang: Lang) -> Option<(String, String)> {
        let pair = |title: &str, body: String| Some((tr(lang, title).to_owned(), body));
        match self {
            Effect::TargetReached { target_seconds } => pair(
                "notify.target_reached",
                tr_args(
                    lang,
                    "notify.target_message",
                    &[("hours", &hours(lang, *target_seconds))],
                ),
            ),
            Effect::LimitReached { limit_seconds } => pair(
                "notify.limit_reached",
                tr_args(
                    lang,
                    "notify.limit_message",
                    &[("hours", &hours(lang, *limit_seconds))],
                ),
            ),
            Effect::Tray(message) => Some(message.text(lang)),
            _ => None,
        }
    }
}

/// The timer text, as `Software Development: 01:30:15`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TickText {
    pub task: String,
    pub seconds: i64,
}

impl std::fmt::Display for TickText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (h, m, s) = (
            self.seconds / 3600,
            self.seconds % 3600 / 60,
            self.seconds % 60,
        );
        write!(f, "{}: {h:02}:{m:02}:{s:02}", self.task)
    }
}

/// A short message from the tray icon.
#[derive(Clone, Debug, PartialEq)]
pub enum TrayMessage {
    /// The screen locked. Shown even when nothing is tracked, as the Python app does.
    PausedByLock,
    /// The locked time was added to the task.
    TimeAdded { away: TimeDelta },
    /// Startup closed entries a crash left open.
    Recovered { count: usize },
    /// Today is a weekend day or a holiday.
    DayOff { date: NaiveDate, calendar: Calendar },
}

impl TrayMessage {
    /// Title and body.
    pub fn text(&self, lang: Lang) -> (String, String) {
        let (title, body) = match self {
            TrayMessage::PausedByLock => ("tray.paused_title", tr(lang, "tray.paused_msg").into()),
            TrayMessage::TimeAdded { away } => {
                let minutes = format!("{:.1}", away.num_milliseconds() as f64 / 60_000.0);
                let minutes = match lang {
                    Lang::En => minutes,
                    Lang::De => minutes.replace('.', ","),
                };
                (
                    "tray.time_added_title",
                    tr_args(lang, "tray.time_added_msg", &[("minutes", &minutes)]),
                )
            }
            TrayMessage::Recovered { count } => (
                "tray.recovered_title",
                tr_args(lang, "tray.recovered_msg", &[("count", count)]),
            ),
            TrayMessage::DayOff { date, calendar } => (
                "tray.day_off_title",
                match calendar.holiday_name(*date, lang) {
                    Some(name) => tr_args(lang, "tray.holiday_msg", &[("name", &name)]),
                    None => tr(lang, "tray.weekend_msg").to_owned(),
                },
            ),
        };
        (tr(lang, title).to_owned(), body)
    }
}

/// What one event changed: writes for the database, then effects for the app.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    pub writes: Vec<Write>,
    pub effects: Vec<Effect>,
}

/// The tasks a database without active tasks starts with, as the Python app creates them.
const DEFAULT_TASKS: [(&str, &str); 3] = [
    ("General Admin", "Administrative work"),
    ("Software Development", "Coding and development"),
    ("Meetings", "Meetings and calls"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Timer {
    rules: TimerRules,
    state: State,
}

impl Timer {
    /// The timer of a process that just started, idle, with the startup steps:
    ///
    /// 1. Create the default tasks when no task is active.
    /// 2. Tell the user when today is a weekend day or a holiday.
    /// 3. Close every entry a crash left open at its last heartbeat (quirk 16). An entry the
    ///    Python app left open has no heartbeat and closes at its start plus its last saved
    ///    duration. Notes stay as they are.
    ///
    /// `books` must hold every entry left open, whatever day it started.
    pub fn startup(rules: TimerRules, books: &Books, now: DateTime<Utc>) -> (Timer, Step) {
        let mut step = Step::default();
        if books.tasks.iter().all(Task::is_archived) {
            step.writes
                .extend(DEFAULT_TASKS.iter().map(|(name, description)| {
                    Write::CreateTask(NewTask {
                        description: Some((*description).to_owned()),
                        ..NewTask::new(*name, now)
                    })
                }));
        }
        let today = rules.date(now);
        if !rules.work.calendar.is_working_day(today) {
            step.effects.push(Effect::Tray(TrayMessage::DayOff {
                date: today,
                calendar: rules.work.calendar,
            }));
        }
        let open: Vec<&TimeEntry> = books.entries.iter().filter(|e| e.is_running()).collect();
        for entry in &open {
            let saved = entry.start + TimeDelta::seconds(entry.duration_seconds.max(0));
            step.writes.push(Write::Close {
                entry: OpenEntry {
                    task: entry.task_id,
                    since: entry.start,
                },
                end: entry.heartbeat_at.unwrap_or(saved).max(entry.start),
            });
        }
        if !open.is_empty() {
            step.effects
                .push(Effect::Tray(TrayMessage::Recovered { count: open.len() }));
        }
        let timer = Timer {
            rules,
            state: State::Idle,
        };
        (timer, step)
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn rules(&self) -> &TimerRules {
        &self.rules
    }

    /// New preferences apply from the next event on.
    pub fn set_rules(&mut self, rules: TimerRules) {
        self.rules = rules;
    }

    /// Runs `event`, which happened at `now`. `books` is what the database holds before it.
    pub fn handle(&mut self, event: &Event, now: DateTime<Utc>, books: &Books) -> Step {
        let mut step = Step::default();
        match event {
            Event::Start(task) => self.start(*task, now, books, &mut step),
            Event::StartByName { name, restore } => {
                self.start_by_name(name, *restore, now, books, &mut step)
            }
            Event::Stop => self.stop(now, books, &mut step),
            Event::Tick => self.tick(now, books, &mut step),
            Event::Lock => self.lock(now, books, &mut step),
            Event::Unlock { choice } => self.unlock(*choice, now, books, &mut step),
        }
        step
    }

    fn start(&mut self, task: TaskId, now: DateTime<Utc>, books: &Books, step: &mut Step) {
        if books.task(task).is_none() {
            return;
        }
        self.stop(now, books, step);
        self.open(task, now, step);
    }

    fn open(&mut self, task: TaskId, now: DateTime<Utc>, step: &mut Step) {
        step.writes.push(Write::Open { task, start: now });
        step.effects.push(Effect::Started { task });
        self.state = State::Running {
            entry: OpenEntry { task, since: now },
            heartbeat_at: now,
            checked_at: now,
        };
    }

    fn start_by_name(
        &mut self,
        name: &str,
        restore: Option<bool>,
        now: DateTime<Utc>,
        books: &Books,
        step: &mut Step,
    ) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let found = books
            .tasks
            .iter()
            .filter(|task| names_match(&task.name, name))
            .min_by_key(|task| (task.is_archived(), task.id));
        match (found, restore) {
            (Some(task), _) if !task.is_archived() => self.start(task.id, now, books, step),
            (Some(task), None) => step.effects.push(Effect::AskRestore {
                task: task.id,
                name: task.name.clone(),
            }),
            (Some(task), Some(true)) => step.writes.push(Write::RestoreTask(task.id)),
            (Some(_), Some(false)) => {}
            (None, _) => step.writes.push(Write::CreateTask(NewTask::new(name, now))),
        }
    }

    /// Ends the running entry: now, or where the lock began when paused. An unanswered lock
    /// never counts as work.
    fn stop(&mut self, now: DateTime<Utc>, books: &Books, step: &mut Step) {
        let (entry, end) = match self.state {
            State::Idle => return,
            State::Running { entry, .. } => (entry, now),
            State::Paused { entry, locked_at } => (entry, locked_at),
        };
        self.close(entry, end, now, books, step);
        self.state = State::Idle;
    }

    fn close(
        &self,
        entry: OpenEntry,
        end: DateTime<Utc>,
        now: DateTime<Utc>,
        books: &Books,
        step: &mut Step,
    ) {
        let end = end.max(entry.since);
        step.writes.push(Write::Close { entry, end });
        // The running entry is the only one without an end, so counting up to `end` counts it
        // as ended there.
        let total_seconds = self.today(books, end, now).task(entry.task);
        step.effects.push(Effect::Stopped {
            task: entry.task,
            total_seconds,
        });
    }

    fn tick(&mut self, now: DateTime<Utc>, books: &Books, step: &mut Step) {
        let State::Running {
            entry,
            heartbeat_at,
            checked_at,
        } = self.state
        else {
            return;
        };
        let today = self.today(books, now, now);
        if let Some(task) = books.task(entry.task) {
            step.effects.push(Effect::Tick(TickText {
                task: task.name.clone(),
                seconds: today.task(entry.task),
            }));
        }
        self.check_day(checked_at, now, &today, books, step);
        let heartbeat_at = if now - heartbeat_at >= HEARTBEAT {
            step.writes.push(Write::Heartbeat { entry, at: now });
            now
        } else {
            heartbeat_at
        };
        self.state = State::Running {
            entry,
            heartbeat_at,
            checked_at: now,
        };
    }

    /// Notifies when today's time crosses the target or the limit between `from` and `to`.
    /// `after` is today's time at `to`. Totals are of the local day of `to`, so after midnight
    /// the new day starts below both.
    fn check_day(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        after: &Today,
        books: &Books,
        step: &mut Step,
    ) {
        let before = self.today(books, from, to);
        let target = self.rules.work.target_on(self.rules.date(to));
        let balance = |totals: DayTotals| DayBalance { totals, target }.overtime();
        if balance(before.day) < 0 && balance(after.day) >= 0 {
            step.effects.push(Effect::TargetReached {
                target_seconds: target,
            });
        }
        let limit = self.rules.work.max_daily_seconds;
        if before.day.work < limit && after.day.work >= limit {
            step.effects.push(Effect::LimitReached {
                limit_seconds: limit,
            });
        }
    }

    fn lock(&mut self, now: DateTime<Utc>, books: &Books, step: &mut Step) {
        if !self.rules.pause_on_lock {
            return;
        }
        match self.state {
            State::Idle => {}
            State::Running {
                entry, checked_at, ..
            } => {
                self.check_day(checked_at, now, &self.today(books, now, now), books, step);
                step.writes.push(Write::Heartbeat { entry, at: now });
                step.effects.push(Effect::Paused { task: entry.task });
                self.state = State::Paused {
                    entry,
                    locked_at: now,
                };
            }
            State::Paused { .. } => return,
        }
        step.effects.push(Effect::Tray(TrayMessage::PausedByLock));
    }

    fn unlock(&mut self, choice: Option<Away>, now: DateTime<Utc>, books: &Books, step: &mut Step) {
        let State::Paused { entry, locked_at } = self.state else {
            return;
        };
        let away = now - locked_at;
        let choice = match choice {
            Some(choice) => choice,
            None if away < self.rules.threshold => {
                self.resume(entry, locked_at, now, step);
                return;
            }
            None if self.rules.ask_on_unlock => {
                step.effects.push(Effect::AskAway { away });
                return;
            }
            None => self.rules.unlock_default,
        };
        match choice {
            Away::Work => {
                step.writes.push(Write::MarkHandled { entry });
                step.effects
                    .push(Effect::Tray(TrayMessage::TimeAdded { away }));
                self.resume(entry, locked_at, now, step);
            }
            Away::Break => {
                self.close(entry, locked_at, now, books, step);
                self.open(entry.task, now, step);
            }
        }
    }

    /// Tracking goes on in the same entry, and the locked time counts.
    fn resume(
        &mut self,
        entry: OpenEntry,
        locked_at: DateTime<Utc>,
        now: DateTime<Utc>,
        step: &mut Step,
    ) {
        step.writes.push(Write::Heartbeat { entry, at: now });
        step.effects.push(Effect::Resumed { task: entry.task });
        self.state = State::Running {
            entry,
            heartbeat_at: now,
            checked_at: locked_at,
        };
    }

    /// The totals of the local day of `now`, counting the running entry up to `upto`.
    fn today(&self, books: &Books, upto: DateTime<Utc>, now: DateTime<Utc>) -> Today {
        let date = self.rules.date(now);
        let parts = segments(&books.entries, &books.tasks, self.rules.zone, upto);
        let on_date: Vec<_> = parts.into_iter().filter(|s| s.date == date).collect();
        Today {
            day: DayTotals::on(date, &on_date),
            by_task: on_date.iter().map(|s| (s.task_id, s.seconds)).collect(),
        }
    }
}

/// One local day's time: by kind, and by task.
struct Today {
    day: DayTotals,
    by_task: Vec<(TaskId, i64)>,
}

impl Today {
    fn task(&self, task: TaskId) -> i64 {
        self.by_task
            .iter()
            .filter(|(id, _)| *id == task)
            .map(|(_, seconds)| seconds)
            .sum()
    }
}
