use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use tt_core::model::{
    AccountingId, EntryId, Interruption, NewAccounting, NewTask, NewTimeEntry, TaskId, TaskKind,
};
use tt_store::{Store, StoreError};

fn utc(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).unwrap().to_utc()
}

fn entry(task: TaskId, start: &str, end: Option<&str>) -> NewTimeEntry {
    let start = utc(start);
    let end = end.map(utc);
    NewTimeEntry {
        task_id: task,
        start,
        end,
        duration_seconds: end.map_or(0, |end| (end - start).num_seconds()),
        interruption: Interruption::Uninterrupted,
        notes: None,
        created_at: start,
        heartbeat_at: None,
    }
}

fn store_with_task() -> (Store, TaskId) {
    let store = Store::open_in_memory().unwrap();
    let task = store
        .tasks()
        .create(&NewTask::new("Work", utc("2026-03-01T08:00:00Z")))
        .unwrap();
    (store, task.id)
}

#[test]
fn tasks_read_back_what_was_written() {
    let store = Store::open_in_memory().unwrap();
    for kind in TaskKind::ALL {
        let created = store
            .tasks()
            .create(&NewTask {
                name: format!("{kind:?}"),
                description: Some("Beschreibung äöü".to_owned()),
                kind,
                accounting_id: None,
                created_at: utc("2026-03-01T08:00:00.123456Z"),
            })
            .unwrap();
        assert_eq!(
            store.tasks().get(created.id).unwrap(),
            Some(created.clone())
        );
        assert_eq!(created.kind, kind);
        assert_eq!(created.created_at, utc("2026-03-01T08:00:00.123456Z"));
    }
    let mut task = store.tasks().all().unwrap().remove(0);
    task.name = "Renamed".to_owned();
    task.kind = TaskKind::TimeOff;
    store.tasks().update(&task).unwrap();
    assert_eq!(store.tasks().get(task.id).unwrap(), Some(task));
    assert_eq!(store.tasks().get(TaskId(99)).unwrap(), None);
}

#[test]
fn archive_keeps_the_first_date_and_unarchive_restores() {
    let (store, id) = store_with_task();
    store
        .tasks()
        .archive(id, utc("2026-03-02T10:00:00Z"))
        .unwrap();
    store
        .tasks()
        .archive(id, utc("2026-03-05T10:00:00Z"))
        .unwrap();
    let task = store.tasks().get(id).unwrap().unwrap();
    assert_eq!(task.archived_at, Some(utc("2026-03-02T10:00:00Z")));
    assert!(store.tasks().active().unwrap().is_empty());
    assert_eq!(store.tasks().all().unwrap().len(), 1);
    store.tasks().unarchive(id).unwrap();
    assert!(!store.tasks().get(id).unwrap().unwrap().is_archived());
    assert!(matches!(
        store
            .tasks()
            .archive(TaskId(99), utc("2026-03-02T10:00:00Z")),
        Err(StoreError::NotFound {
            table: "tasks",
            id: 99
        })
    ));
}

#[test]
fn name_lookup_folds_unicode_case_and_prefers_active_tasks() {
    // Quirk 22: SQL lower() missed the archived "Übergabe" when the user typed "übergabe".
    let store = Store::open_in_memory().unwrap();
    let at = utc("2026-03-01T08:00:00Z");
    let archived = store.tasks().create(&NewTask::new("Übergabe", at)).unwrap();
    store.tasks().archive(archived.id, at).unwrap();
    let found = store.tasks().find_by_name("übergabe").unwrap().unwrap();
    assert_eq!(found.id, archived.id);
    assert!(found.is_archived());

    let active = store.tasks().create(&NewTask::new("ÜBERGABE", at)).unwrap();
    assert_eq!(
        store
            .tasks()
            .find_by_name("Übergabe")
            .unwrap()
            .map(|t| t.id),
        Some(active.id)
    );
    assert_eq!(store.tasks().find_by_name("Uebergabe").unwrap(), None);
}

#[test]
fn entries_read_back_what_was_written() {
    let (store, task) = store_with_task();
    let mut new = entry(task, "2026-03-02T08:00:00.5Z", Some("2026-03-02T12:00:00Z"));
    new.notes = Some("Größe \"quoted\", comma".to_owned());
    new.interruption = Interruption::Pending;
    new.heartbeat_at = Some(utc("2026-03-02T11:59:50Z"));
    let created = store.entries().create(&new).unwrap();
    assert_eq!(created.start, new.start);
    assert_eq!(created.notes, new.notes);
    assert_eq!(created.interruption, Interruption::Pending);
    assert_eq!(created.heartbeat_at, new.heartbeat_at);
    assert_eq!(
        store.entries().pending_interruptions().unwrap(),
        std::slice::from_ref(&created)
    );

    let mut changed = created.clone();
    changed.end = None;
    changed.interruption = Interruption::Handled;
    changed.duration_seconds = 60;
    store.entries().update(&changed).unwrap();
    assert_eq!(
        store.entries().get(created.id).unwrap(),
        Some(changed.clone())
    );
    assert_eq!(store.entries().running().unwrap(), [changed]);
    assert!(store.entries().pending_interruptions().unwrap().is_empty());

    assert!(store.entries().delete(created.id).unwrap());
    assert!(!store.entries().delete(created.id).unwrap());
    assert_eq!(store.entries().get(created.id).unwrap(), None);
}

