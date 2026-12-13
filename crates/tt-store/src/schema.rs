//! The schema and its migrations, numbered by `PRAGMA user_version`.
//!
//! - 0: a database the Python app wrote (SQLAlchemy never sets `user_version`), or a new file.
//! - 1: the Python schema made complete. Missing tables exist, and a database from before the
//!   accounting feature has `tasks.accounting_id`.
//! - 2: the Rust schema. Instants are UTC text, tasks have a kind, ids use `AUTOINCREMENT`, and
//!   entries have a heartbeat. `tests/golden/DEVIATIONS.md` "Schema v2" lists the conversion.

use std::collections::HashSet;

use chrono::NaiveDateTime;
use chrono_tz::Tz;
use rusqlite::{Connection, TransactionBehavior, params};
use tt_core::model::{Interruption, TaskKind, local_to_utc, names_match};

use crate::sql::{Instant, Interrupt, Kind};
use crate::{Result, StoreError};

pub const SCHEMA_VERSION: i64 = 2;

/// The zone of the wall-clock times the Python app stored. It ran in Germany and saved
/// `datetime.now()` without an offset.
pub const LEGACY_ZONE: Tz = chrono_tz::Europe::Berlin;

/// The schema versions one [`crate::Store::open`] moved the database between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Migration {
    pub from: i64,
    pub to: i64,
}

pub(crate) const V2_SCHEMA: &str = "\
CREATE TABLE accounting (\
id INTEGER PRIMARY KEY AUTOINCREMENT, \
name TEXT NOT NULL, \
attributes TEXT NOT NULL, \
is_active INTEGER NOT NULL CHECK (is_active IN (0, 1)), \
created_utc TEXT NOT NULL);
CREATE TABLE tasks (\
id INTEGER PRIMARY KEY AUTOINCREMENT, \
name TEXT NOT NULL, \
description TEXT, \
kind TEXT NOT NULL CHECK (kind IN ('work', 'vacation', 'sickness', 'pause', 'time_off')), \
accounting_id INTEGER REFERENCES accounting (id), \
created_utc TEXT NOT NULL, \
archived_utc TEXT);
CREATE TABLE time_entries (\
id INTEGER PRIMARY KEY AUTOINCREMENT, \
task_id INTEGER NOT NULL REFERENCES tasks (id), \
start_utc TEXT NOT NULL, \
end_utc TEXT, \
duration_seconds INTEGER NOT NULL, \
interruption TEXT NOT NULL CHECK (interruption IN ('none', 'pending', 'handled')), \
notes TEXT, \
created_utc TEXT NOT NULL, \
heartbeat_utc TEXT);
CREATE INDEX time_entries_by_start ON time_entries (start_utc);";

/// The tables SQLAlchemy's `create_all` makes, for a new file or a legacy database.
const PYTHON_TABLES: &str = "\
CREATE TABLE IF NOT EXISTS accounting (id INTEGER NOT NULL, name VARCHAR(100) NOT NULL, \
attributes JSON NOT NULL, is_active BOOLEAN NOT NULL, created_at DATETIME NOT NULL, PRIMARY KEY (id));
CREATE TABLE IF NOT EXISTS tasks (id INTEGER NOT NULL, name VARCHAR(200) NOT NULL, \
description TEXT, is_active BOOLEAN NOT NULL, accounting_id INTEGER, created_at DATETIME NOT NULL, \
archived_at DATETIME, PRIMARY KEY (id), FOREIGN KEY(accounting_id) REFERENCES accounting (id));
CREATE TABLE IF NOT EXISTS time_entries (id INTEGER NOT NULL, task_id INTEGER NOT NULL, \
start_time DATETIME NOT NULL, end_time DATETIME, duration_seconds INTEGER NOT NULL, \
was_interrupted BOOLEAN NOT NULL, interruption_handled BOOLEAN NOT NULL, notes TEXT, \
created_at DATETIME NOT NULL, PRIMARY KEY (id), FOREIGN KEY(task_id) REFERENCES tasks (id));";

