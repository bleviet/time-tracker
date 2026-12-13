mod common;

use std::fs;

use chrono::{DateTime, Utc};
use common::{Scratch, snapshot};
use rusqlite::Connection;
use tt_core::model::{EntryId, Interruption, NewTask, NewTimeEntry, TaskId, TaskKind};
use tt_store::{Migration, SCHEMA_VERSION, Store, StoreError};

fn utc(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).unwrap().to_utc()
}

#[test]
fn python_databases_migrate_to_the_current_version() {
    let scratch = Scratch::new("migrate");
    for name in ["seed.sqlite", "legacy_v1.sqlite"] {
        let store = Store::open(scratch.input(name)).unwrap();
        assert_eq!(store.migration(), Migration { from: 0, to: 2 }, "{name}");
    }
    let new_file = scratch.path("new.sqlite");
    let store = Store::open(&new_file).unwrap();
    assert_eq!(store.migration(), Migration { from: 0, to: 2 });
    assert!(store.tasks().all().unwrap().is_empty());
    assert_eq!(SCHEMA_VERSION, 2);
}

#[test]
fn wall_clock_times_become_berlin_utc_instants() {
    let scratch = Scratch::new("instants");
    let store = Store::open(scratch.input("seed.sqlite")).unwrap();
    let entries = store.entries();
    // 2026-03-29 01:30 to 03:30 local spans the spring switch: one real hour.
    let spring = entries.get(EntryId(71)).unwrap().unwrap();
    assert_eq!(spring.start, utc("2026-03-29T00:30:00Z"));
    assert_eq!(spring.end, Some(utc("2026-03-29T01:30:00Z")));
    assert_eq!(
        spring.duration_seconds, 7200,
        "stored seconds stay as recorded"
    );
    // 02:45 on 2026-10-25 happens twice; the first occurrence is summer time.
    let fall = entries.get(EntryId(94)).unwrap().unwrap();
    assert_eq!(fall.start, utc("2026-10-24T23:30:00Z"));
    assert_eq!(fall.end, Some(utc("2026-10-25T00:45:00Z")));
    let running = entries.running().unwrap();
    assert_eq!(running.len(), 1);
    assert_eq!(running[0].start, utc("2026-10-30T12:00:00Z"));
    assert_eq!(running[0].heartbeat_at, None);
}

#[test]
fn kinds_archive_state_and_interruptions_carry_over() {
    let scratch = Scratch::new("carry");
    let store = Store::open(scratch.input("seed.sqlite")).unwrap();
    let kind = |id| store.tasks().get(TaskId(id)).unwrap().unwrap().kind;
    assert_eq!(kind(5), TaskKind::Pause);
    assert_eq!(kind(8), TaskKind::Vacation);
    assert_eq!(kind(9), TaskKind::Sickness);
    assert_eq!(
        kind(10),
        TaskKind::Work,
        "Bildungsurlaub waits for the user"
    );
    assert_eq!(kind(1), TaskKind::Work);
    let archived = store.tasks().get(TaskId(6)).unwrap().unwrap();
    assert_eq!(archived.archived_at, Some(utc("2026-03-20T17:00:00Z")));
    assert_eq!(store.tasks().active().unwrap().len(), 9);
    let pending = store.entries().pending_interruptions().unwrap();
    assert_eq!(pending.len(), 1);
    let handled = store
        .entries()
        .all()
        .unwrap()
        .into_iter()
        .filter(|e| e.interruption == Interruption::Handled)
        .count();
    assert_eq!(handled, 1);
    assert!(
        !store
            .accountings()
            .get(tt_core::model::AccountingId(4))
            .unwrap()
            .unwrap()
            .is_active
    );
}

#[test]
fn opening_a_migrated_database_changes_nothing() {
    let scratch = Scratch::new("twice");
    let path = scratch.input("legacy_v1.sqlite");
    drop(Store::open(&path).unwrap());
    let bytes = fs::read(&path).unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(store.migration(), Migration { from: 2, to: 2 });
    drop(store);
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn failure_midway_leaves_the_old_version() {
    let scratch = Scratch::new("failure");
    let path = scratch.input("legacy_v1.sqlite");
    // The last row converted is the last entry's created_at. A bad value there fails the
    // migration after it dropped and rebuilt every table.
    Connection::open(&path)
        .unwrap()
        .execute(
            "UPDATE time_entries SET created_at = 'soon' WHERE id = 2",
            [],
        )
        .unwrap();
    let before = snapshot(&path);
    let error = Store::open(&path).err().expect("the migration fails");
    assert!(
        matches!(
            error,
            StoreError::BadValue {
                table: "time_entries",
                id: 2,
                column: "created_at",
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(snapshot(&path), before);
    assert!(before.starts_with("user_version 0\n"));
    assert!(!before.contains("table accounting"), "v1 added no table");

    Connection::open(&path)
        .unwrap()
        .execute(
            "UPDATE time_entries SET created_at = '2026-01-08 13:00:00.000000' WHERE id = 2",
            [],
        )
        .unwrap();
    assert_eq!(Store::open(&path).unwrap().migration().from, 0);
}

#[test]
fn newer_schema_is_refused_and_left_alone() {
    let scratch = Scratch::new("too-new");
    let path = scratch.input("seed.sqlite");
    drop(Store::open(&path).unwrap());
    Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", 3)
        .unwrap();
    let bytes = fs::read(&path).unwrap();
    assert!(matches!(
        Store::open(&path),
        Err(StoreError::TooNew { version: 3 })
    ));
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn new_and_migrated_databases_share_one_schema() {
    let scratch = Scratch::new("one-schema");
    let master = |path: &std::path::Path| -> Vec<(String, String)> {
        Connection::open(path)
            .unwrap()
            .prepare("SELECT name, sql FROM sqlite_master ORDER BY type, name")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let fresh = scratch.path("fresh.sqlite");
    drop(Store::open(&fresh).unwrap());
    let seed = scratch.input("seed.sqlite");
    drop(Store::open(&seed).unwrap());
    let legacy = scratch.input("legacy_v1.sqlite");
    drop(Store::open(&legacy).unwrap());
    assert_eq!(master(&seed), master(&fresh));
    assert_eq!(master(&legacy), master(&fresh));
}

#[test]
fn ids_are_not_reused_after_a_delete() {
    // Quirk 25: the Python schema handed the highest id out again.
    let scratch = Scratch::new("ids");
    let store = Store::open(scratch.input("seed.sqlite")).unwrap();
    let last = store
        .entries()
        .all()
        .unwrap()
        .into_iter()
        .map(|e| e.id)
        .max()
        .unwrap();
    assert!(store.entries().delete(last).unwrap());
    let created = store
        .entries()
        .create(&NewTimeEntry {
            task_id: TaskId(1),
            start: utc("2026-11-02T08:00:00Z"),
            end: Some(utc("2026-11-02T09:00:00Z")),
            duration_seconds: 3600,
            interruption: Interruption::Uninterrupted,
            notes: None,
            created_at: utc("2026-11-02T09:00:00Z"),
            heartbeat_at: None,
        })
        .unwrap();
    assert_eq!(created.id, EntryId(last.0 + 1));

    let task = store
        .tasks()
        .create(&NewTask::new("Next", utc("2026-11-02T09:00:00Z")))
        .unwrap();
    assert_eq!(task.id, TaskId(11));
}
