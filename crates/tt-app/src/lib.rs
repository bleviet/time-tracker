//! The time tracker desktop app: tray icon, floating timer window, interruption dialog.
//!
//! Startup order, fastest visible feedback first: single-instance lock, the first start's
//! import of the Python app's data ([`first_run`]), preferences (for the language), tray
//! icon, then the database and the timer's startup steps, then the timer window and the Slint
//! event loop. Slint runs only its software renderer.
//!
//! Layout for the windows that follow: each window gets a module under `src/` and a `.slint`
//! file under `ui/` exported from `ui/app.slint`; its command turns on in
//! [`commands::Command::available`] and is handled in `shell::App::run_command`.

slint::include_modules!();

pub mod accounting;
pub mod backup;
pub mod commands;
pub mod config;
pub mod day;
#[cfg(feature = "dev-hooks")]
mod dev;
pub mod first_run;
pub mod forms;
pub mod history;
pub mod platform;
pub mod reports;
pub mod settings;
pub mod shell;
pub mod suggest;
pub mod tasks;
pub mod tray;
pub mod tutorial;
pub mod ui;
pub mod view;

use std::process::ExitCode;
use std::sync::Arc;

use slint::ComponentHandle;
use tt_core::i18n::{Lang, tr};
use tt_core::model::LanguagePref;
use tt_core::timer::TimerRules;
use tt_os::lock::LockKind;
use tt_os::{InstanceError, InstanceGuard};
use tt_store::Store;
use tt_store::prefs;

use crate::config::{Look, Options};
use crate::shell::{App, Clock, Msg, Setup, post};
use crate::tray::{Tray, TrayView};

