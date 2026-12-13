//! `tt-cli day <date|month> --db <database>`: what the history window shows for a day, or for
//! every day of a month. Opens the database, migrating it in place: pass a copy.

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use chrono::{Datelike, NaiveDate, NaiveDateTime};
use tt_core::history::{
    DayView, HistoryContext, day_views, duration_text, fetch_range, month_range, overtime_text,
};
use tt_core::i18n::{Lang, tr};
use tt_core::model::{Preferences, local_to_utc};
use tt_core::regulations::WorkRules;
use tt_store::{LEGACY_ZONE, Store, prefs};

pub const USAGE: &str = "tt-cli day <YYYY-MM-DD|YYYY-MM> --db <database> [--prefs <user_prefs.json>] \
                         [--now <YYYY-MM-DDTHH:MM:SS>] [--lang en|de] [--time]\n    \
                         (migrates the database in place: pass a copy; --prefs defaults to the \
                         user_prefs.json beside it, --now to the clock, --time prints timings to stderr)";

struct Args {
    first: NaiveDate,
    last: NaiveDate,
    db: PathBuf,
    prefs: Option<PathBuf>,
    now: Option<NaiveDateTime>,
    lang: Lang,
    time: bool,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let usage = || format!("usage: {USAGE}");
    let (period, mut rest) = args.split_first().ok_or_else(usage)?;
    let (first, last) = if let Ok(day) = period.parse::<NaiveDate>() {
        (day, day)
    } else {
        let month = NaiveDate::parse_from_str(&format!("{period}-01"), "%Y-%m-%d")
            .map_err(|_| format!("{period} is neither YYYY-MM-DD nor YYYY-MM\n{}", usage()))?;
        month_range(month.year(), month.month()).ok_or_else(usage)?
    };
    let mut parsed = Args {
        first,
        last,
        db: PathBuf::new(),
        prefs: None,
        now: None,
        lang: Lang::En,
        time: false,
    };
    while let Some((flag, tail)) = rest.split_first() {
        let mut value = || -> Result<&String, String> {
            let (value, tail) = tail.split_first().ok_or_else(usage)?;
            rest = tail;
            Ok(value)
        };
        match flag.as_str() {
            "--db" => parsed.db = PathBuf::from(value()?),
            "--prefs" => parsed.prefs = Some(PathBuf::from(value()?)),
            "--now" => {
                let text = value()?;
                parsed.now = Some(
                    NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S")
                        .map_err(|e| format!("--now {text}: {e}"))?,
                );
            }
            "--lang" => parsed.lang = Lang::from_code(value()?),
            "--time" => {
                parsed.time = true;
                rest = tail;
            }
            _ => return Err(usage()),
        }
    }
    if parsed.db.as_os_str().is_empty() {
        return Err(usage());
    }
    Ok(parsed)
}

pub fn run(args: &[String]) -> Result<String, String> {
    let args = parse(args)?;
    show(&args).map_err(|e| e.to_string())
}

fn show(args: &Args) -> Result<String, Box<dyn std::error::Error>> {
    let started = Instant::now();
    let store = Store::open(&args.db)?;
    let opened = started.elapsed();
    let prefs = load_prefs(&args.db, args.prefs.as_deref())?;
    let ctx = HistoryContext {
        zone: LEGACY_ZONE,
        now: args.now.map_or_else(
            || SystemTime::now().into(),
            |local| local_to_utc(local, LEGACY_ZONE),
        ),
        rules: WorkRules::from_prefs(&prefs),
        lang: args.lang,
    };

    let started = Instant::now();
    let (from, to) = fetch_range(args.first, args.last, ctx.zone);
    let entries = store.entries().overlapping(from, to)?;
    let tasks = store.tasks().all()?;
    let fetched = started.elapsed();
    let views = day_views(args.first, args.last, &entries, &tasks, &ctx);
    let built = started.elapsed();

    let mut out = String::new();
    for (i, view) in views.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        write_day(&mut out, view, ctx.lang)?;
    }
    if args.time {
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
        eprintln!(
            "days {}\tentries {}\topen_ms {:.3}\tquery_ms {:.3}\tviews_ms {:.3}\tquery_and_views_ms {:.3}",
            views.len(),
            entries.len(),
            ms(opened),
            ms(fetched),
            ms(built - fetched),
            ms(built),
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

/// The window's parts in reading order: date, status, entry table, summary, warnings.
fn write_day(out: &mut String, view: &DayView, lang: Lang) -> std::fmt::Result {
    let weekday = format!(
        "weekday.short.{}",
        view.date.format("%a").to_string().to_lowercase()
    );
    let status = match &view.holiday {
        Some(name) => format!("{} ({name})", view.status.name(lang)),
        None => view.status.name(lang).to_owned(),
    };
    writeln!(out, "{} {}\t{status}", view.date, tr(lang, &weekday))?;
    let header = [
        "history.task",
        "history.start",
        "history.end",
        "history.duration",
        "history.notes",
    ];
    writeln!(out, "{}", header.map(|key| tr(lang, key)).join("\t"))?;
    for row in &view.rows {
        let end = row.end.map_or_else(
            || tr(lang, "history.active").to_owned(),
            |t| t.format("%H:%M").to_string(),
        );
        writeln!(
            out,
            "{}\t{}\t{end}\t{}\t{}",
            row.task,
            row.start.format("%H:%M"),
            duration_text(row.seconds),
            row.notes
        )?;
    }
    writeln!(out, "{}", tr(lang, "history.daily_summary"))?;
    for total in &view.summary {
        writeln!(out, "{}\t{}", total.task, duration_text(total.seconds))?;
    }
    let limit = if view.limit_exceeded() { "\t⚠" } else { "" };
    writeln!(
        out,
        "{}\t{}{limit}",
        tr(lang, "history.total"),
        duration_text(view.total())
    )?;
    if let Some(over) = view.overtime() {
        writeln!(
            out,
            "{}\t{}",
            tr(lang, "history.overtime"),
            overtime_text(over)
        )?;
    }
    if !view.check.violations.is_empty() {
        writeln!(out, "{}", tr(lang, "regulations.title"))?;
        for violation in &view.check.violations {
            writeln!(out, "{}", violation.text(lang))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Result<Args, String> {
        parse(
            &text
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn a_month_covers_its_days_and_a_date_one_day() {
        let month = args("2026-02 --db x.sqlite").unwrap();
        assert_eq!(
            (month.first.to_string(), month.last.to_string()),
            ("2026-02-01".into(), "2026-02-28".into())
        );
        let day =
            args("2026-03-03 --db x.sqlite --lang de --time --now 2026-10-30T17:00:00").unwrap();
        assert_eq!(
            (day.first, day.last),
            (day.first, NaiveDate::from_ymd_opt(2026, 3, 3).unwrap())
        );
        assert_eq!(day.lang, Lang::De);
        assert!(day.time);
        assert!(day.now.is_some());
    }

    #[test]
    fn bad_periods_and_a_missing_database_are_refused() {
        for bad in [
            "2026-13 --db x",
            "2026-02-30 --db x",
            "2026-03-03",
            "2026-03-03 --db",
            "2026-03-03 --db x --what",
        ] {
            assert!(args(bad).is_err(), "{bad}");
        }
    }
}
