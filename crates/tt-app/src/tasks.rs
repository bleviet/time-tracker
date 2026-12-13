//! The task window: create tasks, rename them, set their kind (what their hours count as) and
//! their accounting profile, archive and restore them.
//!
//! Archiving asks first, as in the Python dialog; restoring does not. An archived task keeps
//! its hours in every total (quirk 1). Names are unique under Unicode case folding (quirk
//! 22), archived tasks included, so a typed name always finds one task.

use chrono::{DateTime, Utc};
use slint::{
    CloseRequestResponse, ComponentHandle, ModelRc, SharedString, StandardListViewItem, VecModel,
};
use tt_core::i18n::{Lang, tr, tr_args};
use tt_core::model::{Accounting, AccountingId, NewTask, Task, TaskId, TaskKind, names_match};
use tt_core::timer::State;

use crate::commands::Command;
use crate::forms::{self, Question};
use crate::shell::{App, Msg as AppMsg, post};
use crate::{TasksWindow, apply_lang, apply_look};

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// A row of the table was chosen.
    Chosen(usize),
    ShowArchived,
    New,
    Save,
    /// Archive or restore the task in the fields.
    Archive,
    ArchiveConfirmed(TaskId),
    Close,
}

/// What the fields edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editing {
    Nothing,
    New,
    Task(TaskId),
}

/// Why a name cannot be saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    Taken,
}

impl NameError {
    pub fn key(self) -> &'static str {
        match self {
            NameError::Empty => "task_mgmt.name_required",
            NameError::Taken => "task_mgmt.duplicate_error",
        }
    }
}

/// The trimmed name, unless it is empty or another task has it.
pub fn checked_name(
    tasks: &[Task],
    editing: Option<TaskId>,
    name: &str,
) -> Result<String, NameError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if tasks
        .iter()
        .any(|t| Some(t.id) != editing && names_match(&t.name, name))
    {
        return Err(NameError::Taken);
    }
    Ok(name.to_owned())
}

pub fn kind_label(kind: TaskKind, lang: Lang) -> &'static str {
    let key = match kind {
        TaskKind::Work => "task_kind.work",
        TaskKind::Vacation => "task_kind.vacation",
        TaskKind::Sickness => "task_kind.sickness",
        TaskKind::Pause => "task_kind.pause",
        TaskKind::TimeOff => "task_kind.time_off",
    };
    tr(lang, key)
}

/// The profile choices of a task: none, then the profiles that are not deleted, then the
/// task's own profile when it was deleted, so saving keeps the link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choices {
    pub labels: Vec<String>,
    pub ids: Vec<Option<AccountingId>>,
}

pub fn accounting_choices(
    accountings: &[Accounting],
    current: Option<AccountingId>,
    lang: Lang,
) -> Choices {
    let mut choices = Choices {
        labels: vec![tr(lang, "task_edit.none").to_owned()],
        ids: vec![None],
    };
    for profile in accountings {
        if profile.is_active || Some(profile.id) == current {
            choices.labels.push(if profile.is_active {
                profile.name.clone()
            } else {
                tr_args(
                    lang,
                    "task_edit.deleted_profile",
                    &[("name", &profile.name)],
                )
            });
            choices.ids.push(Some(profile.id));
        }
    }
    choices
}

/// One row of the table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskRow {
    pub id: TaskId,
    pub name: String,
    pub kind: String,
    pub accounting: String,
    pub status: String,
}

/// The table: active tasks by name, then archived ones when they are shown.
pub fn rows(
    tasks: &[Task],
    accountings: &[Accounting],
    show_archived: bool,
    lang: Lang,
) -> Vec<TaskRow> {
    let mut listed: Vec<&Task> = tasks
        .iter()
        .filter(|t| show_archived || !t.is_archived())
        .collect();
    listed.sort_by_key(|t| (t.is_archived(), t.name.to_lowercase(), t.id));
    listed
        .into_iter()
        .map(|t| TaskRow {
            id: t.id,
            name: t.name.clone(),
            kind: kind_label(t.kind, lang).to_owned(),
            accounting: t
                .accounting_id
                .and_then(|id| accountings.iter().find(|a| a.id == id))
                .map(|a| a.name.clone())
                .unwrap_or_default(),
            status: tr(
                lang,
                if t.is_archived() {
                    "task_mgmt.archived"
                } else {
                    "task_mgmt.active"
                },
            )
            .to_owned(),
        })
        .collect()
}

/// The window and what its rows and lists stand for.
pub struct Tasks {
    pub window: TasksWindow,
    listed: Vec<TaskId>,
    editing: Editing,
    choices: Choices,
}

