//! The history window's logic as pure functions: the view of each day, manual entries, edits
//! and deletes, and the day status cycle, each with undo. Commands return the rows to write and the questions to
//! ask; the caller shows the prompts and applies the changes through the store.

mod commands;
#[cfg(test)]
mod tests;
mod view;

pub use commands::{
    ManualEntry, Outcome, Plan, Prompt, PromptKind, Question, Refusal, UndoRecord,
    cycle_day_status, delete_entry, refuse_work_on, set_day_status, undo,
};
pub use view::{
    DayStatus, DayView, EntryRow, HistoryContext, TaskTotal, day_status, day_views, duration_text,
    fetch_range, month_range, overtime_text,
};
