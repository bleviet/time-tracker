//! `tt-cli report <matrix|detailed|excel> --db <database> --month <YYYY-MM>`: write a monthly
//! report. Opens the database, migrating it in place: pass a copy.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use chrono::NaiveDateTime;
use tt_core::i18n::Lang;
use tt_core::model::{Preferences, local_to_utc};
use tt_core::reports::{ReportConfig, ReportData, ReportInput, ReportKind, YearMonth};
use tt_store::{LEGACY_ZONE, ReportRows, Store, prefs, read_report_config};

pub const USAGE: &str = "tt-cli report <matrix|detailed|excel> --db <database> --month <YYYY-MM> \
                         [--lang en|de] [--out <file>] [--prefs <user_prefs.json>] \
                         [--config <report.yaml>] [--now <YYYY-MM-DDTHH:MM:SS>] [--time]\n    \
                         (migrates the database in place: pass a copy; CSV goes to stdout without \
                         --out, Excel needs --out; --lang defaults to the preferences, --prefs to \
                         the user_prefs.json beside the database, --config adds time off and \
                         excluded tasks, --time prints timings to stderr)";

struct Args {
    kind: ReportKind,
    db: PathBuf,
    month: Option<YearMonth>,
    lang: Option<Lang>,
    out: Option<PathBuf>,
    prefs: Option<PathBuf>,
    config: Option<PathBuf>,
    now: Option<NaiveDateTime>,
    time: bool,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let usage = || format!("usage: {USAGE}");
    let (kind, mut rest) = args.split_first().ok_or_else(usage)?;
    let mut parsed = Args {
        kind: ReportKind::from_code(kind).ok_or_else(usage)?,
        db: PathBuf::new(),
        month: None,
        lang: None,
        out: None,
        prefs: None,
        config: None,
        now: None,
        time: false,
    };
    while let Some((flag, tail)) = rest.split_first() {
        if flag == "--time" {
            parsed.time = true;
            rest = tail;
            continue;
        }
        let (value, tail) = tail.split_first().ok_or_else(usage)?;
        rest = tail;
        match flag.as_str() {
            "--db" => parsed.db = PathBuf::from(value),
            "--month" => parsed.month = Some(value.parse().map_err(|e| format!("--month: {e}"))?),
            "--lang" => {
                parsed.lang = Some(match value.as_str() {
                    "en" => Lang::En,
                    "de" => Lang::De,
                    _ => return Err(format!("--lang {value}: write en or de")),
                });
            }
            "--out" => parsed.out = Some(PathBuf::from(value)),
            "--prefs" => parsed.prefs = Some(PathBuf::from(value)),
            "--config" => parsed.config = Some(PathBuf::from(value)),
            "--now" => {
                parsed.now = Some(
                    NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S")
                        .map_err(|e| format!("--now {value}: {e}"))?,
                );
            }
            _ => return Err(usage()),
        }
    }
    if parsed.db.as_os_str().is_empty() {
        return Err(usage());
    }
    if parsed.kind == ReportKind::Excel && parsed.out.is_none() {
        return Err(format!(
            "an Excel report needs --out <file.xlsx>\n{}",
            usage()
        ));
    }
    Ok(parsed)
}

pub fn run(args: &[String]) -> Result<String, String> {
    let args = parse(args)?;
    write(&args).map_err(|e| e.to_string())
}

fn write(args: &Args) -> Result<String, Box<dyn std::error::Error>> {
    let started = Instant::now();
    let config = match &args.config {
        Some(path) => read_report_config(path)?,
        None => ReportConfig::default(),
    };
    let month = args
        .month
        .or(config.period)
        .ok_or("--month <YYYY-MM> is missing")?;
    let store = Store::open(&args.db)?;
    let prefs = load_prefs(&args.db, args.prefs.as_deref())?;
    let opened = started.elapsed();

    let ReportRows {
        tasks,
        entries,
        accountings,
    } = store.report_rows(month, LEGACY_ZONE)?;
    let queried = started.elapsed();
    let options = config.options(&tasks);
    let data = ReportData::build(&ReportInput {
        period: month,
        tasks: &tasks,
        entries: &entries,
        accountings: &accountings,
        prefs: &prefs,
        options: &options,
        zone: LEGACY_ZONE,
        now: args.now.map_or_else(
            || SystemTime::now().into(),
            |local| local_to_utc(local, LEGACY_ZONE),
        ),
        lang: args.lang.or(prefs.language.lang()).unwrap_or(Lang::En),
    });
    let built = started.elapsed();
    let bytes = args.kind.write(&data)?;
    let written = started.elapsed();

    let out = match &args.out {
        Some(path) => {
            std::fs::File::create(path)?.write_all(&bytes)?;
            format!("{}\t{}\n", args.kind.code(), path.display())
        }
        None => String::from_utf8(bytes)?,
    };
    if args.time {
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
        eprintln!(
            "entries {}\topen_ms {:.3}\tquery_ms {:.3}\tbuild_ms {:.3}\twrite_ms {:.3}\ttotal_ms {:.3}",
            entries.len(),
            ms(opened),
            ms(queried - opened),
            ms(built - queried),
            ms(written - built),
            ms(written),
        );
    }
    Ok(out)
}

/// `--prefs`, else the `user_prefs.json` beside the database, else the defaults.
fn load_prefs(db: &Path, explicit: Option<&Path>) -> std::io::Result<Preferences> {
    let path = explicit.map_or_else(
        || db.with_file_name(tt_os::PREFERENCES_FILE),
        Path::to_path_buf,
    );
    if explicit.is_none() && !path.is_file() {
        return Ok(Preferences::default());
    }
    let loaded = prefs::load(&path)?;
    for notice in &loaded.notices {
        eprintln!("{}", notice.text(Lang::En));
    }
    Ok(loaded.prefs)
}
