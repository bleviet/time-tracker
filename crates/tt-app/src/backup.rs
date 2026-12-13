//! Backups from the app: the scheduled backup every 30 minutes with a tray message, as the
//! Python tray did, and the settings dialog's Backup Now, Restore and Delete.
//!
//! The list shows the app's own backups, then the Python app's, which can be restored and
//! never deleted: the app writes no file of the Python app.
//!
//! A restore asks first. Then it stops tracking, replaces every row from the file (after
//! `tt_store` copied the database file beside it), saves the file's preferences, and runs the
//! timer's startup steps again, so an entry the file left open is closed at its heartbeat.
//! The message names the safety copy.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use slint::{ComponentHandle, ModelRc, StandardListViewItem, VecModel};
use tt_core::i18n::{Lang, tr, tr_args};
use tt_core::timer::{Event, TimerRules};
use tt_os::DataPaths;
use tt_store::backup::{self, Backup, BackupInfo};
use tt_store::prefs;

use crate::forms::{self, Question};
use crate::shell::{App, Msg as AppMsg, dispatch};
use crate::view::Notice;

/// How often the app checks whether a scheduled backup is due.
pub const CHECK_EVERY: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// Run the scheduled backup if it is due.
    Scheduled,
    Create,
    /// Restore the chosen backup, or one picked in a file dialog.
    Restore,
    /// The file to restore, before the question.
    RestoreFrom(Option<PathBuf>),
    /// The question was answered yes.
    RestoreConfirmed(PathBuf),
    Delete,
    DeleteConfirmed(PathBuf),
    Refresh,
}

/// Checks at once and then every [`CHECK_EVERY`].
pub fn start_schedule(timer: &slint::Timer) {
    timer.start(slint::TimerMode::Repeated, CHECK_EVERY, || {
        dispatch(AppMsg::Backup(Msg::Scheduled))
    });
    crate::shell::post(AppMsg::Backup(Msg::Scheduled));
}

/// `12.3 KB`, with the language's decimal separator, as the Python dialog wrote sizes.
pub fn size_text(bytes: u64, lang: Lang) -> String {
    let mut size = bytes as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB"] {
        if size < 1024.0 {
            break;
        }
        size /= 1024.0;
        unit = next;
    }
    let text = format!("{size:.1} {unit}");
    match lang {
        Lang::En => text,
        Lang::De => text.replace('.', ","),
    }
}

/// A backup in the settings dialog's list.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub path: PathBuf,
    pub info: BackupInfo,
    /// A backup the Python app wrote: it can be restored, not deleted.
    pub python: bool,
}

/// The backups in `own`, newest first, then those in `python` unless it is the same folder.
pub fn listed(own: &Path, python: &Path) -> Vec<Listed> {
    let mut rows = in_folder(own, false);
    if python != own {
        rows.extend(in_folder(python, true));
    }
    rows
}

fn in_folder(dir: &Path, python: bool) -> Vec<Listed> {
    backup::list_backups(dir)
        .unwrap_or_default()
        .into_iter()
        .map(|info| Listed {
            path: dir.join(&info.file_name),
            info,
            python,
        })
        .collect()
}

/// The Python app's backup folder: the `backup_directory` of its preferences, else its
/// default. Reads the preferences file and writes nothing.
pub fn python_dir(paths: &DataPaths) -> PathBuf {
    let python = paths.python();
    prefs::load(&python.preferences)
        .ok()
        .and_then(|loaded| loaded.prefs.backup_directory)
        .unwrap_or(python.backups_dir)
}

/// One line per backup: `2026-10-30 17:00:00 (12.3 KB)`, and which app wrote it when it is
/// the Python app.
pub fn list_rows(backups: &[Listed], lang: Lang) -> Vec<String> {
    backups
        .iter()
        .map(|b| {
            let when = match lang {
                Lang::En => b.info.taken_at.format("%Y-%m-%d %H:%M:%S"),
                Lang::De => b.info.taken_at.format("%d.%m.%Y %H:%M:%S"),
            };
            let size = size_text(b.info.size_bytes, lang);
            match b.python {
                false => format!("{when} ({size})"),
                true => format!("{when} ({size}, {})", tr(lang, "backup.previous_app")),
            }
        })
        .collect()
}

