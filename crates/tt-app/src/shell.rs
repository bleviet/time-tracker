//! The running app: the store, the timer, the windows and the tray, on the UI thread.
//!
//! Everything that happens arrives as a [`Msg`]: clicks and keys from Slint, menu choices
//! from the tray, lock events from the monitor thread, and the one-second tick. [`post`]
//! queues a message on the Slint event loop from any thread, and [`App::handle`] runs it,
//! then redraws the tray and the timer window from the new state. Store errors open a
//! dialog; nothing here panics on I/O.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use chrono::{DateTime, TimeDelta, Utc};
use chrono_tz::Tz;
use slint::{CloseRequestResponse, ComponentHandle, Model, ModelRc, SharedString, VecModel};
use tt_core::i18n::{Lang, tr, tr_args};
use tt_core::model::{Preferences, PrefsNotice, TaskId, TaskKind};
use tt_core::timer::{Away, Effect, Event, State, Timer};
use tt_os::DataPaths;
use tt_store::Store;

use crate::commands::{self, Command, MenuEntry};
use crate::config::Look;
use crate::day::Day;
use crate::first_run::{Imported, KindQuestion};
use crate::forms::Forms;
use crate::history::{self, History};
use crate::suggest::suggestions;
use crate::tray::{Tray, TrayEvent, TrayView};
use crate::ui::{self, Place};
use crate::view::{self, Notice, Reaction, Snapshot};
use crate::{InterruptionDialog, MenuRow, MessageDialog, TimerWindow, apply_look};

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Command(Command),
    /// Enter in the task input: track the task with this name.
    Submit(String),
    /// The start/stop button, with the input's text.
    Toggle(String),
    /// The input's text changed.
    Edited(String),
    /// A suggestion was chosen.
    Pick(String),
    DismissSuggestions,
    Tick,
    Lock {
        locked: bool,
        at: SystemTime,
    },
    /// The answer of the interruption dialog.
    Away(Away),
    /// The answer to "restore the archived task?".
    Restore(bool),
    MessageClosed,
    TrayActivated,
    /// The timer window's close button.
    TimerClosed,
    Reports(crate::reports::Msg),
    Settings(crate::settings::Msg),
    Tasks(crate::tasks::Msg),
    Accounting(crate::accounting::Msg),
    Backup(crate::backup::Msg),
    /// The answer to a question of [`Forms`].
    Confirm(bool),
    History(history::Msg),
    /// Yes to a first start's question whether a task is of `kind`.
    SetKind {
        task: TaskId,
        kind: TaskKind,
    },
}

impl From<TrayEvent> for Msg {
    fn from(event: TrayEvent) -> Msg {
        match event {
            TrayEvent::Activated => Msg::TrayActivated,
            TrayEvent::Command(command) => Msg::Command(command),
        }
    }
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Queues `msg` for the app. Callable from any thread.
pub fn post(msg: Msg) {
    let _ = slint::invoke_from_event_loop(move || dispatch(msg));
}

/// Runs `msg` now, or queues it again while the app is busy with another message.
pub fn dispatch(msg: Msg) {
    let busy = APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut app) => {
            if let Some(app) = app.as_mut() {
                app.handle(msg);
            }
            None
        }
        Err(_) => Some(msg),
    });
    if let Some(msg) = busy {
        post(msg);
    }
}

/// Runs `f` on the app unless a message is running.
pub fn with_app(f: impl FnOnce(&mut App)) {
    APP.with(|cell| {
        if let Ok(mut app) = cell.try_borrow_mut()
            && let Some(app) = app.as_mut()
        {
            f(app);
        }
    });
}

#[cfg(target_os = "macos")]
pub fn attach_tray(tray: Tray) {
    with_app(|app| {
        app.tray = tray;
        app.render();
    });
}

pub fn install(app: App) {
    APP.with(|cell| *cell.borrow_mut() = Some(app));
}

/// Takes the app out, so it is dropped (and the tray icon removed) before the process ends.
pub fn uninstall() -> Option<App> {
    APP.with(|cell| cell.borrow_mut().take())
}

/// The clock the timer reads: real time, moved by `--features dev-hooks` scripts only.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clock {
    offset: TimeDelta,
}

