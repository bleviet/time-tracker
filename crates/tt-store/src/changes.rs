use tt_core::model::{
    ChangeSet, EntryDraft, EntryEdit, Interruption, NewTimeEntry, TaskChoice, TaskId, TimeEntry,
};

use crate::{Result, Store, StoreError};

impl Store {
    /// Writes `changes` in one transaction, in [`ChangeSet`] field order, and returns the
    /// entries it created. A failure anywhere leaves the database unchanged.
    pub fn apply(&mut self, changes: &ChangeSet) -> Result<Vec<TimeEntry>> {
        self.transaction(|store| {
            for id in &changes.delete_entries {
                store.entries().delete(*id)?;
            }
            for entry in &changes.restore_entries {
                store.entries().restore(entry)?;
            }
            for edit in &changes.edit_entries {
                edit_entry(store, edit)?;
            }
            changes
                .create_entries
                .iter()
                .map(|draft| create(store, draft))
                .collect()
        })
    }
}

fn task(store: &Store, choice: &TaskChoice) -> Result<TaskId> {
    Ok(match choice {
        TaskChoice::Existing(id) => *id,
        TaskChoice::Restore(id) => {
            store.tasks().unarchive(*id)?;
            *id
        }
        TaskChoice::Create(new) => store.tasks().create(new)?.id,
    })
}

fn create(store: &Store, draft: &EntryDraft) -> Result<TimeEntry> {
    store.entries().create(&NewTimeEntry {
        task_id: task(store, &draft.task)?,
        start: draft.start,
        end: Some(draft.end),
        duration_seconds: draft.duration_seconds,
        interruption: Interruption::Uninterrupted,
        notes: draft.notes.clone(),
        created_at: draft.created_at,
        heartbeat_at: None,
    })
}

fn edit_entry(store: &Store, edit: &EntryEdit) -> Result<()> {
    let mut entry = store.entries().get(edit.id)?.ok_or(StoreError::NotFound {
        table: "time_entries",
        id: edit.id.0,
    })?;
    entry.task_id = task(store, &edit.task)?;
    entry.start = edit.start;
    entry.end = Some(edit.end);
    entry.duration_seconds = edit.duration_seconds;
    entry.notes = edit.notes.clone();
    entry.heartbeat_at = None;
    store.entries().update(&entry)
}
