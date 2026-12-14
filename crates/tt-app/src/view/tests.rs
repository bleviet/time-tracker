use chrono::{DateTime, TimeDelta, Utc};
use tt_core::i18n::Lang;
use tt_core::model::{NewTask, Task, TaskId};
use tt_core::timer::{Effect, OpenEntry, State, TickText, TrayMessage};

use super::*;
use crate::commands::{Command, MenuEntry, context_menu, tray_menu};

fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

fn task(id: i64, name: &str) -> Task {
    let created = at("2026-03-10T08:00:00Z");
    let new = NewTask::new(name, created);
    Task {
        id: TaskId(id),
        name: new.name,
        description: None,
        kind: new.kind,
        accounting_id: None,
        created_at: created,
        archived_at: None,
    }
}

fn running(task: i64) -> State {
    let since = at("2026-03-10T08:00:00Z");
    State::Running {
        entry: OpenEntry {
            task: TaskId(task),
            since,
        },
        heartbeat_at: since,
        checked_at: since,
    }
}

fn paused(task: i64) -> State {
    State::Paused {
        entry: OpenEntry {
            task: TaskId(task),
            since: at("2026-03-10T08:00:00Z"),
        },
        locked_at: at("2026-03-10T09:00:00Z"),
    }
}

struct Fixture {
    tasks: Vec<Task>,
    recent: Vec<TaskId>,
}

impl Fixture {
    fn new() -> Fixture {
        Fixture {
            tasks: vec![task(1, "Software Development"), task(2, "Meetings")],
            recent: vec![TaskId(2), TaskId(1)],
        }
    }

    fn snapshot(&self, lang: Lang, state: State) -> Snapshot<'_> {
        Snapshot {
            lang,
            state,
            tasks: &self.tasks,
            recent: &self.recent,
            task_seconds: 3725,
            today_seconds: 5 * 3600 + 12 * 60 + 59,
            show_seconds: true,
            timer_visible: true,
        }
    }
}

fn labels(menu: &[MenuEntry]) -> Vec<String> {
    menu.iter()
        .map(|e| match e {
            MenuEntry::Item {
                label,
                checked: Some(true),
                ..
            } => format!("[x] {label}"),
            MenuEntry::Item {
                label,
                checked: Some(false),
                ..
            } => format!("[ ] {label}"),
            MenuEntry::Item { label, .. } => label.clone(),
            MenuEntry::Separator => "---".into(),
        })
        .collect()
}

