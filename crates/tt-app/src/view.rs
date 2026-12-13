//! What the windows and the tray show, as pure functions of the timer state and the day's
//! numbers. The shell recomputes these after every message and hands them to Slint and the
//! tray, which skip what did not change.

use chrono::TimeDelta;
use tt_core::i18n::{Lang, tr, tr_args};
use tt_core::model::{Task, TaskId};
use tt_core::timer::{Effect, State, TickText};

/// Everything the views read. `tasks` holds archived tasks too, so a tracked task that was
/// archived meanwhile still has a name.
#[derive(Clone, Copy, Debug)]
pub struct Snapshot<'a> {
    pub lang: Lang,
    pub state: State,
    pub tasks: &'a [Task],
    /// Active tasks, most recently tracked first.
    pub recent: &'a [TaskId],
    /// The tracked task's time today.
    pub task_seconds: i64,
    /// Today's working time, every task of kind work.
    pub today_seconds: i64,
    pub show_seconds: bool,
    pub timer_visible: bool,
}

impl Snapshot<'_> {
    pub fn task_name(&self, id: TaskId) -> Option<&str> {
        self.tasks
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.name.as_str())
    }

    pub fn tracked(&self) -> Option<TaskId> {
        match self.state {
            State::Idle => None,
            State::Running { entry, .. } | State::Paused { entry, .. } => Some(entry.task),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayIcon {
    Idle,
    Running,
    Paused,
}

pub fn tray_icon(state: &State) -> TrayIcon {
    match state {
        State::Idle => TrayIcon::Idle,
        State::Running { .. } => TrayIcon::Running,
        State::Paused { .. } => TrayIcon::Paused,
    }
}

/// `HH:MM:SS`; hours grow past two digits.
pub fn clock(seconds: i64) -> String {
    let s = seconds.max(0);
    format!("{:02}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
}

/// `HH:MM`, whole minutes cut off.
pub fn clock_minutes(seconds: i64) -> String {
    let s = seconds.max(0);
    format!("{:02}:{:02}", s / 3600, s % 3600 / 60)
}

/// The tray tooltip: "Time Tracker Ready" when idle, the Python tick text
/// (`Meetings: 01:02:03`) while tracking, with "Paused" while the screen is locked.
pub fn tooltip(s: &Snapshot) -> String {
    let Some(name) = s.tracked().and_then(|id| s.task_name(id)) else {
        return tr(s.lang, "app.ready").to_owned();
    };
    let text = if s.show_seconds {
        TickText {
            task: name.to_owned(),
            seconds: s.task_seconds,
        }
        .to_string()
    } else {
        format!("{name}: {}", clock_minutes(s.task_seconds))
    };
    match s.state {
        State::Paused { .. } => format!("{text} ({})", tr(s.lang, "tray.paused_title")),
        _ => text,
    }
}

/// The timer window's numbers and state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimerView {
    pub time: String,
    pub today: String,
    pub tracking: bool,
    pub paused: bool,
}

pub fn timer_view(s: &Snapshot) -> TimerView {
    let tracking = s.tracked().is_some();
    TimerView {
        time: clock(if tracking { s.task_seconds } else { 0 }),
        today: clock_minutes(s.today_seconds),
        tracking,
        paused: matches!(s.state, State::Paused { .. }),
    }
}

/// A message from the tray: an OS notification or a balloon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub warning: bool,
}

/// What the shell does about one timer effect, beyond showing the new state.
#[derive(Clone, Debug, PartialEq)]
pub enum Reaction {
    Notify(Notice),
    /// Open the interruption dialog.
    AskAway(TimeDelta),
    /// Ask whether to restore the archived task `name`.
    AskRestore {
        name: String,
    },
    /// A task started: its name goes into the task input, selected.
    ShowTask(String),
    /// Tracking stopped: the task input empties.
    ClearTask,
}

pub fn react(effect: &Effect, lang: Lang, tasks: &[Task]) -> Option<Reaction> {
    if let Some((title, body)) = effect.tray_text(lang) {
        return Some(Reaction::Notify(Notice {
            title,
            body,
            warning: matches!(effect, Effect::LimitReached { .. }),
        }));
    }
    match effect {
        Effect::AskAway { away } => Some(Reaction::AskAway(*away)),
        Effect::AskRestore { name, .. } => Some(Reaction::AskRestore { name: name.clone() }),
        Effect::Started { task } => tasks
            .iter()
            .find(|t| t.id == *task)
            .map(|t| Reaction::ShowTask(t.name.clone())),
        Effect::Stopped { .. } => Some(Reaction::ClearTask),
        _ => None,
    }
}

/// "You were away for 6.0 minutes.", with the language's decimal separator.
pub fn away_message(away: TimeDelta, lang: Lang) -> String {
    let minutes = format!("{:.1}", away.num_milliseconds() as f64 / 60_000.0);
    let minutes = match lang {
        Lang::En => minutes,
        Lang::De => minutes.replace('.', ","),
    };
    tr(lang, "interruption.message").replace("{minutes:.1f}", &minutes)
}

/// The restore question for the archived task `name`.
pub fn restore_question(name: &str, lang: Lang) -> String {
    tr_args(lang, "task.restore_message", &[("name", &name)])
}

#[cfg(test)]
mod tests;
