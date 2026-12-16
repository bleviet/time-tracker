//! The Slint side of the history window: fills [`HistoryWindow`], the manual entry dialog and
//! the history's message boxes from the [`Model`], and turns their callbacks into [`Msg`]s.

use chrono::{Datelike, NaiveDate};
use slint::{CloseRequestResponse, ComponentHandle, Model as _, ModelRc, SharedString, VecModel};
use tt_core::history::{DayStatus, HistoryContext, Prompt, refuse_work_on};
use tt_core::i18n::{Lang, tr, tr_args};
use tt_core::model::{EntryId, Preferences};
use tt_core::reports::{TimeOffKind, YearMonth};
use tt_store::{Result, Store};

use super::{
    Change, Form, Model, Reply, RuleEdit, day_panel, edit_rules, month_grid, month_title,
    target_text, weekday_heads,
};
use crate::commands::Command;
use crate::config::Look;
use crate::settings::hours_text;
use crate::shell::{self, post};
use crate::suggest::suggestions;
use crate::ui::{self, Place};
use crate::{
    CalendarCell, DayKind, EntryRow, FormLabels, HistoryLabels, HistoryWindow, ManualEntryDialog,
    MessageDialog, SummaryRow, apply_look,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// The history command: show the window, with fresh data.
    Open,
    /// The timer or another window wrote, or the rules changed: read the month again.
    Refresh,
    Closed,
    Month(i32),
    Select(NaiveDate),
    /// The arrow keys: move the selection by days.
    Move(i64),
    /// A status button: the selected day becomes an absence, or a work day for `None`.
    SetStatus(Option<TimeOffKind>),
    /// A right-click on a day, at a place in the grid.
    DayMenu(NaiveDate, f32, f32),
    Add,
    Edit(EntryId),
    Delete(EntryId),
    Undo,
    Rule(RuleEdit),
    TaskTyped(String),
    ShowNames,
    Pick(String),
    DismissNames,
    /// OK in the manual entry dialog.
    Submit,
    CloseForm,
    Answer(bool),
    MessageClosed,
    /// The timer stopped after [`Out::StopTimer`]: finish the change.
    Resume,
    /// Generate Report.
    Report,
}

/// What the shell does after a message.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Nothing,
    /// Entries changed: reload the timer window's day.
    Changed,
    /// Stop the timer, then send [`Msg::Resume`].
    StopTimer,
    /// Save and apply these preferences.
    Prefs(Preferences),
    /// Open the report window on this month.
    Report(YearMonth),
}

/// What a message works with.
pub struct Env<'a> {
    pub store: &'a mut Store,
    pub prefs: &'a Preferences,
    pub ctx: HistoryContext,
    pub look: Look,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FormFor {
    New,
    Edit(EntryId),
}

/// The history window, created on first use. Its state stays while it is closed, so Ctrl+Z
/// still undoes after it opens again.
#[derive(Default)]
pub struct History {
    model: Option<Model>,
    ui: Option<Ui>,
    /// What the open manual entry dialog is for.
    form: Option<FormFor>,
}

struct Ui {
    window: HistoryWindow,
    dialog: ManualEntryDialog,
    question: MessageDialog,
    message: MessageDialog,
    #[cfg(feature = "dev-hooks")]
    measure: std::rc::Rc<std::cell::Cell<Option<(&'static str, std::time::Instant)>>>,
}

fn send(msg: Msg) {
    post(shell::Msg::History(msg));
}

impl History {
    /// The windows on screen, by name: `history`, `entry`, `history-question`, `history-message`.
    pub fn visible_windows(&self) -> Vec<(&'static str, &slint::Window)> {
        let Some(ui) = &self.ui else {
            return Vec::new();
        };
        [
            ("history", ui.window.window()),
            ("entry", ui.dialog.window()),
            ("history-question", ui.question.window()),
            ("history-message", ui.message.window()),
        ]
        .into_iter()
        .filter(|(_, window)| window.is_visible())
        .collect()
    }

    fn is_open(&self) -> bool {
        self.ui
            .as_ref()
            .is_some_and(|ui| ui.window.window().is_visible())
    }

