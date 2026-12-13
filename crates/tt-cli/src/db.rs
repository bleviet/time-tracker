//! `tt-cli db info <database>`: opens the database, migrating it in place, then prints row
//! counts read through the repositories and the open times. Run it on a copy.

use std::fmt::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use tt_core::i18n::Lang;
use tt_core::model::TaskKind;
use tt_store::{Store, prefs};

pub const USAGE: &str = "tt-cli db info <database>   (migrates the file in place: pass a copy)";

pub fn run(args: &[String]) -> Result<String, String> {
    match args {
        [command, path] if command == "info" => info(Path::new(path)).map_err(|e| e.to_string()),
        _ => Err(format!("usage: {USAGE}")),
    }
}

fn info(path: &Path) -> Result<String, Box<dyn std::error::Error>> {
    let started = Instant::now();
    let store = Store::open(path)?;
    let open_time = started.elapsed();
    let migration = store.migration();
    drop(store);
    let started = Instant::now();
    let store = Store::open(path)?;
    let reopen_time = started.elapsed();

    let accountings = store.accountings().all()?;
    let tasks = store.tasks().all()?;
    let entries = store.entries().all()?;
    let count = |n: usize, what: &str| format!("{n} {what}");

    let mut out = String::new();
    writeln!(out, "database\t{}", path.display())?;
    writeln!(out, "schema\t{} -> {}", migration.from, migration.to)?;
    writeln!(out, "open_ms\t{}", millis(open_time))?;
    writeln!(out, "reopen_ms\t{}", millis(reopen_time))?;
    let deleted = accountings.iter().filter(|a| !a.is_active).count();
    writeln!(
        out,
        "accounting\t{}, {}",
        accountings.len(),
        count(deleted, "deleted")
    )?;
    let archived = tasks.iter().filter(|t| t.is_archived()).count();
    writeln!(
        out,
        "tasks\t{}, {}",
        tasks.len(),
        count(archived, "archived")
    )?;
    let kinds: Vec<String> = TaskKind::ALL
        .iter()
        .map(|kind| {
            let n = tasks.iter().filter(|t| t.kind == *kind).count();
            format!("{} {n}", kind.code())
        })
        .collect();
    writeln!(out, "kinds\t{}", kinds.join(", "))?;
    let to_confirm = tasks
        .iter()
        .filter(|t| t.kind == TaskKind::Work && TaskKind::suggested_by_name(&t.name).is_some())
        .count();
    writeln!(out, "kind_to_confirm\t{to_confirm}")?;
    let running = entries.iter().filter(|e| e.is_running()).count();
    writeln!(
        out,
        "time_entries\t{}, {}",
        entries.len(),
        count(running, "running")
    )?;

    let prefs_path = path.with_file_name(tt_os::PREFERENCES_FILE);
    if prefs_path.is_file() {
        let loaded = prefs::load(&prefs_path)?;
        writeln!(
            out,
            "preferences\t{}, {}",
            prefs_path.display(),
            count(loaded.notices.len(), "notices")
        )?;
        for notice in &loaded.notices {
            writeln!(out, "\t{}", notice.text(Lang::En))?;
        }
    }
    Ok(out)
}

fn millis(time: Duration) -> String {
    format!("{:.2}", time.as_secs_f64() * 1000.0)
}
