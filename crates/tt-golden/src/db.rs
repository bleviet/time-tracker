//! `db/`: the Python databases after `Store::open` migrated them (schema v2 in
//! `tests/golden/DEVIATIONS.md`).

use std::path::Path;

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use tt_core::model::Task;
use tt_store::Store;

use crate::Check;
use crate::scratch::Scratch;
use crate::sqlite;

pub fn check(check: &mut Check) {
    let scratch = Scratch::new("db");
    let seed = scratch.copy(&check.golden().input("seed.sqlite"));
    let legacy = scratch.copy(&check.golden().input("legacy_v1.sqlite"));
    drop(Store::open(&seed).expect("seed.sqlite opens"));
    drop(Store::open(&legacy).expect("legacy_v1.sqlite opens"));
    // The Python fixture ran init_db twice: a second start must change nothing.
    let tasks = Store::open(&legacy)
        .and_then(|store| store.tasks().all())
        .expect("legacy_v1.sqlite opens again");

    check.value(
        "db/schema.json",
        &json!({"seed_sqlite": master(&seed), "legacy_v1_after_init_db": master(&legacy)}),
    );
    check.value(
        "db/legacy_v1_after_init_db.json",
        &json!({
            "tables": tables(&legacy),
            "tasks_via_repository": tasks.iter().map(task).collect::<Vec<_>>(),
        }),
    );
    check.value(
        "db/seed_after_migration.json",
        &json!({"tables": tables(&seed)}),
    );
}

fn read_only(path: &Path) -> Connection {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap_or_else(|e| panic!("open {}: {e}", path.display()))
}

/// `sqlite_master` in the generator's order, as `generate.py` `schema()` reads it.
fn master(path: &Path) -> Value {
    let conn = read_only(path);
    let mut stmt = conn
        .prepare("SELECT type, name, sql FROM sqlite_master ORDER BY type, name")
        .unwrap();
    let rows = stmt
        .query_map([], |row| {
            Ok(json!({
                "type": row.get::<_, String>(0)?,
                "name": row.get::<_, String>(1)?,
                "sql": row.get::<_, Option<String>>(2)?,
            }))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    Value::Array(rows)
}

fn tables(path: &Path) -> Value {
    sqlite::tables(&read_only(path)).unwrap()
}

fn instant(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Micros, true)
}

fn task(task: &Task) -> Value {
    json!({
        "id": task.id.0,
        "name": task.name,
        "is_active": !task.is_archived(),
        "accounting_id": task.accounting_id.map(|id| id.0),
        "archived_at": task.archived_at.map(instant),
        "created_at": instant(task.created_at),
        "kind": task.kind.code(),
    })
}