    pub fn handle(&mut self, msg: Msg, env: &mut Env) -> Result<Out> {
        let lang = env.ctx.lang;
        let reply = match msg {
            Msg::Open => return self.open(env),
            Msg::Refresh => {
                if self.is_open()
                    && let Some(model) = &mut self.model
                {
                    model.reload(env.store, &env.ctx)?;
                    self.render(env);
                }
                return Ok(Out::Nothing);
            }
            Msg::Closed | Msg::CloseForm => {
                self.close_form();
                return Ok(Out::Nothing);
            }
            Msg::Add => {
                let Some(date) = self.model.as_ref().map(Model::selected) else {
                    return Ok(Out::Nothing);
                };
                match refuse_work_on(date, &env.ctx) {
                    Some(refusal) => Reply::Message(refusal.prompt(lang)),
                    None => {
                        let now = env.ctx.now.with_timezone(&env.ctx.zone).time();
                        self.open_form(FormFor::New, Form::new_entry(date, now, lang), lang);
                        return Ok(Out::Nothing);
                    }
                }
            }
            Msg::Edit(id) => {
                let form = self.model.as_ref().and_then(|model| {
                    let entry = model.entry(id)?;
                    Some(Form::edit(entry, &model.task_name(entry), &env.ctx))
                });
                if let Some(form) = form {
                    self.open_form(FormFor::Edit(id), form, lang);
                }
                return Ok(Out::Nothing);
            }
            Msg::DayMenu(date, x, y) => {
                // The menu reads its ticks when it opens, so the day is selected first.
                let out = self.handle(Msg::Select(date), env)?;
                if let Some(ui) = &self.ui {
                    // After this message: a native menu returns only once it closes, and the
                    // app takes no other message until then.
                    let window = ui.window.as_weak();
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                        if let Some(window) = window.upgrade() {
                            window.invoke_open_day_menu(x, y);
                        }
                    });
                }
                return Ok(out);
            }
            Msg::Rule(edit) => return Ok(Out::Prefs(edit_rules(env.prefs, edit))),
            Msg::Report => {
                let month = self.model.as_ref().map(|m| YearMonth::of(m.selected()));
                return Ok(month.map_or(Out::Nothing, Out::Report));
            }
            Msg::TaskTyped(_) | Msg::ShowNames | Msg::Pick(_) | Msg::DismissNames => {
                self.names(msg);
                return Ok(Out::Nothing);
            }
            Msg::MessageClosed => {
                if let Some(ui) = &self.ui {
                    let _ = ui.message.hide();
                }
                return Ok(Out::Nothing);
            }
            Msg::Answer(_) | Msg::Submit => {
                let Some(ui) = &self.ui else {
                    return Ok(Out::Nothing);
                };
                if msg == Msg::Submit {
                    set_names(&ui.dialog, Vec::new());
                } else {
                    let _ = ui.question.hide();
                }
                let form = read_form(&ui.dialog);
                let Some(model) = self.model.as_mut() else {
                    return Ok(Out::Nothing);
                };
                match (msg, self.form) {
                    (Msg::Answer(yes), _) => model.answer(yes, env.store, &env.ctx)?,
                    (_, None) => return Ok(Out::Nothing),
                    (_, Some(target)) => match form.parse(lang) {
                        Err(prompt) => Reply::Message(prompt),
                        Ok(entry) => {
                            let change = match target {
                                FormFor::New => Change::Add(entry),
                                FormFor::Edit(id) => Change::Edit(id, entry),
                            };
                            model.change(change, env.store, &env.ctx)?
                        }
                    },
                }
            }
            Msg::Month(_)
            | Msg::Select(_)
            | Msg::Move(_)
            | Msg::SetStatus(_)
            | Msg::Delete(_)
            | Msg::Undo
            | Msg::Resume => {
                let Some(model) = self.model.as_mut() else {
                    return Ok(Out::Nothing);
                };
                let (store, ctx) = (&mut *env.store, &env.ctx);
                match msg {
                    Msg::Month(months) => {
                        model.shift_month(months, store, ctx)?;
                        Reply::Nothing
                    }
                    Msg::Select(date) => {
                        model.select(date, store, ctx)?;
                        Reply::Nothing
                    }
                    Msg::Move(days) => {
                        let date = model.selected() + chrono::TimeDelta::days(days);
                        model.select(date, store, ctx)?;
                        Reply::Nothing
                    }
                    Msg::SetStatus(absence) => {
                        model.change(Change::SetStatus(model.selected(), absence), store, ctx)?
                    }
                    Msg::Delete(id) => model.change(Change::Delete(id), store, ctx)?,
                    Msg::Undo => model.undo(store, ctx)?,
                    _ => model.resume(store, ctx)?,
                }
            }
        };
        Ok(self.show(reply, env))
    }

    /// The task names under the dialog's task field.
    fn names(&self, msg: Msg) {
        let (Some(model), Some(ui)) = (&self.model, &self.ui) else {
            return;
        };
        let names = match msg {
            Msg::TaskTyped(text) => suggestions(&text, model.tasks(), &[]),
            Msg::ShowNames => {
                let mut names: Vec<String> = model
                    .tasks()
                    .iter()
                    .filter(|t| !t.is_archived())
                    .map(|t| t.name.clone())
                    .collect();
                names.sort_by_key(|name| name.to_lowercase());
                names
            }
            Msg::Pick(name) => {
                ui.dialog.set_task(name.into());
                Vec::new()
            }
            _ => Vec::new(),
        };
        set_names(&ui.dialog, names);
    }

    /// Puts `look` and `lang` on the windows, when they exist. The shell refreshes the
    /// history afterwards, which writes the texts that depend on the data.
    pub fn restyle(&self, look: Look, lang: Lang) {
        if let Some(ui) = &self.ui {
            ui.restyle(look, lang);
        }
    }

    /// Drops the change that waits for the timer, when the timer did not stop.
    pub fn cancel_change(&mut self) {
        if let Some(model) = &mut self.model {
            model.cancel();
        }
    }

    fn open(&mut self, env: &mut Env) -> Result<Out> {
        if self.ui.is_none() {
            match Ui::new(env.ctx.lang, env.look) {
                Ok(ui) => self.ui = Some(ui),
                Err(e) => {
                    eprintln!("history window: {e}");
                    return Ok(Out::Nothing);
                }
            }
        }
        match &mut self.model {
            Some(model) => model.reload(env.store, &env.ctx)?,
            None => {
                let today = env.ctx.now.with_timezone(&env.ctx.zone).date_naive();
                self.model = Some(Model::open(today, env.store, &env.ctx)?);
            }
        }
        self.render(env);
        let Some(ui) = &self.ui else {
            return Ok(Out::Nothing);
        };
        let window = &ui.window;
        if !window.window().is_visible() {
            ui::place(
                window.window(),
                window.get_natural_width(),
                window.get_natural_height(),
                Place::Center,
            );
            if let Err(e) = window.show() {
                eprintln!("history window: {e}");
                return Ok(Out::Nothing);
            }
        }
        ui::raise(window.window());
        window.invoke_focus_keys();
        Ok(Out::Nothing)
    }

    /// Shows what a model call replied, and redraws.
    fn show(&mut self, reply: Reply, env: &Env) -> Out {
        let out = match reply {
            Reply::Nothing => Out::Nothing,
            Reply::Changed => Out::Changed,
            Reply::Saved => {
                self.close_form();
                Out::Changed
            }
            Reply::Message(prompt) => {
                self.prompt(&prompt, false);
                Out::Nothing
            }
            Reply::Ask(prompt) => {
                self.prompt(&prompt, true);
                Out::Nothing
            }
            Reply::StopTimer => Out::StopTimer,
        };
        self.render(env);
        out
    }

    fn render(&self, env: &Env) {
        let (Some(model), Some(ui)) = (&self.model, &self.ui) else {
            return;
        };
        let lang = env.ctx.lang;
        let w = &ui.window;
        let today = env.ctx.now.with_timezone(&env.ctx.zone).date_naive();
        let grid = month_grid(model.first(), model.views(), today);
        let selected = grid.iter().position(|c| c.date == model.selected());
        w.set_labels(labels(lang, env.prefs));
        w.set_month_title(month_title(model.first(), lang).into());
        w.set_cells(rows(grid.iter().map(|cell| CalendarCell {
            day: cell.date.day() as i32,
            date: cell.date.to_string().into(),
            in_month: cell.in_month,
            kind: kind(cell.status),
            holiday: cell.holiday.clone().unwrap_or_default().into(),
            warning: cell.warning,
            today: cell.today,
        })));
        w.set_selected(selected.map_or(-1, |i| i as i32));
        w.set_target_hours(target_text(env.prefs.work_hours_per_day, lang).into());
        w.set_check_limit(env.prefs.enable_german_compliance);
        w.set_check_breaks(env.prefs.check_breaks);
        w.set_check_rest(env.prefs.check_rest_periods);
        let panel = model.selected_view().map(|view| day_panel(view, lang));
        let Some(panel) = panel else {
            return;
        };
        w.set_date_title(panel.title.into());
        w.set_status(kind(panel.status));
        w.set_day_off(panel.day_off.unwrap_or_default().into());
        let id = |entry: EntryId| i32::try_from(entry.0).unwrap_or(i32::MAX);
        let current = usize::try_from(w.get_current_row())
            .ok()
            .and_then(|row| w.get_rows().row_data(row))
            .map(|row| row.id);
        let ids: Vec<i32> = panel.rows.iter().map(|row| id(row.entry)).collect();
        w.set_current_row(kept_row(current, &ids));
        w.set_can_undo(model.can_undo());
        w.set_rows(rows(panel.rows.into_iter().map(|row| EntryRow {
            id: id(row.entry),
            task: row.task.into(),
            start: row.start.into(),
            end: row.end.into(),
            duration: row.duration.into(),
            notes: row.notes.replace('\n', " ").into(),
        })));
        w.set_summary(rows(panel.summary.into_iter().map(|(task, duration)| {
            SummaryRow {
                task: task.into(),
                duration: duration.into(),
            }
        })));
        w.set_total(panel.total.into());
        w.set_over_limit(panel.over_limit);
        w.set_overtime(panel.overtime.unwrap_or_default().into());
        w.set_warnings(panel.warnings.join("\n").into());
    }

    fn open_form(&mut self, target: FormFor, form: Form, lang: Lang) {
        let Some(ui) = &self.ui else {
            return;
        };
        let dialog = &ui.dialog;
        let title = match target {
            FormFor::New => "manual_entry.title_add",
            FormFor::Edit(_) => "manual_entry.title_edit",
        };
        dialog.set_heading(tr(lang, title).into());
        dialog.set_task(form.task.into());
        dialog.set_date(form.date.into());
        dialog.set_start(form.start.into());
        dialog.set_end(form.end.into());
        dialog.set_notes(form.notes.into());
        set_names(dialog, Vec::new());
        if !dialog.window().is_visible() {
            ui::place(
                dialog.window(),
                dialog.get_natural_width(),
                dialog.get_natural_height(),
                Place::Center,
            );
        }
        if let Err(e) = dialog.show() {
            eprintln!("manual entry dialog: {e}");
            return;
        }
        ui::raise(dialog.window());
        dialog.invoke_focus_task();
        self.form = Some(target);
    }

    fn close_form(&mut self) {
        if let Some(ui) = &self.ui {
            let _ = ui.dialog.hide();
        }
        self.form = None;
    }

    fn prompt(&self, prompt: &Prompt, question: bool) {
        let Some(ui) = &self.ui else {
            return;
        };
        let dialog = if question { &ui.question } else { &ui.message };
        dialog.set_heading(prompt.title.clone().into());
        dialog.set_message(prompt.text.clone().into());
        if !dialog.window().is_visible() {
            ui::place(
                dialog.window(),
                dialog.get_natural_width(),
                dialog.get_natural_height(),
                Place::Center,
            );
        }
        let _ = dialog.show();
        ui::raise(dialog.window());
    }
}

