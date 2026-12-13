//! `tt-cli timer run <scenarios.json> --scenario <name> [--db <database>]`: replays one timer
//! scenario through `tt_core::timer` and `tt_store`, as the golden harness does.
//!
//! Without `--db` the scenario runs on a new database with its own tasks and entries, and
//! the command prints the result as `tests/golden/expected/timer/<name>.json` holds it.
//! With `--db` the events run on that database (migrated in place: pass a copy), and the
//! command prints only counts and the kinds of what the timer showed, never names or notes.

use std::path::{Path, PathBuf};

use serde_json::Value;
use tt_golden::timer::{Seed, run_scenario};

pub const USAGE: &str = "tt-cli timer run <scenarios.json> --scenario <name> [--db <database>]";

pub fn run(args: &[String]) -> Result<String, String> {
    let usage = || format!("usage: {USAGE}");
    let (file, name, db) = match args {
        [run, file, flag, name] if run == "run" && flag == "--scenario" => (file, name, None),
        [run, file, flag, name, db_flag, db]
            if run == "run" && flag == "--scenario" && db_flag == "--db" =>
        {
            (file, name, Some(Path::new(db)))
        }
        _ => return Err(usage()),
    };
    let bytes = std::fs::read(file).map_err(|e| format!("read {file}: {e}"))?;
    let spec: Value = serde_json::from_slice(&bytes).map_err(|e| format!("parse {file}: {e}"))?;
    let scenario = spec["scenarios"]
        .as_array()
        .and_then(|all| all.iter().find(|s| s["name"] == name.as_str()))
        .ok_or_else(|| format!("{file} has no scenario {name}"))?;
    match db {
        None => {
            let dir = Scratch::new();
            let result = run_scenario(
                &spec,
                scenario,
                &dir.0.join("timetracker.db"),
                Seed::Scenario,
            );
            Ok(fixture_text(&result))
        }
        Some(db) => Ok(summary(&spec, scenario, db)),
    }
}

/// Sorted keys, one-space indent, and a final newline, as the fixtures are written.
fn fixture_text(value: &Value) -> String {
    let mut out = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, formatter);
    serde::Serialize::serialize(value, &mut serializer).expect("JSON serializes");
    String::from_utf8(out).expect("JSON is UTF-8") + "\n"
}

fn summary(spec: &Value, scenario: &Value, db: &Path) -> String {
    let counts = |db: &Path| -> (usize, usize, usize) {
        let store = tt_store::Store::open(db).expect("the database opens");
        let entries = store.entries().all().expect("entries");
        let running = entries.iter().filter(|e| e.is_running()).count();
        (
            store.tasks().all().expect("tasks").len(),
            entries.len(),
            running,
        )
    };
    let before = counts(db);
    let result = run_scenario(spec, scenario, db, Seed::Keep);
    let after = counts(db);
    let mut out = String::new();
    for item in result["log"].as_array().into_iter().flatten() {
        let kinds: Vec<&str> = item["observed"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|o| o["kind"].as_str())
            .collect();
        let tick = if item.get("last_tick").is_some() {
            " (ticked)"
        } else {
            ""
        };
        out += &format!(
            "{}\t{}{tick}\t{}\n",
            item["at"].as_str().unwrap_or_default(),
            item["event"]["type"].as_str().unwrap_or_default(),
            kinds.join(", ")
        );
    }
    out += &format!("tasks\t{} -> {}\n", before.0, after.0);
    out += &format!("entries\t{} -> {}\n", before.1, after.1);
    out += &format!("running\t{} -> {}\n", before.2, after.2);
    out
}

/// A new folder for the scenario database, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        let dir = std::env::temp_dir().join(format!("tt-cli-timer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temp folder");
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
