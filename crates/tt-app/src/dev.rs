//! Scripted live tests, built only with `--features dev-hooks`.
//!
//! With `TT_DEV_CONTROL=<file>` set, the app reads `<file>` once a second, deletes it, runs
//! each line as a command, and writes its state to `<file>.state`. Write the file under
//! another name and rename it into place, so the app never reads half of it.
//!
//! | Line | Does |
//! |---|---|
//! | `start <name>` | what Enter does with `<name>` in the task input |
//! | `type <text>` | what typing `<text>` into the task input does |
//! | `stop` | the stop command |
//! | `advance <seconds>` | moves the app's clock forward |
//! | `answer break` / `answer work` | answers the interruption dialog |
//! | `restore yes` / `restore no` | answers the restore question |
//! | `quit` | the quit command |
//! | `history ...` | the history window: see `history::dev::run` |
//! | `state` | nothing: only writes the state file |
//! | `move <x> <y>` | puts the timer window at physical `x y` (off every monitor simulates an unplugged one) |
//! | `open <reports\|tasks\|accounting\|settings>` | opens the window |
//! | `settings state <CODE>` / `settings autostart <on\|off>` | sets the field in the settings dialog and saves |
//! | `report <matrix\|detailed\|excel> <YYYY-MM> <file>` | the report window's Generate, with `<file>` as the save dialog's answer |
//! | `task create\|archive\|restore <name>` | the task window's New and Save, or Archive and Restore |
//! | `backup create` / `backup restore <file>` / `backup scheduled` | Backup Now, Restore from a file, the scheduled check |
//! | `confirm yes` / `confirm no` | answers the open question |
//! | `message ok` | closes the message dialog |

use std::fs;
use std::path::PathBuf;

use chrono::TimeDelta;
use tt_core::timer::Away;

use crate::commands::Command;
use crate::shell::{App, Msg};

#[derive(Debug, Default)]
pub struct Hooks {
    control: Option<PathBuf>,
}

impl Hooks {
    pub fn from_env() -> Hooks {
        Hooks {
            control: std::env::var_os("TT_DEV_CONTROL").map(PathBuf::from),
        }
    }

    /// The lines of the control file, which is gone afterwards.
    pub fn take(&mut self) -> Vec<String> {
        let Some(control) = &self.control else {
            return Vec::new();
        };
        let taken = control.with_extension("taken");
        if fs::rename(control, &taken).is_err() {
            return Vec::new();
        }
        let text = fs::read_to_string(&taken).unwrap_or_default();
        let _ = fs::remove_file(&taken);
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect()
    }

    pub fn report(&self, state: &str) {
        if let Some(control) = &self.control {
            let _ = fs::write(control.with_extension("state"), format!("{state}\n"));
        }
    }
}

pub fn run(app: &mut App, line: &str) {
    let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
    match verb {
        "start" => app.handle(Msg::Submit(rest.to_owned())),
        "type" => app.handle(Msg::Edited(rest.to_owned())),
        "stop" => app.handle(Msg::Command(Command::Stop)),
        "advance" => match rest.parse() {
            Ok(seconds) => app.clock.advance(TimeDelta::seconds(seconds)),
            Err(_) => eprintln!("dev: bad seconds in {line:?}"),
        },
        "answer" => app.handle(Msg::Away(if rest == "work" {
            Away::Work
        } else {
            Away::Break
        })),
        "restore" => app.handle(Msg::Restore(rest == "yes")),
        "quit" => app.handle(Msg::Command(Command::Quit)),
        "open" => match Command::parse(rest) {
            Some(command) => app.handle(Msg::Command(command)),
            None => eprintln!("dev: unknown window {rest:?}"),
        },
        "settings" => app.dev_settings(rest),
        "report" => app.dev_report(rest),
        "task" => app.dev_task(rest),
        "backup" => app.dev_backup(rest),
        "confirm" => app.handle(Msg::Confirm(rest == "yes")),
        "message" => app.handle(Msg::MessageClosed),
        "history" => crate::history::dev::run(app, rest),
        "move" => app.dev_move(rest),
        "state" => {}
        _ => eprintln!("dev: unknown command {line:?}"),
    }
    eprintln!("dev: {line} -> {}", app.dev_state());
}