impl Ui {
    fn new(lang: Lang, look: Look) -> std::result::Result<Ui, slint::PlatformError> {
        let window = HistoryWindow::new()?;
        window.on_month(|months| send(Msg::Month(months)));
        window.on_select(|date| {
            if let Ok(date) = date.parse() {
                send(Msg::Select(date));
            }
        });
        window.on_move(|days| send(Msg::Move(i64::from(days))));
        window.on_set_status(|status| {
            let absence = match status {
                DayKind::Work => None,
                DayKind::Vacation => Some(TimeOffKind::Vacation),
                DayKind::Sickness => Some(TimeOffKind::Sickness),
                DayKind::TimeOff => Some(TimeOffKind::Other),
                DayKind::Holiday => return,
            };
            send(Msg::SetStatus(absence));
        });
        window.on_day_menu(|date, x, y| {
            if let Ok(date) = date.parse() {
                send(Msg::DayMenu(date, x, y));
            }
        });
        window.on_add_entry(|| send(Msg::Add));
        window.on_edit_entry(|id| send(Msg::Edit(EntryId(i64::from(id)))));
        window.on_delete_entry(|id| send(Msg::Delete(EntryId(i64::from(id)))));
        window.on_undo(|| send(Msg::Undo));
        window.on_target(|steps| send(Msg::Rule(RuleEdit::Target(steps))));
        window.on_limit_toggled(|on| send(Msg::Rule(RuleEdit::Limit(on))));
        window.on_breaks_toggled(|on| send(Msg::Rule(RuleEdit::Breaks(on))));
        window.on_rest_toggled(|on| send(Msg::Rule(RuleEdit::Rest(on))));
        window.on_command(|id| {
            if let Some(command) = Command::parse(&id) {
                post(shell::Msg::Command(command));
            }
        });
        window.on_report(|| send(Msg::Report));
        window.on_show_timer(|| post(shell::Msg::Command(Command::ShowTimer)));
        window.window().on_close_requested(|| {
            send(Msg::Closed);
            CloseRequestResponse::HideWindow
        });

        let dialog = ManualEntryDialog::new()?;
        dialog.on_save(|| send(Msg::Submit));
        dialog.on_cancel(|| send(Msg::CloseForm));
        dialog.on_task_edited(|text| send(Msg::TaskTyped(text.into())));
        dialog.on_show_names(|| send(Msg::ShowNames));
        dialog.on_pick(|name| send(Msg::Pick(name.into())));
        dialog.on_dismiss_names(|| send(Msg::DismissNames));
        dialog.on_show_timer(|| post(shell::Msg::Command(Command::ShowTimer)));
        dialog.window().on_close_requested(|| {
            send(Msg::CloseForm);
            CloseRequestResponse::HideWindow
        });

        let question = message_dialog(true)?;
        question.on_answer(|yes| send(Msg::Answer(yes)));
        question.window().on_close_requested(|| {
            send(Msg::Answer(false));
            CloseRequestResponse::HideWindow
        });
        let message = message_dialog(false)?;
        message.on_answer(|_| send(Msg::MessageClosed));
        message.window().on_close_requested(|| {
            send(Msg::MessageClosed);
            CloseRequestResponse::HideWindow
        });

        #[cfg(feature = "dev-hooks")]
        let measure = dev::frame_marks(&window);
        let ui = Ui {
            window,
            dialog,
            question,
            message,
            #[cfg(feature = "dev-hooks")]
            measure,
        };
        ui.restyle(look, lang);
        Ok(ui)
    }

