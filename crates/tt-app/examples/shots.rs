//! Renders every window and dialog of the app to PNG with Slint's software renderer, in
//! English and German, light and dark, at the font scale given, by driving the real app on
//! a scratch copy of a database. Also writes the three tray icons.
//!
//! cargo run -p tt-app --example shots -- <out-dir> <seed.sqlite> [font-scale]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use tt_app::commands::Command;
use tt_app::first_run::{Imported, KindQuestion};
use tt_app::shell::{self, App, Clock, Msg, Setup};
use tt_app::view::TrayIcon;
use tt_app::{accounting, backup, reports, tasks};
use tt_core::i18n::Lang;
use tt_core::model::{FontScale, Preferences, TaskId, TaskKind, Theme};
use tt_core::reports::TimeOffKind;
use tt_core::timer::{Away, TimerRules};
use tt_store::Store;

type Error = Box<dyn std::error::Error>;

struct Variant {
    lang: Lang,
    theme: Theme,
}

fn main() -> Result<(), Error> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: shots <out-dir> <seed.sqlite> [font-scale]";
    let out = PathBuf::from(args.next().ok_or(usage)?);
    let seed = PathBuf::from(args.next().ok_or(usage)?);
    let scale: f64 = args.next().map_or(Ok(1.3), |s| s.parse())?;
    std::fs::create_dir_all(&out)?;
    for (icon, name) in [
        (TrayIcon::Idle, "idle"),
        (TrayIcon::Running, "running"),
        (TrayIcon::Paused, "paused"),
    ] {
        write_png(
            &out.join(format!("tray-{name}.png")),
            64,
            64,
            tt_app::tray::rgba(icon, 64),
        )?;
    }
    tt_app::select_backend()?;
    let variants: Vec<Variant> = [Lang::En, Lang::De]
        .into_iter()
        .flat_map(|lang| [Theme::Light, Theme::Dark].map(|theme| Variant { lang, theme }))
        .collect();
    let failures = Rc::new(RefCell::new(Vec::<String>::new()));
    let steps = Rc::new(RefCell::new(plan(
        variants,
        out,
        seed,
        scale,
        failures.clone(),
    )));
    next_step(steps);
    slint::run_event_loop_until_quit()?;
    let _ = std::fs::remove_dir_all(scratch_dir());
    let failures = failures.borrow();
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n").into())
    }
}

type Step = Box<dyn FnOnce()>;

/// Runs the steps one by one, with time between them for Slint to lay out and draw.
fn next_step(steps: Rc<RefCell<Vec<Step>>>) {
    let step = {
        let mut steps = steps.borrow_mut();
        if steps.is_empty() {
            let _ = slint::quit_event_loop();
            return;
        }
        steps.remove(0)
    };
    step();
    slint::Timer::single_shot(Duration::from_millis(400), move || next_step(steps));
}