fn command(menu: &[MenuEntry], label: &str) -> Command {
    menu.iter()
        .find_map(|e| match e {
            MenuEntry::Item {
                label: l, command, ..
            } if l == label => Some(*command),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no menu entry {label:?}"))
}

#[test]
fn clock_counts_hours_past_a_day() {
    assert_eq!(clock(0), "00:00:00");
    assert_eq!(clock(3725), "01:02:05");
    assert_eq!(clock(100 * 3600 + 59), "100:00:59");
    assert_eq!(clock(-5), "00:00:00");
    assert_eq!(clock_minutes(5 * 3600 + 12 * 60 + 59), "05:12");
}

#[test]
fn clock_matches_the_timer_tick_text() {
    for seconds in [0, 59, 3725, 86_399] {
        let tick = TickText {
            task: "X".into(),
            seconds,
        };
        assert_eq!(tick.to_string(), format!("X: {}", clock(seconds)));
    }
}

#[test]
fn tray_icon_follows_the_timer_state() {
    assert_eq!(tray_icon(&State::Idle), TrayIcon::Idle);
    assert_eq!(tray_icon(&running(1)), TrayIcon::Running);
    assert_eq!(tray_icon(&paused(1)), TrayIcon::Paused);
}

#[test]
fn tooltip_is_ready_when_idle_and_the_tick_text_while_tracking() {
    let f = Fixture::new();
    assert_eq!(
        tooltip(&f.snapshot(Lang::En, State::Idle)),
        "Time Tracker Ready"
    );
    assert_eq!(
        tooltip(&f.snapshot(Lang::De, State::Idle)),
        "Zeiterfassung bereit"
    );
    assert_eq!(
        tooltip(&f.snapshot(Lang::En, running(2))),
        "Meetings: 01:02:05"
    );
    assert_eq!(
        tooltip(&f.snapshot(Lang::De, paused(2))),
        "Meetings: 01:02:05 (Pausiert)"
    );
    let no_seconds = Snapshot {
        show_seconds: false,
        ..f.snapshot(Lang::En, running(2))
    };
    assert_eq!(tooltip(&no_seconds), "Meetings: 01:02");
}

#[test]
fn timer_window_shows_zero_while_idle_and_the_task_time_while_tracking() {
    let f = Fixture::new();
    let idle = timer_view(&f.snapshot(Lang::En, State::Idle));
    assert_eq!(
        idle,
        TimerView {
            time: "00:00:00".into(),
            today: "05:12".into(),
            tracking: false,
            paused: false,
        }
    );
    let tracking = timer_view(&f.snapshot(Lang::En, running(1)));
    assert_eq!(
        (tracking.time.as_str(), tracking.tracking),
        ("01:02:05", true)
    );
    let locked = timer_view(&f.snapshot(Lang::En, paused(1)));
    assert!(locked.tracking && locked.paused);
}

#[test]
fn idle_tray_menu_lists_recent_tasks_unchecked_and_the_finished_windows() {
    let f = Fixture::new();
    let menu = tray_menu(&f.snapshot(Lang::En, State::Idle));
    assert_eq!(
        labels(&menu),
        [
            "Hide",
            "---",
            "[ ] Meetings",
            "[ ] Software Development",
            "---",
            "History",
            "Generate Monthly Report",
            "Manage Tasks",
            "Manage Accounting",
            "Settings",
            "---",
            "Quit"
        ]
    );
    assert_eq!(command(&menu, "Meetings"), Command::Start(TaskId(2)));
    assert_eq!(command(&menu, "Manage Tasks"), Command::Tasks);
    assert_eq!(command(&menu, "History"), Command::History);
    assert_eq!(command(&menu, "Quit"), Command::Quit);
}

#[test]
fn tracking_tray_menu_offers_stop_and_checks_the_tracked_task() {
    let f = Fixture::new();
    let hidden = Snapshot {
        timer_visible: false,
        ..f.snapshot(Lang::De, running(1))
    };
    let menu = tray_menu(&hidden);
    assert_eq!(
        labels(&menu),
        [
            "Fenster anzeigen",
            "---",
            "Software Development stoppen",
            "[ ] Meetings",
            "[x] Software Development",
            "---",
            "Verlauf",
            "Monatsbericht erstellen",
            "Aufgaben verwalten",
            "Kontierung verwalten",
            "Einstellungen",
            "---",
            "Beenden"
        ]
    );
    assert_eq!(command(&menu, "Fenster anzeigen"), Command::ShowTimer);
    assert_eq!(
        command(&menu, "Software Development stoppen"),
        Command::Stop
    );
    assert_eq!(command(&menu, "Software Development"), Command::Stop);
    assert_eq!(command(&menu, "Meetings"), Command::Start(TaskId(2)));
}

#[test]
fn paused_menu_still_offers_stop() {
    let f = Fixture::new();
    let menu = tray_menu(&f.snapshot(Lang::En, paused(2)));
    assert_eq!(command(&menu, "Stop Meetings"), Command::Stop);
}

#[test]
fn context_menu_is_the_tray_menu_without_separators() {
    let f = Fixture::new();
    let snapshot = f.snapshot(Lang::En, running(2));
    let flat = context_menu(&snapshot);
    assert!(!flat.contains(&MenuEntry::Separator));
    let tray: Vec<MenuEntry> = tray_menu(&snapshot)
        .into_iter()
        .filter(|e| *e != MenuEntry::Separator)
        .collect();
    assert_eq!(flat, tray);
}

#[test]
fn every_command_id_reads_back() {
    let all = [
        Command::ShowTimer,
        Command::HideTimer,
        Command::Start(TaskId(42)),
        Command::Stop,
        Command::History,
        Command::Reports,
        Command::Tasks,
        Command::Accounting,
        Command::Settings,
        Command::Tutorial,
        Command::Quit,
    ];
    for command in all {
        assert_eq!(Command::parse(&command.id()), Some(command));
    }
    assert_eq!(Command::parse("start:x"), None);
    assert_eq!(Command::parse("nope"), None);
}

#[test]
fn effects_map_to_what_the_shell_shows() {
    let f = Fixture::new();
    let react_en = |e: &Effect| react(e, Lang::En, &f.tasks);
    assert_eq!(
        react_en(&Effect::AskAway {
            away: TimeDelta::minutes(6)
        }),
        Some(Reaction::AskAway(TimeDelta::minutes(6)))
    );
    assert_eq!(
        react_en(&Effect::AskRestore {
            task: TaskId(9),
            name: "Old Migration".into()
        }),
        Some(Reaction::AskRestore {
            name: "Old Migration".into()
        })
    );
    assert_eq!(
        react_en(&Effect::Started { task: TaskId(2) }),
        Some(Reaction::ShowTask("Meetings".into()))
    );
    assert_eq!(
        react_en(&Effect::Stopped {
            task: TaskId(2),
            total_seconds: 60
        }),
        Some(Reaction::ClearTask)
    );
    let Some(Reaction::Notify(target)) = react_en(&Effect::TargetReached {
        target_seconds: 8 * 3600,
    }) else {
        panic!("target reached shows a notice");
    };
    assert_eq!(target.title, "Target Reached!");
    assert!(!target.warning);
    let Some(Reaction::Notify(limit)) = react(
        &Effect::LimitReached {
            limit_seconds: 10 * 3600,
        },
        Lang::De,
        &f.tasks,
    ) else {
        panic!("limit reached shows a notice");
    };
    assert_eq!(limit.title, "Höchstarbeitszeit erreicht!");
    assert!(limit.warning);
    assert_eq!(
        react_en(&Effect::Tray(TrayMessage::PausedByLock)),
        Some(Reaction::Notify(Notice {
            title: "Paused".into(),
            body: "Tracking paused (screen locked)".into(),
            warning: false,
        }))
    );
    for quiet in [
        Effect::Tick(TickText {
            task: "Meetings".into(),
            seconds: 1,
        }),
        Effect::Paused { task: TaskId(2) },
        Effect::Resumed { task: TaskId(2) },
        Effect::TaskAdded(task(4, "New")),
    ] {
        assert_eq!(react_en(&quiet), None, "{quiet:?}");
    }
}

#[test]
fn away_message_uses_the_language_decimal_separator() {
    let away = TimeDelta::seconds(6 * 60 + 15);
    assert_eq!(
        away_message(away, Lang::En),
        "You were away for 6.2 minutes."
    );
    assert_eq!(
        away_message(away, Lang::De),
        "Sie waren für 6,2 Minuten abwesend."
    );
}

#[test]
fn restore_question_names_the_task() {
    assert_eq!(
        restore_question("Old Migration", Lang::En),
        "Task 'Old Migration' is currently archived. Do you want to restore it?"
    );
}