    /// Puts `look` and the fixed texts in `lang` on every window; `render` writes the rest.
    fn restyle(&self, look: Look, lang: Lang) {
        apply_look!(self.window, look);
        apply_look!(self.dialog, look);
        self.window.set_heading(tr(lang, "history.title").into());
        self.window.set_weekdays(rows(
            weekday_heads(lang).into_iter().map(SharedString::from),
        ));
        self.dialog.set_labels(form_labels(lang));
        for dialog in [&self.question, &self.message] {
            apply_look!(dialog, look);
            dialog.set_ok_label(tr(lang, "dialog.ok").into());
            dialog.set_yes_label(tr(lang, "dialog.yes").into());
            dialog.set_no_label(tr(lang, "dialog.no").into());
        }
    }
}

fn message_dialog(question: bool) -> std::result::Result<MessageDialog, slint::PlatformError> {
    let dialog = MessageDialog::new()?;
    dialog.set_question(question);
    dialog.on_show_timer(|| post(shell::Msg::Command(Command::ShowTimer)));
    Ok(dialog)
}

fn rows<T: Clone + 'static>(items: impl Iterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items.collect::<Vec<T>>()))
}

fn kind(status: DayStatus) -> DayKind {
    match status {
        DayStatus::Work => DayKind::Work,
        DayStatus::Holiday => DayKind::Holiday,
        DayStatus::TimeOff => DayKind::TimeOff,
        DayStatus::Vacation => DayKind::Vacation,
        DayStatus::Sickness => DayKind::Sickness,
    }
}