fn plan(
    variants: Vec<Variant>,
    out: PathBuf,
    seed: PathBuf,
    scale: f64,
    failures: Rc<RefCell<Vec<String>>>,
) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    for variant in variants {
        let tag = format!(
            "{}-{}",
            variant.lang.code(),
            if variant.theme == Theme::Dark {
                "dark"
            } else {
                "light"
            }
        );
        let shot =
            |name: &'static str, tag: String, out: PathBuf, failures: Rc<RefCell<Vec<String>>>| {
                move || {
                    shell::with_app(|app| {
                        let found = app
                            .visible_windows()
                            .into_iter()
                            .find(|(n, _)| *n == name.split('-').next().unwrap_or(name));
                        let result = match found {
                            Some((_, window)) => {
                                snapshot(window, &out.join(format!("{name}-{tag}.png")))
                            }
                            None => Err(format!("{name} is not on screen").into()),
                        };
                        if let Err(e) = result {
                            failures.borrow_mut().push(format!("{name}-{tag}: {e}"));
                        }
                    });
                }
            };
        let (seed, f) = (seed.clone(), failures.clone());
        let lang = variant.lang;
        let theme = variant.theme;
        steps.push(Box::new(move || {
            if let Err(e) = start(&seed, lang, theme, scale) {
                f.borrow_mut().push(format!("start: {e}"));
            }
        }));
        steps.push(Box::new(shot(
            "timer-idle",
            tag.clone(),
            out.clone(),
            failures.clone(),
        )));
        steps.push(Box::new(|| {
            shell::dispatch(Msg::Submit("Software Development".into()))
        }));
        steps.push(Box::new(shot(
            "timer-running",
            tag.clone(),
            out.clone(),
            failures.clone(),
        )));
        steps.push(Box::new(|| {
            shell::with_app(|app| app.timer_window().invoke_set_task("e".into()));
            shell::dispatch(Msg::Edited("e".into()));
        }));
        steps.push(Box::new(shot(
            "timer-suggestions",
            tag.clone(),
            out.clone(),
            failures.clone(),
        )));
        steps.push(Box::new(|| {
            shell::dispatch(Msg::DismissSuggestions);
            shell::with_app(|app| {
                app.timer_window()
                    .invoke_set_task("Software Development".into())
            });
            let now = SystemTime::now();
            shell::dispatch(Msg::Lock {
                locked: true,
                at: now,
            });
            shell::dispatch(Msg::Lock {
                locked: false,
                at: now + Duration::from_secs(6 * 60 + 15),
            });
        }));
        steps.push(Box::new(shot(
            "timer-paused",
            tag.clone(),
            out.clone(),
            failures.clone(),
        )));
        steps.push(Box::new(shot(
            "away",
            tag.clone(),
            out.clone(),
            failures.clone(),
        )));
        steps.push(Box::new(|| {
            shell::dispatch(Msg::Away(Away::Break));
            shell::dispatch(Msg::Submit("Old Migration".into()));
        }));
        steps.push(Box::new(shot(
            "restore",
            tag.clone(),
            out.clone(),
            failures.clone(),
        )));
        steps.push(Box::new(|| {
            shell::dispatch(Msg::Restore(false));
            shell::with_app(|app| {
                app.show_error("database error: disk I/O error (an example of a store error)")
            });
        }));
        steps.push(Box::new(shot(
            "message",
            tag.clone(),
            out.clone(),
            failures.clone(),
        )));
        let mut add = |step: Step| steps.push(step);
        let shoot = |name: &'static str| -> Step {
            Box::new(shot(name, tag.clone(), out.clone(), failures.clone()))
        };
        add(Box::new(|| {
            shell::dispatch(Msg::MessageClosed);
            shell::with_app(|app| app.welcome(first_run()));
        }));
        add(shoot("message-first-run"));
        add(Box::new(|| shell::dispatch(Msg::MessageClosed)));
        add(shoot("confirm-kind"));
        add(Box::new(|| {
            shell::dispatch(Msg::Confirm(false));
            shell::dispatch(Msg::Command(Command::Reports));
            // Vacation on two days, sickness on one, and the first task excluded.
            for (day, kind) in [
                (12, TimeOffKind::Vacation),
                (13, TimeOffKind::Vacation),
                (19, TimeOffKind::Sickness),
            ] {
                shell::dispatch(Msg::Reports(reports::Msg::ToggleDay(day, kind)));
            }
            shell::dispatch(Msg::Reports(reports::Msg::ToggleTask(0, true)));
        }));
        add(shoot("reports"));
        add(Box::new(|| {
            shell::dispatch(Msg::Reports(reports::Msg::Close));
            shell::dispatch(Msg::Command(Command::Settings));
        }));
        add(shoot("settings-general"));
        add(Box::new(|| settings_tab(1)));
        add(shoot("settings-work"));
        add(Box::new(|| {
            settings_tab(2);
            shell::dispatch(Msg::Backup(backup::Msg::Create));
        }));
        add(shoot("message-backup"));
        add(Box::new(|| shell::dispatch(Msg::MessageClosed)));
        add(shoot("settings-backup"));
        add(Box::new(|| {
            shell::with_app(|app| {
                if let Some(settings) = &app.forms().settings {
                    settings.window.set_selected_backup(0);
                }
            });
            shell::dispatch(Msg::Backup(backup::Msg::Restore));
        }));
        add(shoot("confirm-restore"));
        add(Box::new(|| {
            shell::dispatch(Msg::Confirm(false));
            shell::dispatch(Msg::Settings(tt_app::settings::Msg::Cancel));
            shell::dispatch(Msg::Command(Command::Tasks));
            shell::dispatch(Msg::Tasks(tasks::Msg::Chosen(1)));
        }));
        add(shoot("tasks"));
        add(Box::new(|| {
            shell::dispatch(Msg::Tasks(tasks::Msg::Archive))
        }));
        add(shoot("confirm-archive"));
        add(Box::new(|| {
            shell::dispatch(Msg::Confirm(false));
            shell::dispatch(Msg::Tasks(tasks::Msg::Close));
            shell::dispatch(Msg::Command(Command::Accounting));
            shell::dispatch(Msg::Accounting(accounting::Msg::Chosen(0)));
        }));
        add(shoot("accounting"));
        add(Box::new(|| {
            shell::dispatch(Msg::Accounting(accounting::Msg::Close));
            if let Some(app) = shell::uninstall() {
                for (_, window) in app.visible_windows() {
                    let _ = window.hide();
                }
            }
        }));
    }
    steps
}

