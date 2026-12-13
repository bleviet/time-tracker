use chrono::{DateTime, Utc};
use tt_core::model::{
    ChangeSet, EntryDraft, EntryEdit, EntryId, Interruption, NewTask, NewTimeEntry, TaskChoice,
    TaskId, TaskKind,
};
use tt_store::Store;

fn utc(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).unwrap().to_utc()
}

fn draft(task: TaskChoice, start: &str, end: &str) -> EntryDraft {
    EntryDraft {
        task,
        start: utc(start),
        end: utc(end),
        duration_seconds: (utc(end) - utc(start)).num_seconds(),
        notes: Some(String::new()),
        created_at: utc("2026-10-30T16:00:00Z"),
    }
}

fn store() -> (Store, TaskId) {
    let store = Store::open_in_memory().unwrap();
    let task = store
        .tasks()
        .create(&NewTask::new("Work", utc("2026-03-01T08:00:00Z")))
        .unwrap();
    store
        .entries()
        .create(&NewTimeEntry {
            task_id: task.id,
            start: utc("2026-03-02T07:00:00Z"),
            end: Some(utc("2026-03-02T11:00:00Z")),
            duration_seconds: 14_400,
            interruption: Interruption::Handled,
            notes: Some("kept".to_owned()),
            created_at: utc("2026-03-02T11:00:00.123456Z"),
            heartbeat_at: Some(utc("2026-03-02T10:59:55Z")),
        })
        .unwrap();
    (store, task.id)
}

#[test]
fn new_entries_create_or_restore_their_task() {
    let (mut store, work) = store();
    let archived = store
        .tasks()
        .create(&NewTask::new("Old", utc("2026-03-01T08:00:00Z")))
        .unwrap();
    store
        .tasks()
        .archive(archived.id, utc("2026-03-05T08:00:00Z"))
        .unwrap();
    let created = store
        .apply(&ChangeSet {
            create_entries: vec![
                draft(
                    TaskChoice::Existing(work),
                    "2026-03-03T07:00:00Z",
                    "2026-03-03T08:00:00Z",
                ),
                draft(
                    TaskChoice::Restore(archived.id),
                    "2026-03-03T08:00:00Z",
                    "2026-03-03T09:00:00Z",
                ),
                draft(
                    TaskChoice::Create(NewTask {
                        kind: TaskKind::Vacation,
                        ..NewTask::new("Urlaub", utc("2026-10-30T16:00:00Z"))
                    }),
                    "2026-03-04T08:00:00Z",
                    "2026-03-04T15:30:00Z",
                ),
            ],
            ..ChangeSet::default()
        })
        .unwrap();
    assert_eq!(created.len(), 3);
    assert!(
        !store
            .tasks()
            .get(archived.id)
            .unwrap()
            .unwrap()
            .is_archived()
    );
    let new_task = store.tasks().get(created[2].task_id).unwrap().unwrap();
    assert_eq!(
        (new_task.name.as_str(), new_task.kind),
        ("Urlaub", TaskKind::Vacation)
    );
    assert_eq!(created[2].duration_seconds, 27_000);
}

#[test]
fn delete_then_restore_puts_the_same_row_back() {
    let (mut store, _) = store();
    let before = store.entries().all().unwrap();
    store
        .apply(&ChangeSet {
            delete_entries: vec![before[0].id],
            ..ChangeSet::default()
        })
        .unwrap();
    assert!(store.entries().all().unwrap().is_empty());
    let undo = ChangeSet {
        restore_entries: before.clone(),
        ..ChangeSet::default()
    };
    store.apply(&undo).unwrap();
    assert_eq!(store.entries().all().unwrap(), before);
    // A new entry still gets a fresh id after the restore.
    let next = store
        .apply(&ChangeSet {
            create_entries: vec![draft(
                TaskChoice::Existing(before[0].task_id),
                "2026-03-05T07:00:00Z",
                "2026-03-05T08:00:00Z",
            )],
            ..ChangeSet::default()
        })
        .unwrap();
    assert!(next[0].id > before[0].id);
}