fn set_names(dialog: &ManualEntryDialog, names: Vec<String>) {
    dialog.set_names(rows(names.into_iter().map(SharedString::from)));
}

fn read_form(dialog: &ManualEntryDialog) -> Form {
    Form {
        task: dialog.get_task().into(),
        date: dialog.get_date().into(),
        start: dialog.get_start().into(),
        end: dialog.get_end().into(),
        notes: dialog.get_notes().into(),
    }
}

/// The row of the entry `current` among `ids`, or -1 when none is selected or it is gone.
pub(super) fn kept_row(current: Option<i32>, ids: &[i32]) -> i32 {
    current
        .and_then(|current| ids.iter().position(|id| *id == current))
        .map_or(-1, |row| row as i32)
}

pub(super) fn labels(lang: Lang, prefs: &Preferences) -> HistoryLabels {
    let t = |key: &str| SharedString::from(tr(lang, key));
    HistoryLabels {
        previous_month: t("history.previous_month"),
        next_month: t("history.next_month"),
        legend: t("history.legend"),
        vacation: t("status.vacation"),
        sickness: t("status.sickness"),
        holiday: t("status.holiday"),
        time_off: t("status.time_off"),
        undo: t("action.undo"),
        work_day: t("history.work_day"),
        regulations: t("regulations.title"),
        target: t("regulations.daily_target"),
        hours: t("time.hours_short"),
        limit: tr_args(
            lang,
            "regulations.enable_limit",
            &[("hours", &hours_text(prefs.max_daily_hours, lang))],
        )
        .into(),
        breaks: t("regulations.check_breaks"),
        rest: t("regulations.check_rest"),
        task: t("history.task"),
        start: t("history.start"),
        end: t("history.end"),
        duration: t("history.duration"),
        notes: t("history.notes"),
        add: t("history.add_entry"),
        summary: t("history.daily_summary"),
        total: t("history.total"),
        overtime: t("history.overtime"),
        edit: t("action.edit"),
        delete: t("action.delete"),
        accounting: t("history.manage_accounting"),
        tasks: t("history.manage_tasks"),
        report: t("history.generate_report"),
    }
}