impl Clock {
    /// A clock that reads `at` now and runs on from there: for previews on fixture data.
    pub fn starting_at(at: DateTime<Utc>) -> Clock {
        Clock {
            offset: at - DateTime::<Utc>::from(SystemTime::now()),
        }
    }

    pub fn now(&self) -> DateTime<Utc> {
        self.at(SystemTime::now())
    }

    pub fn at(&self, instant: SystemTime) -> DateTime<Utc> {
        DateTime::<Utc>::from(instant) + self.offset
    }

    #[cfg(feature = "dev-hooks")]
    pub fn advance(&mut self, by: TimeDelta) {
        self.offset += by;
    }
}

/// What the shell starts with.
pub struct Setup {
    pub store: Store,
    pub timer: Timer,
    pub startup_effects: Vec<Effect>,
    pub prefs: Preferences,
    pub notices: Vec<PrefsNotice>,
    pub lang: Lang,
    pub zone: Tz,
    pub clock: Clock,
    pub tray: Tray,
    pub paths: DataPaths,
    /// What the first start copied from the Python app.
    pub first_run: Option<Imported>,
}

pub struct App {
    pub(crate) store: Store,
    pub(crate) timer: Timer,
    pub(crate) prefs: Preferences,
    pub(crate) lang: Lang,
    pub(crate) zone: Tz,
    pub(crate) look: Look,
    pub(crate) clock: Clock,
    pub(crate) day: Day,
    tray: Tray,
    pub(crate) window: TimerWindow,
    window_visible: bool,
    context_menu: Vec<MenuEntry>,
    suggestion_model: Rc<VecModel<SharedString>>,
    away: Option<InterruptionDialog>,
    question: Option<MessageDialog>,
    pending_restore: Option<String>,
    messages: Option<MessageDialog>,
    message_lines: Vec<String>,
    pub(crate) paths: DataPaths,
    pub(crate) forms: Forms,
    pub(crate) history: History,
    /// First-start questions not asked yet.
    pub(crate) pending_kinds: VecDeque<KindQuestion>,
    _ticker: slint::Timer,
    #[cfg(feature = "dev-hooks")]
    pub(crate) dev: crate::dev::Hooks,
}

impl App {
    pub fn new(setup: Setup) -> Result<App, slint::PlatformError> {
        let Setup {
            store,
            timer,
            startup_effects,
            prefs,
            notices,
            lang,
            zone,
            clock,
            tray,
            paths,
            first_run,
        } = setup;
        let look = Look::from_prefs(&prefs);
        let window = ui::tool_window(TimerWindow::new)?;
        let suggestion_model = Rc::new(VecModel::default());
        setup_timer_window(&window, lang, look, &suggestion_model);
        let ticker = slint::Timer::default();
        ticker.start(slint::TimerMode::Repeated, Duration::from_secs(1), || {
            dispatch(Msg::Tick)
        });
        let mut app = App {
            store,
            timer,
            prefs,
            lang,
            zone,
            look,
            clock,
            day: Day::default(),
            tray,
            window,
            window_visible: false,
            context_menu: Vec::new(),
            suggestion_model,
            away: None,
            question: None,
            pending_restore: None,
            messages: None,
            message_lines: Vec::new(),
            paths,
            forms: Forms::default(),
            history: History::default(),
            pending_kinds: VecDeque::new(),
            _ticker: ticker,
            #[cfg(feature = "dev-hooks")]
            dev: crate::dev::Hooks::from_env(),
        };
        app.reload_day();
        app.show_timer();
        crate::backup::start_schedule(&app.forms.backup_timer);
        for effect in &startup_effects {
            app.react(effect);
        }
        if !notices.is_empty() {
            let body: Vec<String> = notices.iter().map(|n| n.text(lang)).collect();
            app.notify(Notice {
                title: tr(lang, "settings.title").to_owned(),
                body: body.join("\n"),
                warning: true,
            });
        }
        if let Some(imported) = first_run {
            app.welcome(imported);
        }
        app.render();
        Ok(app)
    }

    pub fn show_error(&mut self, text: &str) {
        let heading = tr(self.lang, "dialog.error").to_owned();
        self.show_message(&heading, text);
    }

    pub fn timer_window(&self) -> &TimerWindow {
        &self.window
    }

    /// The report, settings, task and accounting windows.
    pub fn forms(&self) -> &Forms {
        &self.forms
    }