impl App {
    pub(crate) fn open_tasks(&mut self) {
        if self.forms.tasks.is_none() {
            let window = match TasksWindow::new() {
                Ok(window) => window,
                Err(e) => return self.show_error(&e.to_string()),
            };
            wire(&window);
            self.forms.tasks = Some(Tasks {
                window,
                listed: Vec::new(),
                editing: Editing::Nothing,
                choices: accounting_choices(&[], None, self.lang),
            });
        }
        let (look, lang) = (self.look, self.lang);
        if let Some(tasks) = &self.forms.tasks {
            apply_look!(tasks.window, look);
            apply_lang!(tasks.window, lang);
        }
        self.edit_task(Editing::Nothing);
        self.refresh_tasks();
        if let Some(tasks) = &self.forms.tasks {
            let w = &tasks.window;
            forms::show(w.window(), w.get_natural_width(), w.get_natural_height());
        }
    }

    pub(crate) fn tasks_msg(&mut self, msg: Msg, now: DateTime<Utc>) {
        let Some(tasks) = &self.forms.tasks else {
            return;
        };
        match msg {
            Msg::Chosen(row) => {
                if let Some(id) = tasks.listed.get(row) {
                    self.edit_task(Editing::Task(*id));
                }
            }
            Msg::ShowArchived => self.refresh_tasks(),
            Msg::New => {
                self.edit_task(Editing::New);
                if let Some(tasks) = &self.forms.tasks {
                    tasks.window.set_current_row(-1);
                    tasks.window.invoke_focus_name();
                }
            }
            Msg::Save => self.save_task(now),
            Msg::Archive => {
                let Editing::Task(id) = tasks.editing else {
                    return;
                };
                let Some(task) = self.day.tasks.iter().find(|t| t.id == id) else {
                    return;
                };
                if task.is_archived() {
                    let result = self.store.tasks().unarchive(id);
                    self.task_changed(result.map(|()| id));
                } else {
                    let lang = self.lang;
                    let question = Question::yes_no(
                        lang,
                        tr(lang, "task_mgmt.confirm_archive_title"),
                        tr_args(
                            lang,
                            "task_mgmt.confirm_archive_msg",
                            &[("name", &task.name)],
                        ),
                        AppMsg::Tasks(Msg::ArchiveConfirmed(id)),
                    );
                    self.forms.confirm.ask(self.look, question);
                }
            }
            Msg::ArchiveConfirmed(id) => {
                let result = self.store.tasks().archive(id, now);
                self.task_changed(result.map(|()| id));
            }
            Msg::Close => {
                let _ = tasks.window.hide();
            }
        }
    }

    /// Creates or updates the task in the fields.
    fn save_task(&mut self, now: DateTime<Utc>) {
        let Some(tasks) = &self.forms.tasks else {
            return;
        };
        let window = &tasks.window;
        let editing = match tasks.editing {
            Editing::Nothing => return,
            Editing::New => None,
            Editing::Task(id) => Some(id),
        };
        let name = match checked_name(&self.day.tasks, editing, &window.get_name()) {
            Ok(name) => name,
            Err(e) => return window.set_error(tr(self.lang, e.key()).into()),
        };
        let kind = TaskKind::ALL
            .get(window.get_kind_index() as usize)
            .copied()
            .unwrap_or(TaskKind::Work);
        let accounting_id = tasks
            .choices
            .ids
            .get(window.get_accounting_index() as usize)
            .copied()
            .flatten();
        let result = match editing {
            None => self
                .store
                .tasks()
                .create(&NewTask {
                    name,
                    description: None,
                    kind,
                    accounting_id,
                    created_at: now,
                })
                .map(|task| task.id),
            Some(id) => match self.day.tasks.iter().find(|t| t.id == id) {
                Some(task) => {
                    let task = Task {
                        name,
                        kind,
                        accounting_id,
                        ..task.clone()
                    };
                    self.store.tasks().update(&task).map(|()| id)
                }
                None => return,
            },
        };
        self.task_changed(result);
    }

    /// After a write: reload the day, show the task, and put a renamed tracked task's name
    /// into the timer window.
    fn task_changed(&mut self, result: tt_store::Result<TaskId>) {
        let id = match result {
            Ok(id) => id,
            Err(e) => return self.show_error(&e.to_string()),
        };
        self.reload_day();
        if let Some(task) = self.day.tasks.iter().find(|t| t.id == id)
            && tracked(self.timer.state()) == Some(id)
        {
            self.window.invoke_set_task(task.name.clone().into());
        }
        self.refresh_tasks();
        self.edit_task(Editing::Task(id));
    }

