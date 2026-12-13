//! How the schema stores model values, and how rows parse back into them.

use chrono::{DateTime, NaiveDateTime, SecondsFormat, Utc};
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{Row, ToSql};
use tt_core::model::{Interruption, TaskKind};

/// A UTC instant as fixed-width RFC 3339 text: `2026-03-10T08:00:00.000000Z`.
///
/// The width is fixed so that text order is time order in SQL comparisons and `ORDER BY`.
/// Sub-microsecond digits are dropped.
#[derive(Clone, Copy)]
pub(crate) struct Instant(pub DateTime<Utc>);

const INSTANT_FORMAT: &str = "%Y-%m-%dT%H:%M:%S%.6fZ";
const INSTANT_WIDTH: usize = "2026-03-10T08:00:00.000000Z".len();

pub(crate) fn instant_text(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Micros, true)
}

impl ToSql for Instant {
    fn to_sql(&self, a: Assign) -> rusqlite::Result<()> {
        instant_text(self.0).to_sql(a)
    }
}

impl FromSql for Instant {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Instant> {
        let text = value.as_str()?;
        if text.len() != INSTANT_WIDTH {
            return Err(other(format!("{text:?} is not a UTC instant")));
        }
        NaiveDateTime::parse_from_str(text, INSTANT_FORMAT)
            .map(|t| Instant(t.and_utc()))
            .map_err(|e| other(format!("{text:?} is not a UTC instant: {e}")))
    }
}

pub(crate) struct Kind(pub TaskKind);

impl ToSql for Kind {
    fn to_sql(&self, a: Assign) -> rusqlite::Result<()> {
        self.0.code().to_sql(a)
    }
}

impl FromSql for Kind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Kind> {
        let text = value.as_str()?;
        TaskKind::from_code(text)
            .map(Kind)
            .ok_or_else(|| other(format!("{text:?} is not a task kind")))
    }
}

pub(crate) struct Interrupt(pub Interruption);

impl ToSql for Interrupt {
    fn to_sql(&self, a: Assign) -> rusqlite::Result<()> {
        self.0.code().to_sql(a)
    }
}

impl FromSql for Interrupt {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Interrupt> {
        let text = value.as_str()?;
        Interruption::from_code(text)
            .map(Interrupt)
            .ok_or_else(|| other(format!("{text:?} is not an interruption state")))
    }
}

pub(crate) fn instant(row: &Row, column: &str) -> rusqlite::Result<DateTime<Utc>> {
    Ok(row.get::<_, Instant>(column)?.0)
}

pub(crate) fn optional_instant(row: &Row, column: &str) -> rusqlite::Result<Option<DateTime<Utc>>> {
    Ok(row.get::<_, Option<Instant>>(column)?.map(|t| t.0))
}

pub(crate) fn other(message: String) -> FromSqlError {
    FromSqlError::Other(message.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn read(text: &str) -> rusqlite::Result<Instant> {
        Connection::open_in_memory()?.query_row("SELECT ?1", [text], |row| row.get(0))
    }

    #[test]
    fn instants_round_trip_at_microsecond_precision() {
        let t = DateTime::parse_from_rfc3339("2026-03-29T01:30:00.123456789Z")
            .unwrap()
            .to_utc();
        assert_eq!(instant_text(t), "2026-03-29T01:30:00.123456Z");
        let back = read(&instant_text(t)).unwrap().0;
        assert_eq!(instant_text(back), "2026-03-29T01:30:00.123456Z");
    }

    #[test]
    fn naive_or_offset_text_is_not_an_instant() {
        for text in [
            "2026-03-10 09:00:00.000000",
            "2026-03-10T09:00:00",
            "2026-03-10T09:00:00Z",
            "2026-03-10T09:00:00.000000+01:00",
        ] {
            assert!(read(text).is_err(), "{text}");
        }
    }
}
