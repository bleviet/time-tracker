use chrono::{DateTime, Utc};

use super::{EntryId, NewTask, TaskId, TimeEntry};

/// Database writes that pure code plans and the store applies in one transaction, in field
/// order: deletes, then restores, then edits, then new entries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChangeSet {
    pub delete_entries: Vec<EntryId>,
    /// Entries to put back exactly as they were, ids included, as an undo does.
    pub restore_entries: Vec<TimeEntry>,
    pub edit_entries: Vec<EntryEdit>,
    pub create_entries: Vec<EntryDraft>,
}

impl ChangeSet {
    pub fn is_empty(&self) -> bool {
        self.delete_entries.is_empty()
            && self.restore_entries.is_empty()
            && self.edit_entries.is_empty()
            && self.create_entries.is_empty()
    }
}

/// A new closed entry. The store gives it an id.
#[derive(Clone, Debug, PartialEq)]
pub struct EntryDraft {
    pub task: TaskChoice,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub duration_seconds: i64,
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// New values for an existing entry, which is closed afterwards. Its id, `created_at` and
/// interruption flag stay.
#[derive(Clone, Debug, PartialEq)]
pub struct EntryEdit {
    pub id: EntryId,
    pub task: TaskChoice,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub duration_seconds: i64,
    pub notes: Option<String>,
}

/// The task a new or edited entry books to.
#[derive(Clone, Debug, PartialEq)]
pub enum TaskChoice {
    Existing(TaskId),
    /// An archived task, restored for this entry.
    Restore(TaskId),
    /// A task created for this entry.
    Create(NewTask),
}