    /// The windows on screen, by name: `timer`, `away`, `restore`, `message`, those of
    /// [`Forms::windows`], and those of [`History::visible_windows`].
    pub fn visible_windows(&self) -> Vec<(&'static str, &slint::Window)> {
        [
            ("timer", Some(self.window.window())),
            ("away", self.away.as_ref().map(|d| d.window())),
            ("restore", self.question.as_ref().map(|d| d.window())),
            ("message", self.messages.as_ref().map(|d| d.window())),
        ]
        .into_iter()
        .filter_map(|(name, window)| Some((name, window?)))
        .chain(self.forms.windows())
        .filter(|(_, window)| window.is_visible())
        .chain(self.history.visible_windows())
        .collect()
    }

    pub fn handle(&mut self, msg: Msg) {
        let now = self.clock.now();
        match msg {
            Msg::Command(command) => self.run_command(command, now),
            Msg::Submit(name) => self.start_by_name(name, now),
            Msg::Toggle(name) => match self.timer.state() {
                State::Idle => self.start_by_name(name, now),
                State::Running { .. } | State::Paused { .. } => self.timer_event(Event::Stop, now),
            },
            Msg::Edited(text) => {
                let found = suggestions(&text, &self.day.tasks, &self.day.recent);
                self.show_suggestions(found);
            }
            Msg::Pick(name) => self.start_by_name(name, now),
            Msg::DismissSuggestions => self.show_suggestions(Vec::new()),
            Msg::Tick => {
                self.timer_event(Event::Tick, now);
                if self.window_visible {
                    // Monitors come and go while the window is open, too.
                    let height = self.window.get_bar_height()
                        + self.window.get_row_height() * self.suggestion_model.row_count() as f32;
                    ui::keep_reachable(
                        self.window.window(),
                        self.window.get_bar_width(),
                        height,
                        Place::BottomRight,
                    );
                }
                #[cfg(feature = "dev-hooks")]
                self.run_dev_commands();
            }
            Msg::Lock { locked, at } => {
                let event = if locked {
                    Event::Lock
                } else {
                    Event::Unlock { choice: None }
                };
                self.timer_event(event, self.clock.at(at));
            }
            Msg::Away(choice) => {
                if let Some(dialog) = &self.away {
                    let _ = dialog.hide();
                }
                self.timer_event(
                    Event::Unlock {
                        choice: Some(choice),
                    },
                    now,
                );
            }
            Msg::Restore(restore) => {
                if let Some(dialog) = &self.question {
                    let _ = dialog.hide();
                }
                if let Some(name) = self.pending_restore.take() {
                    self.timer_event(
                        Event::StartByName {
                            name,
                            restore: Some(restore),
                        },
                        now,
                    );
                }
            }
            Msg::MessageClosed => {
                if let Some(dialog) = &self.messages {
                    let _ = dialog.hide();
                }
                self.message_lines.clear();
                self.ask_next_kind();
            }
            Msg::TrayActivated => self.show_timer(),
            Msg::TimerClosed if self.prefs.minimize_to_tray => self.hide_timer(),
            Msg::TimerClosed => self.quit(now),
            Msg::Reports(msg) => self.reports_msg(msg, now),
            Msg::Settings(msg) => self.settings_msg(msg),
            Msg::Tasks(msg) => self.tasks_msg(msg, now),
            Msg::Accounting(msg) => self.accounting_msg(msg, now),
            Msg::Backup(msg) => self.backup_msg(msg, now),
            Msg::Confirm(yes) => {
                if let Some(msg) = self.forms.confirm.answer(yes) {
                    self.handle(msg);
                }
                self.ask_next_kind();
            }
            Msg::History(msg) => self.history_msg(msg, now),
            Msg::SetKind { task, kind } => self.set_kind(task, kind),
        }
        self.render();
    }

    fn run_command(&mut self, command: Command, now: DateTime<Utc>) {
        match command {
            Command::ShowTimer => self.show_timer(),
            Command::HideTimer => self.hide_timer(),
            Command::Start(task) => self.timer_event(Event::Start(task), now),
            Command::Stop => self.timer_event(Event::Stop, now),
            Command::Quit => self.quit(now),
            Command::Reports => self.open_reports(now),
            Command::Tasks => self.open_tasks(),
            Command::Accounting => self.open_accounting(),
            Command::Settings => self.open_settings(),
            Command::Tutorial => self.open_tutorial(),
            Command::History => self.history_msg(history::Msg::Open, now),
        }
    }