pub fn run(options: Options) -> ExitCode {
    let mut marks = Marks::default();
    marks.mark("main");
    draw_menus_in_windows();
    let paths = match options.paths() {
        Ok(paths) => paths,
        Err(e) => return fail(Lang::En, &e.to_string()),
    };
    let _instance = match InstanceGuard::acquire(&paths.instance_lock()) {
        Ok(guard) => Some(guard),
        Err(InstanceError::AlreadyRunning) => {
            eprintln!("Time Tracker is already running.");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("{e}");
            None
        }
    };
    let first_run = match first_run::prepare(&paths) {
        Ok(imported) => imported,
        Err(e) => {
            let lang = config::language(LanguagePref::Auto, sys_locale::get_locale().as_deref());
            return fail(lang, &first_run::failed_text(&e, lang));
        }
    };
    let mut startup_errors = Vec::new();
    let loaded = prefs::load(&paths.preferences()).unwrap_or_else(|e| {
        startup_errors.push(format!("{}: {e}", paths.preferences().display()));
        prefs::Loaded {
            prefs: Default::default(),
            notices: Vec::new(),
        }
    });
    let lang = config::language(loaded.prefs.language, sys_locale::get_locale().as_deref());
    marks.mark("prefs");

    let initial = TrayView {
        icon: view::TrayIcon::Idle,
        tooltip: tr(lang, "app.ready").to_owned(),
        menu: vec![commands::MenuEntry::Item {
            label: tr(lang, "tray.quit").to_owned(),
            command: commands::Command::Quit,
            checked: None,
        }],
    };
    let sink: tray::Sink = Arc::new(|event| post(Msg::from(event)));
    #[cfg(not(target_os = "macos"))]
    let tray = start_tray(initial, lang, sink);
    marks.mark("tray");

    if let Err(e) = select_backend() {
        eprintln!("no window system: {e}");
        return ExitCode::FAILURE;
    }
    marks.mark("backend");

    let zone = config::zone();
    let clock = Clock::default();
    let mut store = match Store::open(paths.database()) {
        Ok(store) => store,
        Err(e) => return fail(lang, &format!("{}: {e}", paths.database().display())),
    };
    let rules = TimerRules::from_prefs(&loaded.prefs, zone);
    let (timer, startup_effects) = match store.start_timer(rules, clock.now()) {
        Ok(started) => started,
        Err(e) => return fail(lang, &e.to_string()),
    };
    marks.mark("store");

    #[cfg(target_os = "macos")]
    let tray = Tray::none();
    let app = match App::new(Setup {
        store,
        timer,
        startup_effects,
        prefs: loaded.prefs,
        notices: loaded.notices,
        lang,
        zone,
        clock,
        tray,
        paths,
        first_run,
    }) {
        Ok(app) => app,
        Err(e) => {
            eprintln!("timer window: {e}");
            return ExitCode::FAILURE;
        }
    };
    marks.mark("window");
    if options.measure {
        report_first_frame(app.timer_window(), marks);
    }
    shell::install(app);
    for error in startup_errors {
        post_error(error);
    }
    #[cfg(target_os = "macos")]
    {
        // AppKit wants the status item created once the event loop runs.
        let _ = slint::invoke_from_event_loop(move || {
            shell::attach_tray(start_tray(initial, lang, sink))
        });
    }

    let monitor = tt_os::lock::start(|event| {
        let locked = match event.kind {
            LockKind::Locked | LockKind::Sleep => true,
            LockKind::Unlocked | LockKind::Wake => false,
        };
        post(Msg::Lock {
            locked,
            at: event.at,
        });
    });
    if let Err(e) = monitor {
        eprintln!("lock monitor: {e}");
    }

    let result = slint::run_event_loop_until_quit();
    drop(shell::uninstall());
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("event loop: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The winit backend with the software renderer, chosen here so no environment variable
/// can pick another.
pub fn select_backend() -> Result<(), slint::PlatformError> {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(ui::window_attributes)
        .select()
}

/// Makes Slint draw its context menus itself on every system. Its native ones do nothing when
/// an entry is chosen: the `muda` library they use sends choices to one handler per process,
/// and the tray icon has it.
fn draw_menus_in_windows() {
    // SAFETY: `run` calls this first, before the app starts a thread.
    unsafe { std::env::set_var("SLINT_NO_MUDA", "1") };
}

fn start_tray(initial: TrayView, lang: Lang, sink: tray::Sink) -> Tray {
    Tray::start(initial, tr(lang, "app.name"), sink).unwrap_or_else(|e| {
        eprintln!("no tray icon: {e}");
        Tray::none()
    })
}

fn post_error(text: String) {
    let _ = slint::invoke_from_event_loop(move || {
        shell::with_app(|app| app.show_error(&text));
    });
}

/// Shows `text` in an error dialog and waits until it is closed.
fn fail(lang: Lang, text: &str) -> ExitCode {
    eprintln!("{text}");
    let _ = select_backend();
    if let Ok(dialog) = MessageDialog::new() {
        apply_look!(dialog, Look::from_prefs(&Default::default()));
        dialog.set_heading(tr(lang, "dialog.error").into());
        dialog.set_message(text.into());
        dialog.set_ok_label(tr(lang, "dialog.ok").into());
        dialog.on_answer(|_| {
            let _ = slint::quit_event_loop();
        });
        let _ = dialog.run();
    }
    ExitCode::FAILURE
}

/// Points of the startup, in milliseconds since the process was created.
#[derive(Default)]
struct Marks(Vec<(&'static str, f64)>);

impl Marks {
    fn mark(&mut self, name: &'static str) {
        self.0.push((name, platform::ms_since_process_start()));
    }
}

/// Prints the startup marks and the first presented frame of the timer window, then quits.
/// The frame counts once a zero timer queued on its first redraw fires, which is after
/// Slint rendered and presented it (the prototype's method).
fn report_first_frame(window: &TimerWindow, marks: Marks) {
    use slint::winit_030::{EventResult, WinitWindowAccessor as _, winit};
    let mut marks = Some(marks);
    window.window().on_winit_window_event(move |_, event| {
        if matches!(event, winit::event::WindowEvent::RedrawRequested)
            && let Some(marks) = marks.take()
        {
            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                let paint = platform::ms_since_process_start();
                let line: Vec<String> = marks
                    .0
                    .iter()
                    .map(|(name, ms)| format!("{name}_ms={ms:.1}"))
                    .collect();
                println!("MEASURE {} paint_ms={paint:.1}", line.join(" "));
                let _ = slint::quit_event_loop();
            });
        }
        EventResult::Propagate
    });
}
