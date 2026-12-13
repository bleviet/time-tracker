//! What the user can ask for from a menu, and the menus built from it.
//!
//! The tray menu and the timer window's context menu are lists of [`MenuEntry`] built here
//! from the timer state, so both show the same commands. A window that lands in a later PR
//! (history in PR 11; reports, tasks, accounting and settings in PR 12) turns its command on
//! in [`Command::available`] and handles it in `App::run_command`.

use tt_core::i18n::{Lang, tr, tr_args};
use tt_core::model::TaskId;
use tt_core::timer::State;

use crate::view::Snapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    ShowTimer,
    HideTimer,
    Start(TaskId),
    Stop,
    History,
    Reports,
    Tasks,
    Accounting,
    Settings,
    Quit,
}

/// How many recent tasks the menus list.
pub const RECENT_IN_MENU: usize = 5;

impl Command {
    /// Whether this build has the window the command opens.
    pub fn available(self) -> bool {
        !matches!(
            self,
            Command::History
                | Command::Reports
                | Command::Tasks
                | Command::Accounting
                | Command::Settings
        )
    }

    /// The menu id: stable text that [`Command::parse`] reads back.
    pub fn id(self) -> String {
        match self {
            Command::ShowTimer => "show".into(),
            Command::HideTimer => "hide".into(),
            Command::Start(TaskId(id)) => format!("start:{id}"),
            Command::Stop => "stop".into(),
            Command::History => "history".into(),
            Command::Reports => "reports".into(),
            Command::Tasks => "tasks".into(),
            Command::Accounting => "accounting".into(),
            Command::Settings => "settings".into(),
            Command::Quit => "quit".into(),
        }
    }

    pub fn parse(id: &str) -> Option<Command> {
        if let Some(task) = id.strip_prefix("start:") {
            return task.parse().ok().map(|id| Command::Start(TaskId(id)));
        }
        Some(match id {
            "show" => Command::ShowTimer,
            "hide" => Command::HideTimer,
            "stop" => Command::Stop,
            "history" => Command::History,
            "reports" => Command::Reports,
            "tasks" => Command::Tasks,
            "accounting" => Command::Accounting,
            "settings" => Command::Settings,
            "quit" => Command::Quit,
            _ => return None,
        })
    }

    /// The label of a command that opens a window, in `lang`.
    fn window_label(self, lang: Lang) -> Option<&'static str> {
        let key = match self {
            Command::History => "main.history",
            Command::Reports => "report.title",
            Command::Tasks => "task_mgmt.title",
            Command::Accounting => "acc_mgmt.title",
            Command::Settings => "main.settings",
            _ => return None,
        };
        Some(tr(lang, key))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MenuEntry {
    Item {
        label: String,
        command: Command,
        /// `Some` for an entry with a check mark: a recent task, checked while it is tracked.
        checked: Option<bool>,
    },
    Separator,
}

impl MenuEntry {
    fn item(label: impl Into<String>, command: Command) -> MenuEntry {
        MenuEntry::Item {
            label: label.into(),
            command,
            checked: None,
        }
    }
}

/// The tray menu: show or hide the timer window, stop, the recent tasks, the windows, quit.
pub fn tray_menu(s: &Snapshot) -> Vec<MenuEntry> {
    let lang = s.lang;
    let mut menu = vec![if s.timer_visible {
        MenuEntry::item(tr(lang, "main.hide"), Command::HideTimer)
    } else {
        MenuEntry::item(tr(lang, "tray.show_window"), Command::ShowTimer)
    }];
    menu.push(MenuEntry::Separator);
    menu.extend(task_entries(s));
    let windows: Vec<MenuEntry> = [
        Command::History,
        Command::Reports,
        Command::Tasks,
        Command::Accounting,
        Command::Settings,
    ]
    .into_iter()
    .filter(|c| c.available())
    .filter_map(|c| Some(MenuEntry::item(c.window_label(lang)?, c)))
    .collect();
    if !windows.is_empty() {
        menu.push(MenuEntry::Separator);
        menu.extend(windows);
    }
    menu.push(MenuEntry::Separator);
    menu.push(MenuEntry::item(tr(lang, "tray.quit"), Command::Quit));
    menu
}

/// The timer window's right-click menu: the tray menu without separators, since that menu
/// comes from a flat model.
pub fn context_menu(s: &Snapshot) -> Vec<MenuEntry> {
    tray_menu(s)
        .into_iter()
        .filter(|e| !matches!(e, MenuEntry::Separator))
        .collect()
}

/// "Stop <task>" while a task is tracked, then the recent tasks. The tracked one is checked,
/// and choosing it stops it, as unchecking would.
fn task_entries(s: &Snapshot) -> Vec<MenuEntry> {
    let tracked = match s.state {
        State::Idle => None,
        State::Running { entry, .. } | State::Paused { entry, .. } => Some(entry.task),
    };
    let mut entries = Vec::new();
    if let Some(name) = tracked.and_then(|id| s.task_name(id)) {
        entries.push(MenuEntry::item(
            tr_args(s.lang, "tray.stop_task", &[("task", &name)]),
            Command::Stop,
        ));
    }
    entries.extend(
        s.recent
            .iter()
            .take(RECENT_IN_MENU)
            .filter_map(|&id| Some((id, s.task_name(id)?)))
            .map(|(id, name)| MenuEntry::Item {
                label: name.to_owned(),
                command: if tracked == Some(id) {
                    Command::Stop
                } else {
                    Command::Start(id)
                },
                checked: Some(tracked == Some(id)),
            }),
    );
    entries
}