    /// Runs one message of the history window, then what it asks of the shell.
    fn history_msg(&mut self, msg: history::Msg, now: DateTime<Utc>) {
        let mut env = history::Env {
            store: &mut self.store,
            prefs: &self.prefs,
            ctx: history::context(&self.prefs, self.zone, now, self.lang),
            look: self.look,
        };
        match self.history.handle(msg, &mut env) {
            Ok(history::Out::Nothing) => {}
            Ok(history::Out::Changed) => {
                self.reload_day();
                self.refresh_forms();
            }
            Ok(history::Out::StopTimer) => {
                self.timer_event(Event::Stop, now);
                if self.timer.state() == State::Idle {
                    self.history_msg(history::Msg::Resume, now);
                } else {
                    self.history.cancel_change();
                }
            }
            Ok(history::Out::Prefs(prefs)) => {
                if let Err(e) = tt_store::prefs::save(&self.paths.preferences(), &prefs) {
                    self.show_error(&format!("{}: {e}", self.paths.preferences().display()));
                    return;
                }
                self.apply_prefs(prefs);
            }
            Ok(history::Out::Report(period)) => self.open_reports_on(period, now),
            Err(e) => self.show_error(&e.to_string()),
        }
    }

    fn start_by_name(&mut self, name: String, now: DateTime<Utc>) {
        self.show_suggestions(Vec::new());
        self.timer_event(
            Event::StartByName {
                name,
                restore: None,
            },
            now,
        );
    }

    /// Runs one timer event on the store, then shows what it changed.
    pub(crate) fn timer_event(&mut self, event: Event, now: DateTime<Utc>) {
        let date_before = self.day.date;
        match self.store.timer_event(&mut self.timer, &event, now) {
            Ok(effects) => {
                let today = now.with_timezone(&self.zone).date_naive();
                if event != Event::Tick || today != date_before {
                    self.reload_day();
                }
                for effect in &effects {
                    self.react(effect);
                }
            }
            Err(e) => self.show_error(&e.to_string()),
        }
    }

    pub(crate) fn reload_day(&mut self) {
        match Day::load(&self.store, self.zone, self.clock.now()) {
            Ok(day) => self.day = day,
            Err(e) => self.show_error(&e.to_string()),
        }
        self.refresh_history();
    }

    /// Reads the history window's month again, when it is open.
    pub(crate) fn refresh_history(&mut self) {
        self.history_msg(history::Msg::Refresh, self.clock.now());
    }

    pub(crate) fn react(&mut self, effect: &Effect) {
        let Some(reaction) = view::react(effect, self.lang, &self.day.tasks) else {
            return;
        };
        match reaction {
            Reaction::Notify(notice) => self.notify(notice),
            Reaction::AskAway(away) => self.ask_away(away),
            Reaction::AskRestore { name } => self.ask_restore(name),
            Reaction::ShowTask(name) => self.window.invoke_set_task(name.into()),
            Reaction::ClearTask => self.window.invoke_set_task(SharedString::new()),
        }
    }

    pub(crate) fn notify(&mut self, notice: Notice) {
        if !self.tray.notify(&notice) {
            eprintln!("{}: {}", notice.title, notice.body);
        }
    }

    /// Puts `look` and `lang` on every window. The dialogs set their texts when they are
    /// made, so hidden ones are dropped and made again in the new language.
    pub(crate) fn restyle(&mut self, look: Look, lang: Lang) {
        self.look = look;
        self.lang = lang;
        setup_timer_window(&self.window, lang, look, &self.suggestion_model);
        if self.away.as_ref().is_some_and(|d| !d.window().is_visible()) {
            self.away = None;
        }
        if self
            .question
            .as_ref()
            .is_some_and(|d| !d.window().is_visible())
        {
            self.question = None;
        }
        if self
            .messages
            .as_ref()
            .is_some_and(|d| !d.window().is_visible())
        {
            self.messages = None;
        }
        self.forms.restyle(look, lang);
        self.history.restyle(look, lang);
    }