/// The restore result for the message: counts, then the safety copy.
pub fn restored_text(restored: &backup::Restored, lang: Lang) -> String {
    let mut text = format!(
        "{}\n\n{}:\n- {}: {}\n- {}: {}\n- {}: {}",
        tr(lang, "settings.restore_complete_msg"),
        tr(lang, "settings.restore_details"),
        tr(lang, "backup.count_profiles"),
        restored.accountings,
        tr(lang, "backup.count_tasks"),
        restored.tasks,
        tr(lang, "backup.count_entries"),
        restored.entries,
    );
    if let Some(copy) = &restored.safety_copy {
        text.push_str("\n\n");
        text.push_str(&tr_args(
            lang,
            "backup.safety_copy",
            &[("path", &copy.display())],
        ));
    }
    text
}

impl App {
    pub(crate) fn backup_msg(&mut self, msg: Msg, now: DateTime<Utc>) {
        let lang = self.lang;
        match msg {
            Msg::Scheduled => self.scheduled_backup(now),
            Msg::Create => {
                let dir = self.backup_dir();
                let local = now.with_timezone(&self.zone);
                match backup::create_backup(&self.store, &self.prefs, &dir, local) {
                    Ok(path) => {
                        self.prefs.last_backup_date = Some(local.date_naive());
                        self.save_prefs();
                        self.refresh_backups();
                        self.relabel_settings();
                        let text = format!(
                            "{}\n{}",
                            tr(lang, "settings.backup_complete_msg"),
                            path.display()
                        );
                        self.show_message(tr(lang, "settings.backup_complete_title"), &text);
                    }
                    Err(e) => self.show_message(
                        tr(lang, "settings.backup_failed_title"),
                        &format!("{}\n{e}", tr(lang, "settings.backup_failed_msg")),
                    ),
                }
            }
            Msg::Restore => match self.chosen_backup() {
                Some(chosen) => self.backup_msg(Msg::RestoreFrom(Some(chosen.path)), now),
                None => {
                    let Some(settings) = &self.forms.settings else {
                        return;
                    };
                    let dir = self.backup_dir();
                    let dialog = forms::file_dialog(
                        settings.window.window(),
                        tr(lang, "settings.backup_select_file"),
                        Some(&dir),
                    )
                    .add_filter(tr(lang, "backup.filter"), &["json"])
                    .pick_file();
                    forms::wait_for_dialog(dialog, |path| AppMsg::Backup(Msg::RestoreFrom(path)));
                }
            },
            Msg::RestoreFrom(None) => {}
            Msg::RestoreFrom(Some(path)) => {
                // Read it now, so a file that is not a backup fails before the question.
                if let Err(e) = Backup::read(&path) {
                    return self.restore_failed(&e.to_string());
                }
                let file = path.file_name().unwrap_or_default().to_string_lossy();
                let message = format!("{}\n\n{file}", tr(lang, "settings.restore_confirm_msg"));
                let question = Question::yes_no(
                    lang,
                    tr(lang, "settings.restore_confirm_title"),
                    message,
                    AppMsg::Backup(Msg::RestoreConfirmed(path)),
                );
                self.forms.confirm.ask(self.look, question);
            }
            Msg::RestoreConfirmed(path) => self.restore(&path, now),
            Msg::Delete => {
                if let Some(Listed {
                    path,
                    python: false,
                    ..
                }) = self.chosen_backup()
                {
                    let file = path.file_name().unwrap_or_default().to_string_lossy();
                    let message = format!("{}\n\n{file}", tr(lang, "settings.delete_confirm_msg"));
                    let question = Question::yes_no(
                        lang,
                        tr(lang, "settings.delete_confirm_title"),
                        message,
                        AppMsg::Backup(Msg::DeleteConfirmed(path)),
                    );
                    self.forms.confirm.ask(self.look, question);
                }
            }
            Msg::DeleteConfirmed(path) => {
                if let Err(e) = std::fs::remove_file(&path) {
                    self.show_error(&format!("{}\n{e}", tr(lang, "settings.delete_failed_msg")));
                }
                self.refresh_backups();
            }
            Msg::Refresh => self.refresh_backups(),
        }
    }