    /// Fills the fields for `editing`.
    fn edit_task(&mut self, editing: Editing) {
        let accountings = self.store.accountings().all().unwrap_or_default();
        let lang = self.lang;
        let task = match editing {
            Editing::Task(id) => self.day.tasks.iter().find(|t| t.id == id),
            _ => None,
        };
        let Some(tasks) = &mut self.forms.tasks else {
            return;
        };
        let window = &tasks.window;
        tasks.choices = accounting_choices(&accountings, task.and_then(|t| t.accounting_id), lang);
        let labels: Vec<SharedString> = tasks
            .choices
            .labels
            .iter()
            .map(SharedString::from)
            .collect();
        window.set_accountings(ModelRc::new(VecModel::from(labels)));
        let kind = task.map_or(TaskKind::Work, |t| t.kind);
        window.set_name(task.map(|t| t.name.as_str()).unwrap_or_default().into());
        window.set_kind_index(TaskKind::ALL.iter().position(|k| *k == kind).unwrap_or(0) as i32);
        let accounting = task.and_then(|t| t.accounting_id);
        window.set_accounting_index(
            tasks
                .choices
                .ids
                .iter()
                .position(|id| *id == accounting)
                .unwrap_or(0) as i32,
        );
        window.set_archived(task.is_some_and(Task::is_archived));
        window.set_editing(editing != Editing::Nothing);
        window.set_is_new(editing == Editing::New);
        window.set_error(SharedString::new());
        tasks.editing = editing;
        if let Editing::Task(id) = editing {
            let row = tasks.listed.iter().position(|t| *t == id);
            window.set_current_row(row.map_or(-1, |r| r as i32));
        }
    }

    /// The table, from the day's tasks.
    pub(crate) fn refresh_tasks(&mut self) {
        let accountings = self.store.accountings().all().unwrap_or_default();
        let lang = self.lang;
        let Some(tasks) = &mut self.forms.tasks else {
            return;
        };
        let shown = rows(
            &self.day.tasks,
            &accountings,
            tasks.window.get_show_archived(),
            lang,
        );
        tasks.listed = shown.iter().map(|r| r.id).collect();
        let table: Vec<ModelRc<StandardListViewItem>> = shown
            .iter()
            .map(|r| {
                let cells: Vec<StandardListViewItem> = [&r.name, &r.kind, &r.accounting, &r.status]
                    .into_iter()
                    .map(|text| StandardListViewItem::from(text.as_str()))
                    .collect();
                ModelRc::new(VecModel::from(cells))
            })
            .collect();
        tasks.window.set_rows(ModelRc::new(VecModel::from(table)));
        let row = match tasks.editing {
            Editing::Task(id) => tasks.listed.iter().position(|t| *t == id),
            _ => None,
        };
        tasks.window.set_current_row(row.map_or(-1, |r| r as i32));
    }

    #[cfg(feature = "dev-hooks")]
    pub(crate) fn dev_task(&mut self, rest: &str) {
        // task create <name> | task archive <name> | task restore <name>
        let now = self.clock.now();
        self.open_tasks();
        let (verb, name) = rest.split_once(' ').unwrap_or((rest, ""));
        let found = self
            .day
            .tasks
            .iter()
            .find(|t| names_match(&t.name, name))
            .map(|t| t.id);
        match (verb, found) {
            ("create", _) => {
                self.tasks_msg(Msg::New, now);
                if let Some(tasks) = &self.forms.tasks {
                    tasks.window.set_name(name.into());
                }
                self.tasks_msg(Msg::Save, now);
            }
            ("archive" | "restore", Some(id)) => {
                if let Some(tasks) = &self.forms.tasks {
                    tasks.window.set_show_archived(true);
                }
                self.refresh_tasks();
                self.edit_task(Editing::Task(id));
                self.tasks_msg(Msg::Archive, now);
            }
            _ => eprintln!("dev: task create|archive|restore <name>"),
        }
    }
}

fn tracked(state: State) -> Option<TaskId> {
    match state {
        State::Idle => None,
        State::Running { entry, .. } | State::Paused { entry, .. } => Some(entry.task),
    }
}

fn wire(window: &TasksWindow) {
    window.on_row_chosen(|row| {
        if let Ok(row) = usize::try_from(row) {
            post(AppMsg::Tasks(Msg::Chosen(row)));
        }
    });
    window.on_show_archived_changed(|| post(AppMsg::Tasks(Msg::ShowArchived)));
    window.on_new_task(|| post(AppMsg::Tasks(Msg::New)));
    window.on_save(|| post(AppMsg::Tasks(Msg::Save)));
    window.on_archive(|| post(AppMsg::Tasks(Msg::Archive)));
    window.on_close_window(|| post(AppMsg::Tasks(Msg::Close)));
    window.on_show_timer(|| post(AppMsg::Command(Command::ShowTimer)));
    window
        .window()
        .on_close_requested(|| CloseRequestResponse::HideWindow);
}

#[cfg(test)]
mod tests;