    /// The tray and the timer window, from the current state.
    fn render(&mut self) {
        let now = self.clock.now();
        let state = self.timer.state();
        let upto = match state {
            State::Paused { locked_at, .. } => locked_at,
            _ => now,
        };
        let tracked = match state {
            State::Idle => None,
            State::Running { entry, .. } | State::Paused { entry, .. } => Some(entry.task),
        };
        let (task_seconds, today_seconds) = self.day.totals(self.zone, upto, tracked);
        let snapshot = Snapshot {
            lang: self.lang,
            state,
            tasks: &self.day.tasks,
            recent: &self.day.recent,
            task_seconds,
            today_seconds,
            show_seconds: self.prefs.show_seconds_in_tray,
            timer_visible: self.window_visible,
        };
        self.tray.update(TrayView {
            icon: view::tray_icon(&state),
            tooltip: view::tooltip(&snapshot),
            menu: commands::tray_menu(&snapshot),
        });
        let shown = view::timer_view(&snapshot);
        self.window.set_time(shown.time.into());
        self.window.set_today(shown.today.into());
        self.window.set_tracking(shown.tracking);
        self.window.set_paused(shown.paused);
        let menu = commands::context_menu(&snapshot);
        if menu != self.context_menu {
            let rows: Vec<MenuRow> = menu.iter().filter_map(menu_row).collect();
            self.window.set_menu(ModelRc::new(VecModel::from(rows)));
            self.context_menu = menu;
        }
    }

    /// Shows `names` under or over the bar. The bar keeps its place on screen: when the list
    /// opens above it, the window grows upward.
    fn show_suggestions(&mut self, names: Vec<String>) {
        let old_rows = self.suggestion_model.row_count();
        let new_rows = names.len();
        self.window.set_highlighted(-1);
        if old_rows == new_rows
            && names
                .iter()
                .zip(self.suggestion_model.iter())
                .all(|(a, b)| a.as_str() == b.as_str())
        {
            return;
        }
        let window = self.window.window();
        if old_rows == 0 && new_rows > 0 {
            self.window.set_suggestions_above(ui::in_lower_half(window));
        }
        let row = self.window.get_row_height();
        let width = self.window.get_bar_width();
        let height = self.window.get_bar_height() + row * new_rows as f32;
        if self.window.get_suggestions_above() && old_rows != new_rows {
            let scale = window.scale_factor();
            let mut position = window.position();
            position.y -= ((new_rows as f32 - old_rows as f32) * row * scale).round() as i32;
            window.set_position(position);
        }
        window.set_size(slint::LogicalSize::new(width, height));
        self.suggestion_model.set_vec(
            names
                .into_iter()
                .map(SharedString::from)
                .collect::<Vec<_>>(),
        );
    }

    fn show_timer(&mut self) {
        if !self.window_visible {
            let window = self.window.window();
            let height = self.window.get_bar_height()
                + self.window.get_row_height() * self.suggestion_model.row_count() as f32;
            if window.position() == slint::PhysicalPosition::default() {
                ui::place(
                    window,
                    self.window.get_bar_width(),
                    height,
                    Place::BottomRight,
                );
            }
            // A position kept from a monitor that is gone since (an unplugged dock) would show
            // the window where nobody can see it: it has no frame and no taskbar button.
            ui::keep_reachable(
                window,
                self.window.get_bar_width(),
                height,
                Place::BottomRight,
            );
            if let Err(e) = self.window.show() {
                eprintln!("timer window: {e}");
                return;
            }
            self.window_visible = true;
        }
        ui::raise(self.window.window());
        self.window.invoke_focus_input();
    }

    fn hide_timer(&mut self) {
        self.show_suggestions(Vec::new());
        if self.tray.is_shown() {
            let _ = self.window.hide();
            self.window_visible = false;
        } else {
            ui::minimize(self.window.window());
        }
    }

