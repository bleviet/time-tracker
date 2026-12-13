//! SQLite schema, migrations, repositories, and the preferences file.
//!
//! Every call is synchronous. [`Store::open`] migrates a database the Python app wrote to the
//! current schema before it returns, so the repositories only ever see that schema.

mod accountings;
pub mod backup;
mod changes;
mod entries;
pub mod prefs;
mod reports;
mod schema;
mod sql;
mod tasks;
mod timer_repo;

use std::fmt;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

pub use accountings::Accountings;
pub use entries::Entries;
pub use reports::{ReportRows, read_report_config};
pub use schema::{LEGACY_ZONE, Migration, SCHEMA_VERSION};
pub use tasks::Tasks;

pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Debug)]
pub enum StoreError {
    Sqlite(rusqlite::Error),
    /// The database has a newer schema than this app knows. It is left untouched.
    TooNew {
        version: i64,
    },
    /// A value the Python app stored cannot be read, so the migration stopped and the
    /// database kept its old version.
    BadValue {
        table: &'static str,
        id: i64,
        column: &'static str,
        value: String,
    },
    NotFound {
        table: &'static str,
        id: i64,
    },
    /// The timer wrote to its running entry, and the database has no such entry.
    NoRunningEntry {
        task: i64,
        since: chrono::DateTime<chrono::Utc>,
    },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Sqlite(e) => write!(f, "database error: {e}"),
            StoreError::TooNew { version } => write!(
                f,
                "the database has schema version {version}; this app knows up to {SCHEMA_VERSION}"
            ),
            StoreError::BadValue {
                table,
                id,
                column,
                value,
            } => write!(
                f,
                "{table}.{column} of row {id} holds {value:?}, which is not a date and time"
            ),
            StoreError::NotFound { table, id } => write!(f, "{table} has no row with id {id}"),
            StoreError::NoRunningEntry { task, since } => {
                write!(f, "no running entry of task {task} started at {since}")
            }
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StoreError::Sqlite(e) => Some(e),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> StoreError {
        StoreError::Sqlite(e)
    }
}

/// An open database at the current schema version.
pub struct Store {
    conn: Connection,
    migration: Migration,
    timer_books: Option<timer_repo::TimerBooks>,
}

impl Store {
    /// Opens the database at `path`, creating it when missing, and migrates it to
    /// [`SCHEMA_VERSION`] in one transaction. A failed migration leaves the file as it was.
    pub fn open(path: impl AsRef<Path>) -> Result<Store> {
        Store::init(Connection::open(path)?)
    }

    /// An empty database at the current schema version.
    pub fn open_in_memory() -> Result<Store> {
        Store::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Store> {
        conn.busy_timeout(Duration::from_secs(5))?;
        // Rebuilding tables needs foreign keys off, and SQLite ignores this pragma inside a
        // transaction, so it changes only around the migration.
        conn.pragma_update(None, "foreign_keys", false)?;
        let migration = schema::migrate(&mut conn)?;
        conn.pragma_update(None, "foreign_keys", true)?;
        Ok(Store {
            conn,
            migration,
            timer_books: None,
        })
    }

    /// The schema versions this open moved the database between. `from == to` when the
    /// database was already current.
    pub fn migration(&self) -> Migration {
        self.migration
    }

    pub fn tasks(&self) -> Tasks<'_> {
        Tasks { conn: &self.conn }
    }

    pub fn entries(&self) -> Entries<'_> {
        Entries { conn: &self.conn }
    }

    pub fn accountings(&self) -> Accountings<'_> {
        Accountings { conn: &self.conn }
    }

    /// Runs `f` in one transaction: every change it makes is committed together, or none is
    /// when it returns an error or panics.
    pub fn transaction<T>(&mut self, f: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
        let tx = self.conn.unchecked_transaction()?;
        let value = f(self)?;
        tx.commit()?;
        Ok(value)
    }
}

/// Copies the database at `from` into the new file `to` with `VACUUM INTO`. `from` is opened
/// read-only, so its file stays byte for byte as it was, and the copy holds one committed
/// state even while another program writes to it.
pub fn copy_database(from: &Path, to: &Path) -> Result<()> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let source = Connection::open_with_flags(from, flags)?;
    source.busy_timeout(Duration::from_secs(5))?;
    source.execute("VACUUM INTO ?1", [to.to_string_lossy()])?;
    Ok(())
}

/// `Err(NotFound)` unless the statement changed exactly one row.
fn one_row(changed: usize, table: &'static str, id: i64) -> Result<()> {
    match changed {
        0 => Err(StoreError::NotFound { table, id }),
        _ => Ok(()),
    }
}
