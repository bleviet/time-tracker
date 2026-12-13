use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};
use tt_core::model::{AccountingId, NewTask, Task, TaskId, names_match};

use crate::sql::{Instant, Kind, instant, optional_instant};
use crate::{Result, one_row};

const COLUMNS: &str = "id, name, description, kind, accounting_id, created_utc, archived_utc";

pub struct Tasks<'s> {
    pub(crate) conn: &'s Connection,
}

fn task(row: &Row) -> rusqlite::Result<Task> {
    Ok(Task {
        id: TaskId(row.get("id")?),
        name: row.get("name")?,
        description: row.get("description")?,
        kind: row.get::<_, Kind>("kind")?.0,
        accounting_id: row
            .get::<_, Option<i64>>("accounting_id")?
            .map(AccountingId),
        created_at: instant(row, "created_utc")?,
        archived_at: optional_instant(row, "archived_utc")?,
    })
}

impl Tasks<'_> {
    fn select(&self, filter: &str, params: impl rusqlite::Params) -> Result<Vec<Task>> {
        let sql = format!("SELECT {COLUMNS} FROM tasks {filter} ORDER BY id");
        Ok(self
            .conn
            .prepare_cached(&sql)?
            .query_map(params, task)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Every task, archived ones included, in id order.
    pub fn all(&self) -> Result<Vec<Task>> {
        self.select("", [])
    }

    /// Tasks that are not archived, in id order.
    pub fn active(&self) -> Result<Vec<Task>> {
        self.select("WHERE archived_utc IS NULL", [])
    }

    pub fn get(&self, id: TaskId) -> Result<Option<Task>> {
        Ok(self
            .conn
            .prepare_cached(&format!("SELECT {COLUMNS} FROM tasks WHERE id = ?1"))?
            .query_row([id.0], task)
            .optional()?)
    }

    /// The task with this name under Unicode case folding (quirk 22), archived or not. When
    /// several match, an active task wins over an archived one, then the lowest id.
    pub fn find_by_name(&self, name: &str) -> Result<Option<Task>> {
        let mut matches = self.all()?;
        matches.retain(|task| names_match(&task.name, name));
        Ok(matches
            .into_iter()
            .min_by_key(|task| (task.is_archived(), task.id)))
    }

    pub fn create(&self, new: &NewTask) -> Result<Task> {
        self.conn
            .prepare_cached(
                "INSERT INTO tasks (name, description, kind, accounting_id, created_utc) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![
                new.name,
                new.description,
                Kind(new.kind),
                new.accounting_id.map(|id| id.0),
                Instant(new.created_at),
            ])?;
        let id = TaskId(self.conn.last_insert_rowid());
        Ok(self.get(id)?.expect("the row was just inserted"))
    }

    /// Writes every field of `task` except `created_at`.
    pub fn update(&self, task: &Task) -> Result<()> {
        let changed = self
            .conn
            .prepare_cached(
                "UPDATE tasks SET name = ?2, description = ?3, kind = ?4, accounting_id = ?5, \
                 archived_utc = ?6 WHERE id = ?1",
            )?
            .execute(params![
                task.id.0,
                task.name,
                task.description,
                Kind(task.kind),
                task.accounting_id.map(|id| id.0),
                task.archived_at.map(Instant),
            ])?;
        one_row(changed, "tasks", task.id.0)
    }

    /// Archives the task at `at`. A task that is already archived keeps its first date.
    pub fn archive(&self, id: TaskId, at: DateTime<Utc>) -> Result<()> {
        let changed = self
            .conn
            .prepare_cached(
                "UPDATE tasks SET archived_utc = coalesce(archived_utc, ?2) WHERE id = ?1",
            )?
            .execute(params![id.0, Instant(at)])?;
        one_row(changed, "tasks", id.0)
    }

    pub fn unarchive(&self, id: TaskId) -> Result<()> {
        let changed = self
            .conn
            .prepare_cached("UPDATE tasks SET archived_utc = NULL WHERE id = ?1")?
            .execute([id.0])?;
        one_row(changed, "tasks", id.0)
    }
}