    fn ask_away(&mut self, away: TimeDelta) {
        let lang = self.lang;
        let dialog = match &self.away {
            Some(dialog) => dialog,
            None => match InterruptionDialog::new() {
                Ok(dialog) => {
                    apply_look!(dialog, self.look);
                    dialog.set_heading(tr(lang, "interruption.title").into());
                    dialog.set_question(tr(lang, "interruption.question").into());
                    dialog.set_break_label(tr(lang, "interruption.btn_break").into());
                    dialog.set_work_label(tr(lang, "interruption.btn_work").into());
                    dialog.on_answer(|work| {
                        post(Msg::Away(if work { Away::Work } else { Away::Break }))
                    });
                    dialog.on_show_timer(|| post(Msg::Command(Command::ShowTimer)));
                    dialog.window().on_close_requested(|| {
                        post(Msg::Away(Away::Break));
                        CloseRequestResponse::HideWindow
                    });
                    self.away.insert(dialog)
                }
                Err(e) => {
                    eprintln!("interruption dialog: {e}");
                    return;
                }
            },
        };
        dialog.set_message(view::away_message(away, lang).into());
        show_dialog(
            dialog.window(),
            dialog.get_natural_width(),
            dialog.get_natural_height(),
        );
        let _ = dialog.show();
        ui::raise(dialog.window());
    }

    fn ask_restore(&mut self, name: String) {
        let lang = self.lang;
        let Some(dialog) = self.message_dialog(true) else {
            return;
        };
        dialog.set_heading(tr(lang, "task.restore_title").into());
        dialog.set_message(view::restore_question(&name, lang).into());
        show_dialog(
            dialog.window(),
            dialog.get_natural_width(),
            dialog.get_natural_height(),
        );
        let _ = dialog.show();
        ui::raise(dialog.window());
        self.pending_restore = Some(name);
    }

    /// An error or notice in a dialog. Messages that arrive while it is open are added to it.
    /// Plays the video tutorial in the system's video player: Slint has no video widget.
    fn open_tutorial(&mut self) {
        let lang = self.lang;
        match crate::tutorial::video() {
            Ok(path) => {
                if let Err(e) = crate::tutorial::open(&path) {
                    let text = tr_args(lang, "main.video_unavailable", &[("error", &e)]);
                    self.show_message(tr(lang, "error"), &text);
                }
            }
            Err(expected) => {
                let text = tr_args(lang, "main.video_missing", &[("path", &expected.display())]);
                self.show_message(tr(lang, "error"), &text);
            }
        }
    }

    pub(crate) fn show_message(&mut self, heading: &str, text: &str) {
        eprintln!("{heading}: {text}");
        self.message_lines.push(text.to_owned());
        let message = self.message_lines.join("\n\n");
        let Some(dialog) = self.message_dialog(false) else {
            return;
        };
        dialog.set_heading(heading.into());
        dialog.set_message(message.into());
        show_dialog(
            dialog.window(),
            dialog.get_natural_width(),
            dialog.get_natural_height(),
        );
        let _ = dialog.show();
        ui::raise(dialog.window());
    }

    pub(crate) fn message_open(&self) -> bool {
        self.messages
            .as_ref()
            .is_some_and(|d| d.window().is_visible())
    }

    /// The restore question (`question`) or the message dialog, created on first use.
    fn message_dialog(&mut self, question: bool) -> Option<&MessageDialog> {
        let slot = if question {
            &mut self.question
        } else {
            &mut self.messages
        };
        if slot.is_none() {
            let dialog = match MessageDialog::new() {
                Ok(dialog) => dialog,
                Err(e) => {
                    eprintln!("dialog: {e}");
                    return None;
                }
            };
            apply_look!(dialog, self.look);
            dialog.set_question(question);
            dialog.set_ok_label(tr(self.lang, "dialog.ok").into());
            dialog.set_yes_label(tr(self.lang, "dialog.yes").into());
            dialog.set_no_label(tr(self.lang, "dialog.no").into());
            let answer = move |yes: bool| {
                if question {
                    Msg::Restore(yes)
                } else {
                    Msg::MessageClosed
                }
            };
            dialog.on_answer(move |yes| post(answer(yes)));
            dialog.on_show_timer(|| post(Msg::Command(Command::ShowTimer)));
            dialog.window().on_close_requested(move || {
                post(answer(false));
                CloseRequestResponse::HideWindow
            });
            *slot = Some(dialog);
        }
        slot.as_ref()
    }

    /// Stops tracking, as the Python app did on quit, and ends the event loop.
    fn quit(&mut self, now: DateTime<Utc>) {
        self.timer_event(Event::Stop, now);
        let _ = self.window.hide();
        let _ = slint::quit_event_loop();
    }

