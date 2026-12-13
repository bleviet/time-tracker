use tt_core::model::{ChangeSet, EntryDraft, Interruption, NewTimeEntry, TaskChoice, TimeEntry};

use crate::{Result, Store};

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
            changes
                .create_entries
                .iter()
                .map(|draft| create(store, draft))
                .collect()
        })
    }
}

fn create(store: &Store, draft: &EntryDraft) -> Result<TimeEntry> {
    let task_id = match &draft.task {
        TaskChoice::Existing(id) => *id,
        TaskChoice::Restore(id) => {
            store.tasks().unarchive(*id)?;
            *id
        }
        TaskChoice::Create(new) => store.tasks().create(new)?.id,
    };
    store.entries().create(&NewTimeEntry {
        task_id,
        start: draft.start,
        end: Some(draft.end),
        duration_seconds: draft.duration_seconds,
        interruption: Interruption::Uninterrupted,
        notes: draft.notes.clone(),
        created_at: draft.created_at,
        heartbeat_at: None,
    })
}