/// What a first start on the seed reports, with the Python app tracking a task.
fn first_run() -> Imported {
    Imported {
        folder: PathBuf::from(r"C:\Users\me\AppData\Roaming\TimeTracker\rust"),
        kinds_to_confirm: vec![KindQuestion {
            task: TaskId(10),
            name: "Bildungsurlaub".into(),
            suggested: TaskKind::Vacation,
        }],
        python_running_since: "2026-10-29T07:30:00Z".parse().ok(),
        notices: Vec::new(),
    }
}

/// The app on a fresh copy of `seed`, with Berlin time and these preferences, at a moment
/// the seed has hours for.
fn start(seed: &Path, lang: Lang, theme: Theme, scale: f64) -> Result<(), Error> {
    let dir = scratch_dir();
    std::fs::create_dir_all(&dir)?;
    let db = dir.join(format!("{}-{theme:?}.db", lang.code()));
    std::fs::copy(seed, &db)?;
    // A backup of the Python app, which the backup tab lists read-only.
    let python_backups = data_dir(lang, theme).join("backups");
    std::fs::create_dir_all(&python_backups)?;
    std::fs::write(
        python_backups.join("timetracker_backup_2026-06-30_180000.json"),
        "{}",
    )?;
    let mut store = Store::open(&db)?;
    let prefs = Preferences {
        theme,
        font_scale: FontScale::try_from(scale)?,
        accounting_columns: vec!["Cost Center".into(), "Project Code".into()],
        ..Preferences::default()
    };
    let zone = tt_store::LEGACY_ZONE;
    // 17:00 on a seed day with tracked hours, after its last entry.
    let clock = Clock::starting_at("2026-10-29T16:00:00Z".parse()?);
    let (timer, startup_effects) =
        store.start_timer(TimerRules::from_prefs(&prefs, zone), clock.now())?;
    let app = App::new(Setup {
        store,
        timer,
        startup_effects: startup_effects.into_iter().filter(|_| false).collect(),
        prefs,
        notices: Vec::new(),
        lang,
        zone,
        clock,
        tray: tt_app::tray::Tray::none(),
        first_run: None,
        paths: tt_os::DataPaths {
            data_dir: data_dir(lang, theme),
            config_dir: data_dir(lang, theme),
        },
    })?;
    shell::install(app);
    Ok(())
}

fn settings_tab(tab: i32) {
    shell::with_app(|app| {
        if let Some(settings) = &app.forms().settings {
            settings.window.set_tab(tab);
        }
    });
}

fn data_dir(lang: Lang, theme: Theme) -> PathBuf {
    scratch_dir().join(format!("{}-{theme:?}", lang.code()))
}

fn scratch_dir() -> PathBuf {
    std::env::temp_dir().join(format!("tt-shots-{}", std::process::id()))
}

fn snapshot(window: &slint::Window, path: &Path) -> Result<(), Error> {
    let buffer = window.take_snapshot()?;
    write_png(path, buffer.width(), buffer.height(), buffer.as_bytes())?;
    println!("{}", path.display());
    Ok(())
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), Error> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(rgba)?;
    Ok(())
}