#[test]
fn overlap_shares_time_and_running_entries_last_until_further_notice() {
    let (store, task) = store_with_task();
    let entries = store.entries();
    let morning = entries
        .create(&entry(
            task,
            "2026-03-02T08:00:00Z",
            Some("2026-03-02T12:00:00Z"),
        ))
        .unwrap();
    let running = entries
        .create(&entry(task, "2026-03-02T13:00:00Z", None))
        .unwrap();
    let ids = |found: Vec<tt_core::model::TimeEntry>| -> Vec<EntryId> {
        found.into_iter().map(|e| e.id).collect()
    };
    let range = |from, to| ids(entries.overlapping(utc(from), utc(to)).unwrap());

    assert_eq!(
        range("2026-03-02T00:00:00Z", "2026-03-03T00:00:00Z"),
        [morning.id, running.id]
    );
    assert_eq!(
        range("2026-03-02T12:00:00Z", "2026-03-02T13:00:00Z"),
        [],
        "touching is not overlapping"
    );
    assert_eq!(
        range("2026-03-02T11:59:59Z", "2026-03-02T12:00:00Z"),
        [morning.id]
    );
    assert_eq!(
        range("2026-03-05T00:00:00Z", "2026-03-06T00:00:00Z"),
        [running.id]
    );
    assert_eq!(range("2026-03-01T00:00:00Z", "2026-03-02T08:00:00Z"), []);

    assert!(
        entries
            .has_overlap(
                utc("2026-03-02T11:00:00Z"),
                utc("2026-03-02T11:30:00Z"),
                None
            )
            .unwrap()
    );
    assert!(
        !entries
            .has_overlap(
                utc("2026-03-02T11:00:00Z"),
                utc("2026-03-02T11:30:00Z"),
                Some(morning.id)
            )
            .unwrap()
    );
    assert!(
        !entries
            .has_overlap(
                utc("2026-03-02T12:00:00Z"),
                utc("2026-03-02T13:00:00Z"),
                None
            )
            .unwrap()
    );
    assert!(
        entries
            .has_overlap(
                utc("2026-03-09T12:00:00Z"),
                utc("2026-03-09T13:00:00Z"),
                None
            )
            .unwrap()
    );
}

#[test]
fn entries_need_an_existing_task() {
    let store = Store::open_in_memory().unwrap();
    let error = store
        .entries()
        .create(&entry(TaskId(7), "2026-03-02T08:00:00Z", None))
        .unwrap_err();
    assert!(matches!(error, StoreError::Sqlite(_)), "{error:?}");
}

#[test]
fn accountings_soft_delete_and_keep_attributes() {
    let store = Store::open_in_memory().unwrap();
    let attributes = BTreeMap::from([
        ("Cost Center".to_owned(), "CC-100".to_owned()),
        ("Projekt".to_owned(), "Übergabe".to_owned()),
    ]);
    let created = store
        .accountings()
        .create(&NewAccounting {
            name: "Apollo".to_owned(),
            attributes: attributes.clone(),
            created_at: utc("2026-03-01T08:00:00Z"),
        })
        .unwrap();
    assert!(created.is_active);
    assert_eq!(created.attributes, attributes);
    let mut renamed = created.clone();
    renamed.name = "Apollo 2".to_owned();
    renamed
        .attributes
        .insert("Code".to_owned(), "A2".to_owned());
    store.accountings().update(&renamed).unwrap();
    assert_eq!(store.accountings().get(created.id).unwrap(), Some(renamed));

    store.accountings().delete(created.id).unwrap();
    assert!(store.accountings().active().unwrap().is_empty());
    assert!(!store.accountings().all().unwrap()[0].is_active);
    assert!(matches!(
        store.accountings().delete(AccountingId(9)),
        Err(StoreError::NotFound { .. })
    ));
}

#[test]
fn transaction_commits_together_or_not_at_all() {
    let (mut store, task) = store_with_task();
    let failed: Result<(), StoreError> = store.transaction(|store| {
        store
            .entries()
            .create(&entry(task, "2026-03-02T08:00:00Z", None))?;
        store
            .tasks()
            .archive(TaskId(99), utc("2026-03-02T08:00:00Z"))
    });
    assert!(failed.is_err());
    assert!(store.entries().all().unwrap().is_empty());

    let id = store
        .transaction(|store| {
            store.tasks().archive(task, utc("2026-03-02T08:00:00Z"))?;
            Ok(store
                .entries()
                .create(&entry(task, "2026-03-02T08:00:00Z", None))?
                .id)
        })
        .unwrap();
    assert!(store.entries().get(id).unwrap().is_some());
    assert!(store.tasks().get(task).unwrap().unwrap().is_archived());
}