/// Brings the database to [`SCHEMA_VERSION`]. Each step reads what the database holds, so a
/// second run does nothing, and every step runs in one transaction, so a failure anywhere
/// leaves the old version.
pub(crate) fn migrate(conn: &mut Connection) -> Result<Migration> {
    let current = user_version(conn)?;
    if current == SCHEMA_VERSION {
        return Ok(Migration {
            from: current,
            to: current,
        });
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let from = user_version(&tx)?;
    if from > SCHEMA_VERSION {
        return Err(StoreError::TooNew { version: from });
    }
    if from < 1 {
        complete_python_schema(&tx)?;
    }
    if from < 2 {
        rebuild_as_v2(&tx)?;
    }
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(Migration {
        from,
        to: SCHEMA_VERSION,
    })
}

fn user_version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

/// Version 1: what the Python app's `init_db` does.
fn complete_python_schema(tx: &Connection) -> Result<()> {
    tx.execute_batch(PYTHON_TABLES)?;
    let has_accounting_id: bool = tx.query_row(
        "SELECT count(*) FROM pragma_table_info('tasks') WHERE name = 'accounting_id'",
        [],
        |row| row.get(0),
    )?;
    if !has_accounting_id {
        tx.execute_batch(
            "ALTER TABLE tasks ADD COLUMN accounting_id INTEGER REFERENCES accounting(id)",
        )?;
    }
    Ok(())
}

struct OldAccounting {
    id: i64,
    name: String,
    attributes: String,
    is_active: bool,
    created_at: String,
}

struct OldTask {
    id: i64,
    name: String,
    description: Option<String>,
    is_active: bool,
    accounting_id: Option<i64>,
    created_at: String,
    archived_at: Option<String>,
}

struct OldEntry {
    id: i64,
    task_id: i64,
    start_time: String,
    end_time: Option<String>,
    duration_seconds: i64,
    was_interrupted: bool,
    interruption_handled: bool,
    notes: Option<String>,
    created_at: String,
}

/// Version 2: reads every row of the version 1 tables, replaces the tables, and writes each
/// row back converted.
fn rebuild_as_v2(tx: &Connection) -> Result<()> {
    let accountings = tx
        .prepare("SELECT id, name, attributes, is_active, created_at FROM accounting ORDER BY id")?
        .query_map([], |row| {
            Ok(OldAccounting {
                id: row.get("id")?,
                name: row.get("name")?,
                attributes: row.get("attributes")?,
                is_active: row.get("is_active")?,
                created_at: row.get("created_at")?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let tasks = tx
        .prepare(
            "SELECT id, name, description, is_active, accounting_id, created_at, archived_at \
             FROM tasks ORDER BY id",
        )?
        .query_map([], |row| {
            Ok(OldTask {
                id: row.get("id")?,
                name: row.get("name")?,
                description: row.get("description")?,
                is_active: row.get("is_active")?,
                accounting_id: row.get("accounting_id")?,
                created_at: row.get("created_at")?,
                archived_at: row.get("archived_at")?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let entries = tx
        .prepare(
            "SELECT id, task_id, start_time, end_time, duration_seconds, was_interrupted, \
             interruption_handled, notes, created_at FROM time_entries ORDER BY id",
        )?
        .query_map([], |row| {
            Ok(OldEntry {
                id: row.get("id")?,
                task_id: row.get("task_id")?,
                start_time: row.get("start_time")?,
                end_time: row.get("end_time")?,
                duration_seconds: row.get("duration_seconds")?,
                was_interrupted: row.get("was_interrupted")?,
                interruption_handled: row.get("interruption_handled")?,
                notes: row.get("notes")?,
                created_at: row.get("created_at")?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    tx.execute_batch("DROP TABLE time_entries; DROP TABLE tasks; DROP TABLE accounting;")?;
    tx.execute_batch(V2_SCHEMA)?;

    let mut insert = tx.prepare(
        "INSERT INTO accounting (id, name, attributes, is_active, created_utc) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for a in &accountings {
        let created = utc("accounting", a.id, "created_at", &a.created_at)?;
        insert.execute(params![a.id, a.name, a.attributes, a.is_active, created])?;
    }
    // The Python app never enforced foreign keys. A link to a missing profile reads as no
    // profile, as the Python reports treat it.
    let profiles: HashSet<i64> = accountings.iter().map(|a| a.id).collect();
    let mut insert = tx.prepare(
        "INSERT INTO tasks (id, name, description, kind, accounting_id, created_utc, archived_utc) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for t in &tasks {
        let created = utc("tasks", t.id, "created_at", &t.created_at)?;
        // `is_active` decides, as every Python query does. `archived_at` is only its date.
        let archived = match (t.is_active, &t.archived_at) {
            (true, _) => None,
            (false, Some(at)) => Some(utc("tasks", t.id, "archived_at", at)?),
            (false, None) => Some(created),
        };
        let accounting_id = t.accounting_id.filter(|id| profiles.contains(id));
        insert.execute(params![
            t.id,
            t.name,
            t.description,
            Kind(legacy_kind(&t.name)),
            accounting_id,
            created,
            archived,
        ])?;
    }
    let mut insert = tx.prepare(
        "INSERT INTO time_entries (id, task_id, start_utc, end_utc, duration_seconds, \
         interruption, notes, created_utc, heartbeat_utc) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL)",
    )?;
    for e in &entries {
        let start = utc("time_entries", e.id, "start_time", &e.start_time)?;
        let end = match &e.end_time {
            Some(end) => Some(utc("time_entries", e.id, "end_time", end)?),
            None => None,
        };
        let created = utc("time_entries", e.id, "created_at", &e.created_at)?;
        let interruption = Interruption::from_flags(e.was_interrupted, e.interruption_handled);
        insert.execute(params![
            e.id,
            e.task_id,
            start,
            end,
            e.duration_seconds,
            Interrupt(interruption),
            e.notes,
            created,
        ])?;
    }
    Ok(())
}

/// The names the Python history window recognized, in any case (quirk 19).
pub(crate) fn legacy_kind(name: &str) -> TaskKind {
    [
        ("Vacation", TaskKind::Vacation),
        ("Sickness", TaskKind::Sickness),
        ("Pause", TaskKind::Pause),
    ]
    .into_iter()
    .find(|(known, _)| names_match(name, known))
    .map_or(TaskKind::Work, |(_, kind)| kind)
}

/// A Python wall-clock time (`2026-03-10 09:00:00.000000`) as a UTC instant.
fn utc(table: &'static str, id: i64, column: &'static str, text: &str) -> Result<Instant> {
    ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S%.f"]
        .into_iter()
        .find_map(|format| NaiveDateTime::parse_from_str(text, format).ok())
        .map(|local| Instant(local_to_utc(local, LEGACY_ZONE)))
        .ok_or_else(|| StoreError::BadValue {
            table,
            id,
            column,
            value: text.to_owned(),
        })
}
