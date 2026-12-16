//! Renders the history window and its dialogs to PNG with Slint's software renderer, in
//! English and German, light and dark, by driving the real app on a scratch copy of a
//! database: March 2026 on a plain day, a day with regulation warnings, the manual entry
//! dialog, the question before a status replaces work, and the report window that Generate Report
//! opens on the selected month.
//!
//! cargo run -p tt-app --example history_shots -- <out-dir> <seed.sqlite> <user_prefs.json> [font-scale]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use tt_app::commands::Command;
use tt_app::history;
use tt_app::shell::{self, App, Clock, Msg, Setup};
use tt_core::i18n::Lang;
use tt_core::model::{FontScale, Theme};
use tt_core::reports::TimeOffKind;
use tt_core::timer::TimerRules;
use tt_store::{Store, prefs};

type Error = Box<dyn std::error::Error>;

fn main() -> Result<(), Error> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: history_shots <out-dir> <seed.sqlite> <user_prefs.json> [font-scale]";
    let out = PathBuf::from(args.next().ok_or(usage)?);
    let seed = PathBuf::from(args.next().ok_or(usage)?);
    let prefs_file = PathBuf::from(args.next().ok_or(usage)?);
    let scale: f64 = args.next().map_or(Ok(1.3), |s| s.parse())?;
    std::fs::create_dir_all(&out)?;
    tt_app::select_backend()?;
    let failures = Rc::new(RefCell::new(Vec::<String>::new()));
    let mut steps: Vec<Step> = Vec::new();
    for lang in [Lang::En, Lang::De] {
        for theme in [Theme::Light, Theme::Dark] {
            let tag = format!(
                "{}-{}",
                lang.code(),
                if theme == Theme::Dark {
                    "dark"
                } else {
                    "light"
                }
            );
            plan(
                &mut steps,
                Variant {
                    lang,
                    theme,
                    scale,
                    tag,
                },
                &seed,
                &prefs_file,
                &out,
                &failures,
            );
        }
    }
    next_step(Rc::new(RefCell::new(steps)));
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

struct Variant {
    lang: Lang,
    theme: Theme,
    scale: f64,
    tag: String,
}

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

fn history(msg: history::Msg) -> Step {
    Box::new(move || shell::dispatch(Msg::History(msg)))
}

fn plan(
    steps: &mut Vec<Step>,
    variant: Variant,
    seed: &Path,
    prefs_file: &Path,
    out: &Path,
    failures: &Rc<RefCell<Vec<String>>>,
) {
    let shot = |window: &'static str, name: &'static str| -> Step {
        let path = out.join(format!("{name}-{}.png", variant.tag));
        let failures = failures.clone();
        Box::new(move || {
            shell::with_app(|app| {
                let result = match app
                    .visible_windows()
                    .into_iter()
                    .find(|(n, _)| *n == window)
                {
                    Some((_, window)) => snapshot(window, &path),
                    None => Err(format!("{window} is not on screen").into()),
                };
                if let Err(e) = result {
                    failures
                        .borrow_mut()
                        .push(format!("{}: {e}", path.display()));
                }
            })
        })
    };
    let day = |text: &str| text.parse().expect("an ISO date");
    let (seed, prefs_file, f) = (seed.to_owned(), prefs_file.to_owned(), failures.clone());
    let (lang, theme, scale) = (variant.lang, variant.theme, variant.scale);
    steps.push(Box::new(move || {
        if let Err(e) = start(&seed, &prefs_file, lang, theme, scale) {
            f.borrow_mut().push(format!("start: {e}"));
        }
    }));
    steps.push(Box::new(|| {
        shell::dispatch(Msg::Command(Command::HideTimer));
        shell::dispatch(Msg::Command(Command::History));
    }));
    steps.push(history(history::Msg::Select(day("2026-03-02"))));
    steps.push(shot("history", "history-month"));
    steps.push(history(history::Msg::Select(day("2026-03-03"))));
    steps.push(shot("history", "history-warnings"));
    steps.push(history(history::Msg::Select(day("2026-03-13"))));
    steps.push(history(history::Msg::Add));
    steps.push(shot("entry", "history-entry"));
    steps.push(history(history::Msg::CloseForm));
    steps.push(history(history::Msg::Select(day("2026-03-12"))));
    steps.push(history(history::Msg::SetStatus(Some(
        TimeOffKind::Vacation,
    ))));
    steps.push(shot("history-question", "history-status"));
    steps.push(history(history::Msg::Answer(false)));
    steps.push(history(history::Msg::Report));
    steps.push(shot("reports", "history-report"));
    steps.push(Box::new(|| {
        if let Some(app) = shell::uninstall() {
            for (_, window) in app.visible_windows() {
                let _ = window.hide();
            }
        }
    }));
}

/// The app on a fresh copy of `seed`, with the seed's preferences, Berlin time and the
/// fixtures' clock, 2026-10-30 17:00.
fn start(
    seed: &Path,
    prefs_file: &Path,
    lang: Lang,
    theme: Theme,
    scale: f64,
) -> Result<(), Error> {
    let dir = scratch_dir();
    std::fs::create_dir_all(&dir)?;
    let db = dir.join(format!("{}-{theme:?}.db", lang.code()));
    std::fs::copy(seed, &db)?;
    let mut store = Store::open(&db)?;
    let mut prefs = prefs::load(prefs_file)?.prefs;
    prefs.theme = theme;
    prefs.font_scale = FontScale::try_from(scale)?;
    let zone = tt_store::LEGACY_ZONE;
    let clock = Clock::starting_at("2026-10-30T16:00:00Z".parse()?);
    let (timer, _) = store.start_timer(TimerRules::from_prefs(&prefs, zone), clock.now())?;
    let app = App::new(Setup {
        store,
        timer,
        startup_effects: Vec::new(),
        prefs,
        notices: Vec::new(),
        lang,
        zone,
        clock,
        tray: tt_app::tray::Tray::none(),
        first_run: None,
        paths: tt_os::DataPaths {
            data_dir: dir.join(format!("{}-{theme:?}", lang.code())),
            config_dir: dir.join(format!("{}-{theme:?}", lang.code())),
        },
    })?;
    shell::install(app);
    Ok(())
}

fn scratch_dir() -> PathBuf {
    std::env::temp_dir().join(format!("tt-history-shots-{}", std::process::id()))
}

fn snapshot(window: &slint::Window, path: &Path) -> Result<(), Error> {
    let buffer = window.take_snapshot()?;
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, buffer.width(), buffer.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()?
        .write_image_data(buffer.as_bytes())?;
    println!("{}", path.display());
    Ok(())
}
