//! The first start: copies the Python app's data into the app's own folder.
//!
//! The app never writes a file of the Python app ([`tt_os::PythonFiles`]), so the Python app
//! keeps working on its own data and stays a way back. When the app's database is missing and
//! the Python app's exists, [`prepare`] copies the Python database with `VACUUM INTO` (one
//! committed state, even while the Python app writes), migrates the copy, imports the
//! preferences with the old `settings.yaml` merged in, and copies `report_settings.yaml`. The
//! database moves into place last, by a rename, and its presence means the import is done. A
//! start that stops earlier leaves no database, so the next start imports again from scratch.
//!
//! The app then says once what it did and asks about each task whose name suggests another
//! kind than the one the migration gave it (quirk 19).

use std::fmt;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use tt_core::i18n::{Lang, tr, tr_args};
use tt_core::model::{Preferences, PrefsNotice, Task, TaskId, TaskKind};
use tt_os::DataPaths;
use tt_store::{Store, StoreError, prefs};

use crate::forms::Question;
use crate::shell::{App, Msg};

/// What a first start copied, for the notice and the questions.
#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    /// The app's own folder, where the copy went.
    pub folder: PathBuf,
    /// Tasks whose name suggests another kind than the one they got.
    pub kinds_to_confirm: Vec<KindQuestion>,
    /// The latest start of an entry the Python data has open: the Python app is tracking it,
    /// or it stopped without closing it.
    pub python_running_since: Option<DateTime<Utc>>,
    /// Python preferences that could not be read or fell back to their default.
    pub notices: Vec<PrefsNotice>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KindQuestion {
    pub task: TaskId,
    pub name: String,
    pub suggested: TaskKind,
}

#[derive(Debug)]
pub enum ImportError {
    Io(io::Error),
    Store(StoreError),
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImportError::Io(e) => write!(f, "{e}"),
            ImportError::Store(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ImportError {}

impl From<io::Error> for ImportError {
    fn from(e: io::Error) -> ImportError {
        ImportError::Io(e)
    }
}

impl From<StoreError> for ImportError {
    fn from(e: StoreError) -> ImportError {
        ImportError::Store(e)
    }
}

/// Imports the Python app's data when the app has no database yet and the Python app has
/// one. `None` when there is nothing to import. Call it while holding the instance lock.
pub fn prepare(paths: &DataPaths) -> Result<Option<Imported>, ImportError> {
    if paths.database().try_exists()? || !paths.python().database.try_exists()? {
        return Ok(None);
    }
    fs::create_dir_all(paths.app_dir())?;
    let partial = with_suffix(&paths.database(), ".import");
    remove_partial(&partial)?;
    let imported = copy_in(paths, &partial);
    if imported.is_err() {
        let _ = remove_partial(&partial);
    }
    imported.map(Some)
}

fn copy_in(paths: &DataPaths, partial: &Path) -> Result<Imported, ImportError> {
    let python = paths.python();
    tt_store::copy_database(&python.database, partial)?;
    let store = Store::open(partial)?;
    let kinds_to_confirm = store
        .tasks()
        .all()?
        .into_iter()
        .filter_map(|task| {
            let suggested = TaskKind::suggested_by_name(&task.name)?;
            (suggested != task.kind).then_some(KindQuestion {
                task: task.id,
                name: task.name,
                suggested,
            })
        })
        .collect();
    let python_running_since = store
        .entries()
        .all()?
        .iter()
        .filter(|e| e.is_running())
        .map(|e| e.start)
        .max();
    // Closed before the rename, which Windows refuses on an open file.
    drop(store);

    let loaded = prefs::import_python(&python.preferences, &python.settings_yaml)?;
    prefs::save(&paths.preferences(), &own_preferences(loaded.prefs))?;
    copy_file(&python.report_settings_yaml, &paths.report_settings())?;
    fs::rename(partial, paths.database())?;
    Ok(Imported {
        folder: paths.app_dir(),
        kinds_to_confirm,
        python_running_since,
        notices: loaded.notices,
    })
}

/// The Python preferences without what belongs to the Python app's backups: this app writes
/// its own backups to its own folder, and has made none yet.
fn own_preferences(python: Preferences) -> Preferences {
    Preferences {
        backup_directory: None,
        last_backup_date: None,
        ..python
    }
}

/// Copies the bytes of `from` to `to` through a temporary file. A missing `from` copies
/// nothing. Only the bytes: a read-only source must not give a read-only copy.
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    let bytes = match fs::read(from) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let temp = with_suffix(to, ".tmp");
    fs::write(&temp, bytes)?;
    fs::rename(&temp, to)
}

/// Removes the partial database a start that stopped midway left. SQLite deletes a journal
/// it finds beside a missing or empty file, so the new copy never gets its old pages.
fn remove_partial(partial: &Path) -> io::Result<()> {
    match fs::remove_file(partial) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The one-time notice: where the copy went, that the Python files are unchanged, and that
/// only one app should track at a time.
pub fn notice_text(imported: &Imported, zone: Tz, lang: Lang) -> String {
    let folder = imported.folder.display();
    let mut parts = vec![tr_args(lang, "first_run.copied", &[("folder", &folder)])];
    parts.push(match imported.python_running_since {
        Some(since) => {
            let local = since.with_timezone(&zone);
            let since = match lang {
                Lang::En => local.format("%Y-%m-%d %H:%M"),
                Lang::De => local.format("%d.%m.%Y %H:%M"),
            };
            tr_args(lang, "first_run.python_running", &[("since", &since)])
        }
        None => tr(lang, "first_run.quit_python").to_owned(),
    });
    parts.extend(imported.notices.iter().map(|n| n.text(lang)));
    parts.join("\n\n")
}

/// The error when the import failed. The Python files are unchanged either way.
pub fn failed_text(error: &ImportError, lang: Lang) -> String {
    tr_args(lang, "first_run.failed", &[("error", error)])
}

impl App {
    /// Shows the notice of a first start and queues its questions.
    pub fn welcome(&mut self, imported: Imported) {
        let text = notice_text(&imported, self.zone, self.lang);
        self.show_message(tr(self.lang, "first_run.title"), &text);
        self.pending_kinds = imported.kinds_to_confirm.into();
        self.ask_next_kind();
    }

    /// Asks the next kind question once no other question or message is open.
    pub(crate) fn ask_next_kind(&mut self) {
        if self.forms.confirm.is_open() || self.message_open() {
            return;
        }
        let Some(question) = self.pending_kinds.pop_front() else {
            return;
        };
        let lang = self.lang;
        let kind = crate::tasks::kind_label(question.suggested, lang);
        let message = tr_args(
            lang,
            "first_run.kind_question",
            &[("name", &question.name), ("kind", &kind)],
        );
        let on_yes = Msg::SetKind {
            task: question.task,
            kind: question.suggested,
        };
        let question = Question::yes_no(lang, tr(lang, "first_run.kind_title"), message, on_yes);
        self.forms.confirm.ask(self.look, question);
    }

    pub(crate) fn set_kind(&mut self, id: TaskId, kind: TaskKind) {
        let tasks = self.store.tasks();
        let result = match tasks.get(id) {
            Ok(Some(task)) => tasks.update(&Task { kind, ..task }),
            Ok(None) => Ok(()),
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            self.show_error(&e.to_string());
        }
        self.refresh_forms();
        self.reload_day();
    }
}

#[cfg(test)]
mod tests;