    #[cfg(feature = "dev-hooks")]
    fn run_dev_commands(&mut self) {
        let commands = self.dev.take();
        if commands.is_empty() {
            return;
        }
        for command in commands {
            crate::dev::run(self, &command);
        }
        let state = self.dev_state();
        self.dev.report(&state);
    }

    /// Puts the timer window at physical `x y`, as a monitor that is unplugged later leaves it.
    #[cfg(feature = "dev-hooks")]
    pub(crate) fn dev_move(&mut self, rest: &str) {
        let mut parts = rest.split_whitespace().map(str::parse::<i32>);
        match (parts.next(), parts.next()) {
            (Some(Ok(x)), Some(Ok(y))) => self
                .window
                .window()
                .set_position(slint::PhysicalPosition::new(x, y)),
            _ => eprintln!("dev: move needs <x> <y>"),
        }
    }

    #[cfg(feature = "dev-hooks")]
    pub(crate) fn dev_state(&self) -> String {
        let state = match self.timer.state() {
            State::Idle => "idle",
            State::Running { .. } => "running",
            State::Paused { .. } => "paused",
        };
        let open = |w: Option<&slint::Window>| w.is_some_and(|w| w.is_visible());
        let forms: Vec<&str> = self
            .forms
            .windows()
            .into_iter()
            .filter(|(_, w)| w.is_visible())
            .map(|(name, _)| name)
            .collect();
        format!(
            "state={state} timer_visible={} timer_pos={},{} away_dialog={} restore_dialog={} message_dialog={} suggestions={} offset_s={} forms={} {}",
            self.window_visible,
            self.window.window().position().x,
            self.window.window().position().y,
            open(self.away.as_ref().map(|d| d.window())),
            open(self.question.as_ref().map(|d| d.window())),
            open(self.messages.as_ref().map(|d| d.window())),
            self.suggestion_model.row_count(),
            self.clock.offset.num_seconds(),
            forms.join(","),
            self.history.dev_state(),
        )
    }
}

fn setup_timer_window(
    window: &TimerWindow,
    lang: Lang,
    look: Look,
    suggestions: &Rc<VecModel<SharedString>>,
) {
    apply_look!(window, look);
    window.set_heading(tr(lang, "main.title").into());
    window.set_placeholder(tr(lang, "main.task_placeholder").into());
    window.set_start_label(tr(lang, "main.start").into());
    window.set_stop_label(tr(lang, "main.stop").into());
    window.set_hide_label(tr(lang, "main.hide").into());
    window.set_history_label(tr(lang, "main.history").into());
    window.set_settings_label(tr(lang, "main.settings").into());
    window.set_tutorial_label(tr(lang, "main.video_tutorial").into());
    window.set_today_caption(tr(lang, "main.today").into());
    window.set_suggestions(ModelRc::from(suggestions.clone()));
    window.on_submit(|text| post(Msg::Submit(text.into())));
    window.on_toggle(|text| post(Msg::Toggle(text.into())));
    window.on_edited(|text| post(Msg::Edited(text.into())));
    window.on_pick(|name| post(Msg::Pick(name.into())));
    window.on_dismiss_suggestions(|| post(Msg::DismissSuggestions));
    window.on_hide_window(|| post(Msg::Command(Command::HideTimer)));
    window.on_show_timer(|| post(Msg::Command(Command::ShowTimer)));
    window.on_command(|id| {
        if let Some(command) = Command::parse(&id) {
            post(Msg::Command(command));
        }
    });
    let weak = window.as_weak();
    window.on_drag_window(move || {
        if let Some(window) = weak.upgrade() {
            ui::drag(window.window());
        }
    });
    window.window().on_close_requested(|| {
        post(Msg::TimerClosed);
        CloseRequestResponse::KeepWindowShown
    });
}

/// Sizes a reused dialog to its new message, and centers it when it opens.
fn show_dialog(window: &slint::Window, width: f32, height: f32) {
    window.set_size(slint::LogicalSize::new(width, height));
    if !window.is_visible() {
        ui::place(window, width, height, Place::Center);
    }
}

fn menu_row(entry: &MenuEntry) -> Option<MenuRow> {
    match entry {
        MenuEntry::Item {
            label,
            command,
            checked,
        } => Some(MenuRow {
            id: command.id().into(),
            label: label.into(),
            checked: checked.unwrap_or(false),
        }),
        MenuEntry::Separator => None,
    }
}
