use std::collections::BTreeMap;

use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};
use tt_core::model::{Accounting, AccountingId, NewAccounting};

use crate::sql::{Instant, instant};
use crate::{Result, one_row};

const COLUMNS: &str = "id, name, attributes, is_active, created_utc";

pub struct Accountings<'s> {
    pub(crate) conn: &'s Connection,
}

fn accounting(row: &Row) -> rusqlite::Result<Accounting> {
    let text: String = row.get("attributes")?;
    let attributes = serde_json::from_str(&text)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(2, Type::Text, Box::new(e)))?;
    Ok(Accounting {
        id: AccountingId(row.get("id")?),
        name: row.get("name")?,
        attributes,
        is_active: row.get("is_active")?,
        created_at: instant(row, "created_utc")?,
    })
}

fn attributes_json(attributes: &BTreeMap<String, String>) -> String {
    serde_json::to_string(attributes).expect("a map of strings serializes")
}

impl Accountings<'_> {
    fn select(&self, filter: &str) -> Result<Vec<Accounting>> {
        let sql = format!("SELECT {COLUMNS} FROM accounting {filter} ORDER BY id");
        Ok(self
            .conn
            .prepare_cached(&sql)?
            .query_map([], accounting)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Every profile, deleted ones included, in id order.
    pub fn all(&self) -> Result<Vec<Accounting>> {
        self.select("")
    }

    /// Profiles that are not deleted, in id order.
    pub fn active(&self) -> Result<Vec<Accounting>> {
        self.select("WHERE is_active = 1")
    }

    pub fn get(&self, id: AccountingId) -> Result<Option<Accounting>> {
        Ok(self
            .conn
            .prepare_cached(&format!("SELECT {COLUMNS} FROM accounting WHERE id = ?1"))?
            .query_row([id.0], accounting)
            .optional()?)
    }

    pub fn create(&self, new: &NewAccounting) -> Result<Accounting> {
        self.conn
            .prepare_cached(
                "INSERT INTO accounting (name, attributes, is_active, created_utc) \
                 VALUES (?1, ?2, 1, ?3)",
            )?
            .execute(params![
                new.name,
                attributes_json(&new.attributes),
                Instant(new.created_at)
            ])?;
        let id = AccountingId(self.conn.last_insert_rowid());
        Ok(self.get(id)?.expect("the row was just inserted"))
    }

    /// Writes every field of `accounting` except `created_at`.
    pub fn update(&self, accounting: &Accounting) -> Result<()> {
        let changed = self
            .conn
            .prepare_cached(
                "UPDATE accounting SET name = ?2, attributes = ?3, is_active = ?4 WHERE id = ?1",
            )?
            .execute(params![
                accounting.id.0,
                accounting.name,
                attributes_json(&accounting.attributes),
                accounting.is_active,
            ])?;
        one_row(changed, "accounting", accounting.id.0)
    }

    /// Marks the profile deleted. The row stays, so tasks keep their link.
    pub fn delete(&self, id: AccountingId) -> Result<()> {
        let changed = self
            .conn
            .prepare_cached("UPDATE accounting SET is_active = 0 WHERE id = ?1")?
            .execute([id.0])?;
        one_row(changed, "accounting", id.0)
    }
}
