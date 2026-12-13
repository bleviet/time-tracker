//! `backup/`: the v2 backup of the seed database, restores of the Python v1 file and of that
//! v2 file into the seed, and the scheduled backups (`tests/golden/DEVIATIONS.md` quirk 24).

use std::fs;
use std::path::Path;

use chrono::{DateTime, NaiveDateTime, TimeZone};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use tt_core::model::Preferences;
use tt_store::backup::{self, Backup};
use tt_store::{LEGACY_ZONE, Store, prefs};

use crate::Check;
use crate::scratch::Scratch;
use crate::sqlite;

/// `scenario.json` `now`, the frozen local time of the Python fixtures.
const NOW: &str = "2026-10-30T17:00:00";
const PYTHON_FILE: &str = "backup/timetracker_backup_2026-10-30_170000.json";
const LOCAL: &str = "%Y-%m-%dT%H:%M:%S";

fn local(text: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, LOCAL).unwrap_or_else(|e| panic!("{text}: {e}"))
}

pub fn check(check: &mut Check) {
    let at = |text: &str| LEGACY_ZONE.from_local_datetime(&local(text)).unwrap();
    let golden = check.golden();
    let scratch = Scratch::new("backup");
    let open_seed = |dir: &str| {
        let path = scratch.path(&format!("{dir}/seed.sqlite"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(golden.input("seed.sqlite"), &path).unwrap();
        Store::open(&path).expect("seed.sqlite opens")
    };
    let mut seed = open_seed("seed");
    let seed_prefs = prefs::load(&golden.input("user_prefs.json"), None)
        .expect("user_prefs.json loads")
        .prefs;

    let v2_file = backup::create_backup(&seed, &seed_prefs, &scratch.path("files"), at(NOW))
        .expect("the backup is written");
    let v2_name = v2_file.file_name().unwrap().to_string_lossy();
    let bytes = fs::read(&v2_file).expect("the backup file reads");
    check.output(&format!("backup/{v2_name}"), &bytes);

    let python_file = golden
        .python_fixture(PYTHON_FILE)
        .expect("the Python backup fixture exists")
        .path;
    let restores = json!({
        "python_v1_file": restore(&mut open_seed("v1"), &python_file, at(NOW)),
        "rust_v2_file": restore(&mut seed, &v2_file, at(NOW)),
    });
    check.value("backup/restore_into_seed.json", &restores);

    let expected = golden
        .fixture("backup/schedule.json")
        .map_or(Value::Null, |f| f.json());
    let decisions: Vec<Value> = expected["should_backup"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|case| {
            let fields = case["prefs"].as_object().cloned().unwrap_or_default();
            let (prefs, _) = Preferences::from_fields(&fields);
            let now = local(case["now"].as_str().unwrap_or_default());
            json!({
                "now": case["now"],
                "prefs": case["prefs"],
                "should_backup": backup::should_backup(&prefs, now),
            })
        })
        .collect();

    // As generate.py: every 2 days at 09:00, keep 3, checked daily at 09:30 for ten days, on
    // the seed after the v2 restore.
    let rotation = scratch.path("rotation");
    let mut prefs = Preferences {
        backup_enabled: true,
        backup_frequency_days: 2,
        backup_retention_count: 3,
        ..Preferences::default()
    };
    let runs: Vec<Value> = (1..=10)
        .map(|day| {
            let now = format!("2026-03-{day:02}T09:30:00");
            let created = backup::run_scheduled(&seed, &mut prefs, &rotation, at(&now))
                .expect("the scheduled backup runs");
            json!({
                "now": now,
                "created": created.map(|path| file_name(&path)),
                "last_backup_date": prefs.last_backup_date.map(|d| d.to_string()),
            })
        })
        .collect();
    let kept: Vec<Value> = backup::list_backups(&rotation)
        .expect("the rotation folder lists")
        .into_iter()
        .map(|b| {
            json!({
                "date": b.taken_at.format(LOCAL).to_string(),
                "filename": b.file_name,
                "size_bytes": b.size_bytes,
            })
        })
        .collect();
    check.value(
        "backup/schedule.json",
        &json!({"should_backup": decisions, "scheduled_runs": runs, "kept_after_runs": kept}),
    );
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .expect("a file")
        .to_string_lossy()
        .into_owned()
}

/// Restores `file` into `store`, saves its preferences beside the database as the app does,
/// and records what `restore_into_seed.json` holds.
fn restore(store: &mut Store, file: &Path, now: DateTime<impl TimeZone>) -> Value {
    let backup = Backup::read(file).expect("the backup file reads");
    let restored = store.restore(&backup, now).expect("the restore succeeds");
    let safety_copy = restored.safety_copy.as_deref().expect("a file database");
    let prefs_path = safety_copy.with_file_name("user_prefs.json");
    if let Some(prefs) = &backup.preferences {
        prefs::save(&prefs_path, prefs).expect("preferences save");
    }
    let user_prefs: Value = fs::read(&prefs_path)
        .map(|bytes| serde_json::from_slice(&bytes).expect("user_prefs.json is JSON"))
        .unwrap_or(Value::Null);
    let db = safety_copy.with_file_name("seed.sqlite");
    let conn = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    json!({
        "backup_file": file_name(file),
        "returned_counts": {
            "accounting": restored.accountings,
            "tasks": restored.tasks,
            "time_entries": restored.entries,
        },
        "safety_copy": file_name(safety_copy),
        "tables": sqlite::tables(&conn).unwrap(),
        "user_prefs_json": user_prefs,
    })
}