#[test]
fn a_failing_change_leaves_every_row_unchanged() {
    let (mut store, work) = store();
    let before = store.entries().all().unwrap();
    // The restore collides with a row that exists, after the delete of another one ran.
    let extra = store
        .apply(&ChangeSet {
            create_entries: vec![draft(
                TaskChoice::Existing(work),
                "2026-03-06T07:00:00Z",
                "2026-03-06T08:00:00Z",
            )],
            ..ChangeSet::default()
        })
        .unwrap();
    let result = store.apply(&ChangeSet {
        delete_entries: vec![extra[0].id],
        restore_entries: before.clone(),
        create_entries: vec![draft(
            TaskChoice::Create(NewTask::new("Never", utc("2026-10-30T16:00:00Z"))),
            "2026-03-07T07:00:00Z",
            "2026-03-07T08:00:00Z",
        )],
        ..ChangeSet::default()
    });
    assert!(result.is_err());
    let mut expected = before;
    expected.extend(extra);
    assert_eq!(store.entries().all().unwrap(), expected);
    assert_eq!(store.tasks().all().unwrap().len(), 1);
}

#[test]
fn an_edit_changes_the_entry_in_place_and_closes_it() {
    let (mut store, _) = store();
    let before = store.entries().all().unwrap().remove(0);
    let created = store
        .apply(&ChangeSet {
            edit_entries: vec![EntryEdit {
                id: before.id,
                task: TaskChoice::Create(NewTask::new("Review", utc("2026-10-30T16:00:00Z"))),
                start: utc("2026-03-03T08:00:00Z"),
                end: utc("2026-03-03T09:30:00Z"),
                duration_seconds: 5_400,
                notes: Some("moved".to_owned()),
            }],
            ..ChangeSet::default()
        })
        .unwrap();
    assert!(created.is_empty());
    let after = store.entries().get(before.id).unwrap().unwrap();
    let review = store.tasks().find_by_name("Review").unwrap().unwrap();
    assert_eq!(after.task_id, review.id);
    assert_eq!(
        (after.start, after.end, after.duration_seconds),
        (
            utc("2026-03-03T08:00:00Z"),
            Some(utc("2026-03-03T09:30:00Z")),
            5_400
        )
    );
    assert_eq!(after.notes.as_deref(), Some("moved"));
    assert_eq!(after.heartbeat_at, None);
    // What the edit does not set stays.
    assert_eq!(
        (after.created_at, after.interruption),
        (before.created_at, before.interruption)
    );

    // An undo deletes the edited row and restores the old one; twice gives the same rows.
    let undo = ChangeSet {
        delete_entries: vec![before.id],
        restore_entries: vec![before.clone()],
        ..ChangeSet::default()
    };
    store.apply(&undo).unwrap();
    assert_eq!(
        store.entries().all().unwrap(),
        std::slice::from_ref(&before)
    );
    store.apply(&undo).unwrap();
    assert_eq!(store.entries().all().unwrap(), [before]);
}

#[test]
fn an_edit_of_a_missing_entry_fails_and_writes_nothing() {
    let (mut store, work) = store();
    let before = store.entries().all().unwrap();
    let result = store.apply(&ChangeSet {
        edit_entries: vec![EntryEdit {
            id: EntryId(99),
            task: TaskChoice::Existing(work),
            start: utc("2026-03-03T08:00:00Z"),
            end: utc("2026-03-03T09:00:00Z"),
            duration_seconds: 3_600,
            notes: None,
        }],
        create_entries: vec![draft(
            TaskChoice::Existing(work),
            "2026-03-04T07:00:00Z",
            "2026-03-04T08:00:00Z",
        )],
        ..ChangeSet::default()
    });
    assert!(matches!(
        result,
        Err(tt_store::StoreError::NotFound {
            table: "time_entries",
            id: 99
        })
    ));
    assert_eq!(store.entries().all().unwrap(), before);
}
