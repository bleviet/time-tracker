use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};
use tt_core::model::{EntryId, Interruption, NewTimeEntry, TaskId, TimeEntry};

use crate::sql::{Instant, Interrupt, instant, optional_instant};
use crate::{Result, one_row};

const COLUMNS: &str = "id, task_id, start_utc, end_utc, duration_seconds, interruption, notes, \
                       created_utc, heartbeat_utc";

pub struct Entries<'s> {
    pub(crate) conn: &'s Connection,
}

fn entry(row: &Row) -> rusqlite::Result<TimeEntry> {
    Ok(TimeEntry {
        id: EntryId(row.get("id")?),
        task_id: TaskId(row.get("task_id")?),
        start: instant(row, "start_utc")?,
        end: optional_instant(row, "end_utc")?,
        duration_seconds: row.get("duration_seconds")?,
        interruption: row.get::<_, Interrupt>("interruption")?.0,
        notes: row.get("notes")?,
        created_at: instant(row, "created_utc")?,
        heartbeat_at: optional_instant(row, "heartbeat_utc")?,
    })
}

impl Entries<'_> {
    fn select(&self, filter: &str, params: impl rusqlite::Params) -> Result<Vec<TimeEntry>> {
        let sql = format!("SELECT {COLUMNS} FROM time_entries {filter} ORDER BY start_utc, id");
        Ok(self
            .conn
            .prepare_cached(&sql)?
            .query_map(params, entry)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Every entry, by start time.
    pub fn all(&self) -> Result<Vec<TimeEntry>> {
        self.select("", [])
    }

    pub fn get(&self, id: EntryId) -> Result<Option<TimeEntry>> {
        Ok(self
            .conn
            .prepare_cached(&format!("SELECT {COLUMNS} FROM time_entries WHERE id = ?1"))?
            .query_row([id.0], entry)
            .optional()?)
    }

    /// Entries without an end, by start time. The last one is the entry being tracked; at
    /// startup every one of them was left open by a crash.
    pub fn running(&self) -> Result<Vec<TimeEntry>> {
        self.select("WHERE end_utc IS NULL", [])
    }

    /// Entries a lock interrupted whose prompt the user never answered.
    pub fn pending_interruptions(&self) -> Result<Vec<TimeEntry>> {
        self.select(
            "WHERE interruption = ?1",
            [Interrupt(Interruption::Pending)],
        )
    }

    /// Entries that share time with `[from, to)`, by start time. A running entry lasts until
    /// further notice, so it overlaps every range that ends after its start.
    pub fn overlapping(&self, from: DateTime<Utc>, to: DateTime<Utc>) -> Result<Vec<TimeEntry>> {
        self.select(
            "WHERE start_utc < ?2 AND (end_utc IS NULL OR end_utc > ?1)",
            params![Instant(from), Instant(to)],
        )
    }

    /// Whether any entry other than `ignore` shares time with `[from, to)`.
    pub fn has_overlap(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        ignore: Option<EntryId>,
    ) -> Result<bool> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM time_entries WHERE start_utc < ?2 \
                 AND (end_utc IS NULL OR end_utc > ?1) AND id IS NOT ?3)",
            )?
            .query_row(
                params![Instant(from), Instant(to), ignore.map(|id| id.0)],
                |row| row.get(0),
            )?)
    }

    pub fn create(&self, new: &NewTimeEntry) -> Result<TimeEntry> {
        self.conn
            .prepare_cached(
                "INSERT INTO time_entries (task_id, start_utc, end_utc, duration_seconds, \
                 interruption, notes, created_utc, heartbeat_utc) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?
            .execute(params![
                new.task_id.0,
                Instant(new.start),
                new.end.map(Instant),
                new.duration_seconds,
                Interrupt(new.interruption),
                new.notes,
                Instant(new.created_at),
                new.heartbeat_at.map(Instant),
            ])?;
        let id = EntryId(self.conn.last_insert_rowid());
        Ok(self.get(id)?.expect("the row was just inserted"))
    }

    /// Inserts `entry` exactly as it was, id included, as an undo puts back a deleted entry.
    /// Fails when an entry with that id exists.
    pub fn restore(&self, entry: &TimeEntry) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO time_entries (id, task_id, start_utc, end_utc, duration_seconds, \
                 interruption, notes, created_utc, heartbeat_utc) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?
            .execute(params![
                entry.id.0,
                entry.task_id.0,
                Instant(entry.start),
                entry.end.map(Instant),
                entry.duration_seconds,
                Interrupt(entry.interruption),
                entry.notes,
                Instant(entry.created_at),
                entry.heartbeat_at.map(Instant),
            ])?;
        Ok(())
    }

    /// Writes every field of `entry` except `created_at`.
    pub fn update(&self, entry: &TimeEntry) -> Result<()> {
        let changed = self
            .conn
            .prepare_cached(
                "UPDATE time_entries SET task_id = ?2, start_utc = ?3, end_utc = ?4, \
                 duration_seconds = ?5, interruption = ?6, notes = ?7, heartbeat_utc = ?8 \
                 WHERE id = ?1",
            )?
            .execute(params![
                entry.id.0,
                entry.task_id.0,
                Instant(entry.start),
                entry.end.map(Instant),
                entry.duration_seconds,
                Interrupt(entry.interruption),
                entry.notes,
                entry.heartbeat_at.map(Instant),
            ])?;
        one_row(changed, "time_entries", entry.id.0)
    }

    /// Deletes the entry. Returns whether it existed, so a repeated delete is harmless.
    pub fn delete(&self, id: EntryId) -> Result<bool> {
        let changed = self
            .conn
            .prepare_cached("DELETE FROM time_entries WHERE id = ?1")?
            .execute([id.0])?;
        Ok(changed > 0)
    }
}
