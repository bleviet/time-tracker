//! SQLite databases in the fixtures' shape: rows per table, and each table's set of columns.
//!
//! README "How to compare" compares databases by rows and schema, not bytes. The schema is
//! compared by column set, so column order does not matter (quirk 26).

use rusqlite::Connection;
use rusqlite::types::ValueRef;
use serde_json::{Map, Value};

fn table_names(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?
        .query_map([], |row| row.get(0))?
        .collect()
}

/// `{table: [{column: value}]}` with rows in id order, as the fixtures' `tables` keys hold them.
pub fn tables(conn: &Connection) -> rusqlite::Result<Value> {
    let mut out = Map::new();
    for table in table_names(conn)? {
        let mut stmt = conn.prepare(&format!("SELECT * FROM \"{table}\" ORDER BY rowid"))?;
        let columns: Vec<String> = stmt.column_names().map(str::to_owned).collect();
        let rows = stmt
            .query_map([], |row| {
                (0..columns.len())
                    .map(|i| Ok((columns[i].clone(), json(row.get_ref(i)?))))
                    .collect::<rusqlite::Result<Map<_, _>>>()
                    .map(Value::Object)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        out.insert(table, Value::Array(rows));
    }
    Ok(Value::Object(out))
}

/// `{table: [column, ...]}` with column names sorted.
pub fn columns(conn: &Connection) -> rusqlite::Result<Value> {
    let mut out = Map::new();
    for table in table_names(conn)? {
        let names = conn
            .prepare("SELECT name FROM pragma_table_info(?1) ORDER BY name")?
            .query_map([&table], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        out.insert(table, names.into());
    }
    Ok(Value::Object(out))
}

/// [`columns`] of the tables that `CREATE TABLE` statements make, such as the `sql` of a
/// `db/schema.json` entry.
pub fn columns_of_sql<'a>(
    statements: impl IntoIterator<Item = &'a str>,
) -> rusqlite::Result<Value> {
    let conn = Connection::open_in_memory()?;
    for sql in statements {
        conn.execute_batch(sql)?;
    }
    columns(&conn)
}

fn json(value: ValueRef) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => i.into(),
        ValueRef::Real(f) => f.into(),
        ValueRef::Text(t) => String::from_utf8_lossy(t).into(),
        ValueRef::Blob(b) => b
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<String>()
            .into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Golden;
    use rusqlite::OpenFlags;
    use serde_json::json;

    fn schema_sql<'a>(schema: &'a Value, db: &str) -> Vec<&'a str> {
        schema[db]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["type"] == "table")
            .map(|entry| entry["sql"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn rows_come_back_in_id_order_with_sqlite_types() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id INTEGER PRIMARY KEY, name TEXT, hours REAL, note TEXT);
             INSERT INTO tasks VALUES (2, 'Übergabe', 1.5, NULL), (1, 'Admin', 8, 'x');
             CREATE TABLE empty (id INTEGER PRIMARY KEY);",
        )
        .unwrap();
        assert_eq!(
            tables(&conn).unwrap(),
            json!({
                "empty": [],
                "tasks": [
                    {"id": 1, "name": "Admin", "hours": 8.0, "note": "x"},
                    {"id": 2, "name": "Übergabe", "hours": 1.5, "note": null},
                ],
            })
        );
    }

    #[test]
    fn column_order_does_not_change_the_schema() {
        let a = columns_of_sql(["CREATE TABLE t (id INTEGER, name TEXT, accounting_id INTEGER)"])
            .unwrap();
        let b = columns_of_sql(["CREATE TABLE t (id INTEGER, accounting_id INTEGER, name TEXT)"])
            .unwrap();
        let c = columns_of_sql(["CREATE TABLE t (id INTEGER, name TEXT)"]).unwrap();
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    /// The Python fixture, not the Rust overlay: these tests check the Python inputs.
    fn python_schema() -> Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/golden/expected/db/schema.json"
        );
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn seed_database_matches_its_schema_fixture() {
        let golden = Golden::repo();
        let schema = python_schema();
        let seed = Connection::open_with_flags(
            golden.input("seed.sqlite"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        assert_eq!(
            columns(&seed).unwrap(),
            columns_of_sql(schema_sql(&schema, "seed_sqlite")).unwrap()
        );
    }

    #[test]
    fn migrated_legacy_schema_has_the_seed_columns() {
        let schema = python_schema();
        let legacy = columns_of_sql(schema_sql(&schema, "legacy_v1_after_init_db")).unwrap();
        assert_eq!(
            legacy,
            columns_of_sql(schema_sql(&schema, "seed_sqlite")).unwrap()
        );
        assert_eq!(legacy["tasks"].as_array().unwrap().len(), 7);
    }
}