pub(super) fn form_labels(lang: Lang) -> FormLabels {
    let t = |key: &str| SharedString::from(tr(lang, key));
    FormLabels {
        task: t("manual_entry.task"),
        date: t("manual_entry.date"),
        start: t("manual_entry.start_time"),
        end: t("manual_entry.end_time"),
        notes: t("manual_entry.notes"),
        notes_placeholder: t("manual_entry.notes_placeholder"),
        date_format: match lang {
            Lang::En => "YYYY-MM-DD".into(),
            Lang::De => "TT.MM.JJJJ".into(),
        },
        show_tasks: t("manual_entry.show_tasks"),
        ok: t("dialog.ok"),
        cancel: t("dialog.cancel"),
    }
}

/// Scripted live tests of the window, with `--features dev-hooks`: the `history ...` lines of
/// the control file (see `dev.rs`).
#[cfg(feature = "dev-hooks")]
pub mod dev {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Instant;

    use slint::ComponentHandle as _;
    use slint::winit_030::{EventResult, WinitWindowAccessor as _, winit};
    use tt_core::model::EntryId;
    use tt_core::reports::TimeOffKind;

    use super::{History, HistoryWindow, Msg};
    use crate::shell::{self, App};

    type Mark = Rc<Cell<Option<(&'static str, Instant)>>>;

    /// Prints `MEASURE history_<name>_ms=...` at the first presented frame after a mark.
    pub(super) fn frame_marks(window: &HistoryWindow) -> Mark {
        let mark: Mark = Rc::new(Cell::new(None));
        let armed = mark.clone();
        window.window().on_winit_window_event(move |_, event| {
            if matches!(event, winit::event::WindowEvent::RedrawRequested)
                && let Some((name, started)) = armed.take()
            {
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    let ms = started.elapsed().as_secs_f64() * 1000.0;
                    println!("MEASURE history_{name}_ms={ms:.2}");
                });
            }
            EventResult::Propagate
        });
        mark
    }

    impl History {
        fn mark(&self, name: &'static str, started: Instant) {
            if let Some(ui) = &self.ui {
                ui.measure.set(Some((name, started)));
            }
        }

        fn fill(&self, fields: &[&str]) {
            let Some(ui) = &self.ui else {
                return;
            };
            let d = &ui.dialog;
            let field = |i: usize| fields.get(i).copied().unwrap_or_default().into();
            d.set_date(field(0));
            d.set_start(field(1));
            d.set_end(field(2));
            d.set_task(field(3));
            d.set_notes(field(4));
        }

        /// `history=<open> entry=<open> question=<text> message=<text> undo=<n>`.
        pub fn dev_state(&self) -> String {
            let Some(ui) = &self.ui else {
                return "history=false".to_owned();
            };
            let shown = |w: &slint::Window| w.is_visible();
            let text = |d: &crate::MessageDialog| {
                if d.window().is_visible() {
                    format!("{:?}", d.get_message().as_str())
                } else {
                    "-".to_owned()
                }
            };
            format!(
                "history={} selected={} entry={} question={} message={} undo={}",
                shown(ui.window.window()),
                self.model
                    .as_ref()
                    .map_or_else(String::new, |m| m.selected().to_string()),
                shown(ui.dialog.window()),
                text(&ui.question),
                text(&ui.message),
                self.model.as_ref().map_or(0, |m| m.undo.len()),
            )
        }
    }

    /// | Line | Does |
    /// |---|---|
    /// | `history open [<date>]` | the History command, then a click on the day; prints `MEASURE history_open_ms` at the first frame |
    /// | `history close` | closes the window (it hides, as the close button does) |
    /// | `history month <n>` | the month arrows, `n` months on; prints `MEASURE history_month_ms` |
    /// | `history select <date>` | a click on the day |
    /// | `history set <work\|vacation\|sickness\|time_off>` | the status button, for the selected day |
    /// | `history add <date>\|<start>\|<end>\|<task>\|<notes>` | Add, the fields typed, OK |
    /// | `history edit <id>\|<date>\|<start>\|<end>\|<task>\|<notes>` | Edit on the entry's row, the fields typed, OK |
    /// | `history delete <id>` | Delete on the entry's row |
    /// | `history answer yes` / `no` | answers the question |
    /// | `history ok` | closes the message |
    /// | `history undo` | Ctrl+Z |
    pub fn run(app: &mut App, line: &str) {
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        let send = |app: &mut App, msg: Msg| app.handle(shell::Msg::History(msg));
        let started = Instant::now();
        match verb {
            "open" => {
                send(app, Msg::Open);
                if let Ok(date) = rest.parse() {
                    send(app, Msg::Select(date));
                }
                app.history.mark("open", started);
            }
            "close" => {
                if let Some(ui) = &app.history.ui {
                    let _ = ui.window.hide();
                }
                send(app, Msg::Closed);
            }
            "month" => match rest.parse() {
                Ok(months) => {
                    send(app, Msg::Month(months));
                    app.history.mark("month", started);
                }
                Err(_) => eprintln!("dev: bad month count in {line:?}"),
            },
            "set" => match rest {
                "work" => send(app, Msg::SetStatus(None)),
                "vacation" => send(app, Msg::SetStatus(Some(TimeOffKind::Vacation))),
                "sickness" => send(app, Msg::SetStatus(Some(TimeOffKind::Sickness))),
                "time_off" => send(app, Msg::SetStatus(Some(TimeOffKind::Other))),
                _ => eprintln!("dev: bad status in {line:?}"),
            },
            "select" => match rest.parse() {
                Ok(date) => send(app, Msg::Select(date)),
                Err(_) => eprintln!("dev: bad date in {line:?}"),
            },
            "add" => {
                let fields: Vec<&str> = rest.split('|').collect();
                if let Some(date) = fields.first().and_then(|d| d.parse().ok()) {
                    send(app, Msg::Select(date));
                }
                send(app, Msg::Add);
                app.history.fill(&fields);
                send(app, Msg::Submit);
            }
            "edit" => {
                let mut fields: Vec<&str> = rest.split('|').collect();
                let Some(id) = fields.first().and_then(|id| id.parse().ok()) else {
                    eprintln!("dev: bad entry id in {line:?}");
                    return;
                };
                fields.remove(0);
                send(app, Msg::Edit(EntryId(id)));
                app.history.fill(&fields);
                send(app, Msg::Submit);
            }
            "delete" => match rest.parse() {
                Ok(id) => send(app, Msg::Delete(EntryId(id))),
                Err(_) => eprintln!("dev: bad entry id in {line:?}"),
            },
            "answer" => send(app, Msg::Answer(rest == "yes")),
            "ok" => send(app, Msg::MessageClosed),
            "undo" => send(app, Msg::Undo),
            _ => eprintln!("dev: unknown history command {line:?}"),
        }
    }
}