    /// The backup when it is due, then a tray message. A failure says so in the tray and is
    /// tried again at the next check.
    fn scheduled_backup(&mut self, now: DateTime<Utc>) {
        let lang = self.lang;
        let local = now.with_timezone(&self.zone);
        let default_dir = self.paths.backups_dir();
        let notice = match backup::run_scheduled(&self.store, &mut self.prefs, &default_dir, local)
        {
            Ok(None) => return,
            Ok(Some(_)) => {
                self.save_prefs();
                self.relabel_settings();
                self.refresh_backups();
                Notice {
                    title: tr(lang, "backup.auto_done_title").to_owned(),
                    body: tr(lang, "backup.auto_done_msg").to_owned(),
                    warning: false,
                }
            }
            Err(e) => Notice {
                title: tr(lang, "backup.auto_failed_title").to_owned(),
                body: tr_args(lang, "backup.auto_failed_msg", &[("error", &e)]),
                warning: true,
            },
        };
        self.notify(notice);
    }

    fn restore(&mut self, path: &Path, now: DateTime<Utc>) {
        let backup = match Backup::read(path) {
            Ok(backup) => backup,
            Err(e) => return self.restore_failed(&e.to_string()),
        };
        self.timer_event(Event::Stop, now);
        let local = now.with_timezone(&self.zone);
        let restored = match self.store.restore(&backup, local) {
            Ok(restored) => restored,
            Err(e) => return self.restore_failed(&e.to_string()),
        };
        if let Some(prefs) = backup.preferences {
            self.apply_prefs(prefs);
            self.save_prefs();
            // A later Save in the open dialog keeps the restored preferences.
            self.fill_settings();
        }
        let rules = TimerRules::from_prefs(&self.prefs, self.zone);
        match self.store.start_timer(rules, now) {
            Ok((timer, effects)) => {
                self.timer = timer;
                self.reload_day();
                for effect in &effects {
                    self.react(effect);
                }
            }
            Err(e) => self.show_error(&e.to_string()),
        }
        self.refresh_forms();
        self.refresh_backups();
        let lang = self.lang;
        self.show_message(
            tr(lang, "settings.restore_complete_title"),
            &restored_text(&restored, lang),
        );
    }

    fn restore_failed(&mut self, error: &str) {
        let lang = self.lang;
        self.show_message(
            tr(lang, "settings.restore_failed_title"),
            &format!("{}\n{error}", tr(lang, "settings.restore_failed_msg")),
        );
    }

    /// The backup chosen in the settings dialog's list.
    fn chosen_backup(&self) -> Option<Listed> {
        let settings = self.forms.settings.as_ref()?;
        let row = usize::try_from(settings.window.get_selected_backup()).ok()?;
        settings.backups.get(row).cloned()
    }

    /// Lists the backups of the dialog's folder and of the Python app's.
    pub(crate) fn refresh_backups(&mut self) {
        let own = self.backup_dir();
        let python = python_dir(&self.paths);
        let lang = self.lang;
        let Some(settings) = &mut self.forms.settings else {
            return;
        };
        settings.backups = listed(&own, &python);
        let rows: Vec<StandardListViewItem> = list_rows(&settings.backups, lang)
            .into_iter()
            .map(|text| StandardListViewItem::from(text.as_str()))
            .collect();
        let own_rows = settings.backups.iter().filter(|b| !b.python).count();
        let window = &settings.window;
        window.set_backups(ModelRc::new(VecModel::from(rows)));
        window.set_own_backups(i32::try_from(own_rows).unwrap_or(i32::MAX));
        window.set_selected_backup(-1);
    }

    pub(crate) fn save_prefs(&mut self) {
        if let Err(e) = prefs::save(&self.paths.preferences(), &self.prefs) {
            let text = format!("{}: {e}", self.paths.preferences().display());
            self.show_error(&text);
        }
    }

    #[cfg(feature = "dev-hooks")]
    pub(crate) fn dev_backup(&mut self, rest: &str) {
        // backup create | backup restore <file> | backup scheduled
        let now = self.clock.now();
        match rest.split_once(' ').unwrap_or((rest, "")) {
            ("create", _) => {
                self.open_settings();
                self.backup_msg(Msg::Create, now);
            }
            ("restore", file) => {
                self.open_settings();
                self.backup_msg(Msg::RestoreFrom(Some(PathBuf::from(file))), now);
            }
            ("scheduled", _) => self.backup_msg(Msg::Scheduled, now),
            _ => eprintln!("dev: backup create | backup restore <file> | backup scheduled"),
        }
    }
}

#[cfg(test)]
mod tests;
