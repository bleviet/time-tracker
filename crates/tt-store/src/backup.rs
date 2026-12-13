//! Backup files: every row of every table and the preferences, as JSON.
//!
//! This module writes format v2 and restores v2 and the Python app's v1.
//! `tests/golden/DEVIATIONS.md` "Backup format v2" describes both formats and what a v1
//! restore cannot bring back. Files are named `timetracker_backup_YYYY-MM-DD_HHMMSS.json` after
//! the local time they were taken, as the Python app named them, so its backups are listed too.
//!
//! The scheduling decision and the retention rule are pure functions of a time and a
//! directory listing: [`should_backup`], [`backups_in`], [`expired`].

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use rusqlite::params;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use tt_core::model::{
    Accounting, AccountingId, EntryId, Interruption, Preferences, PrefsNotice, Task, TaskId,
    TaskKind, TimeEntry, local_to_utc,
};

use crate::schema::legacy_kind;
use crate::sql::{Instant, Interrupt, Kind, instant_text};
use crate::{LEGACY_ZONE, Store, StoreError};

pub const FILE_PREFIX: &str = "timetracker_backup_";
pub const FILE_EXTENSION: &str = ".json";
/// The `version` this module writes. The Python app wrote `"1.0"`.
pub const FORMAT_VERSION: u32 = 2;
const APP_NAME: &str = "TimeTracker";
const STAMP: &str = "%Y-%m-%d_%H%M%S";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Written by the Python app: active rows only, local times, no flags or timestamps.
    V1,
    V2,
}

/// The content of a backup file, whichever format it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Backup {
    pub format: Format,
    pub created_at: DateTime<Utc>,
    pub accountings: Vec<Accounting>,
    pub tasks: Vec<Task>,
    pub entries: Vec<TimeEntry>,
    /// `None` when a v1 file holds no preferences.
    pub preferences: Option<Preferences>,
    /// Preference fields that fell back to their default while reading the file.
    pub notices: Vec<PrefsNotice>,
}

/// What a restore wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Restored {
    pub accountings: usize,
    pub tasks: usize,
    pub entries: usize,
    /// A copy of the database file as it was before the restore. `None` when the database
    /// has no file.
    pub safety_copy: Option<PathBuf>,
}

/// A backup file found in a backup folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupInfo {
    pub file_name: String,
    /// The local time in the file name.
    pub taken_at: NaiveDateTime,
    pub size_bytes: u64,
}

#[derive(Debug)]
pub enum BackupError {
    Io(io::Error),
    Store(StoreError),
    /// The file is not a backup, or a value in it is not valid.
    Invalid(String),
    /// The file has a `version` this app does not read.
    Version(String),
}

impl fmt::Display for BackupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BackupError::Io(e) => write!(f, "{e}"),
            BackupError::Store(e) => write!(f, "{e}"),
            BackupError::Invalid(why) => write!(f, "not a valid backup file: {why}"),
            BackupError::Version(version) => write!(
                f,
                "backup format version {version} is not one this app reads (1.0 or {FORMAT_VERSION})"
            ),
        }
    }
}

impl std::error::Error for BackupError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            BackupError::Io(e) => Some(e),
            BackupError::Store(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for BackupError {
    fn from(e: io::Error) -> BackupError {
        BackupError::Io(e)
    }
}

impl From<StoreError> for BackupError {
    fn from(e: StoreError) -> BackupError {
        BackupError::Store(e)
    }
}

fn invalid(why: impl fmt::Display) -> BackupError {
    BackupError::Invalid(why.to_string())
}

impl Backup {
    /// Every row of `store` and `prefs`, taken at `now`.
    pub fn of(store: &Store, prefs: &Preferences, now: DateTime<Utc>) -> crate::Result<Backup> {
        let mut entries = store.entries().all()?;
        entries.sort_by_key(|e| e.id);
        Ok(Backup {
            format: Format::V2,
            created_at: now,
            accountings: store.accountings().all()?,
            tasks: store.tasks().all()?,
            entries,
            preferences: Some(prefs.clone()),
            notices: Vec::new(),
        })
    }

    /// The file content in format v2: keys sorted at every level, two-space indent, a final
    /// newline. A backup without preferences writes the defaults.
    pub fn to_json(&self) -> String {
        let prefs = self.preferences.clone().unwrap_or_default();
        let file = FileV2 {
            app_name: APP_NAME.to_owned(),
            version: FORMAT_VERSION,
            created_utc: Stamp(self.created_at),
            data: DataV2 {
                accounting: self.accountings.iter().map(AccountingV2::from).collect(),
                tasks: self.tasks.iter().map(TaskV2::from).collect(),
                time_entries: self.entries.iter().map(EntryV2::from).collect(),
                preferences: match serde_json::to_value(prefs) {
                    Ok(Value::Object(map)) => map,
                    _ => unreachable!("preferences serialize to an object"),
                },
            },
        };
        // serde_json's `Value` keeps object keys sorted, which fixes the byte layout.
        let value = serde_json::to_value(file).expect("a backup serializes");
        let mut text = serde_json::to_string_pretty(&value).expect("a JSON value serializes");
        text.push('\n');
        text
    }

    /// Reads a v2 file or a v1 file from the Python app.
    pub fn parse(text: &str) -> Result<Backup, BackupError> {
        let value: Value = serde_json::from_str(text).map_err(invalid)?;
        match value.get("version") {
            Some(Value::String(v)) if v == "1.0" => {
                from_v1(serde_json::from_value(value).map_err(invalid)?)
            }
            Some(Value::Number(n)) if n.as_u64() == Some(u64::from(FORMAT_VERSION)) => {
                from_v2(serde_json::from_value(value).map_err(invalid)?)
            }
            Some(other) => Err(BackupError::Version(other.to_string())),
            None => Err(invalid("it has no version")),
        }
    }

    pub fn read(path: &Path) -> Result<Backup, BackupError> {
        Backup::parse(&fs::read_to_string(path)?)
    }
}

impl Store {
    /// Replaces every row with the rows of `backup`, keeping their ids.
    ///
    /// First copies the database file to `timetracker_db_before_restore_<now>.db` beside it.
    /// Then deletes and inserts in one transaction: when any row fails, such as an entry
    /// whose task is not in the backup, nothing changes. Preferences are not written here;
    /// save `backup.preferences` with [`crate::prefs::save`].
    pub fn restore<Z: TimeZone>(
        &mut self,
        backup: &Backup,
        now: DateTime<Z>,
    ) -> crate::Result<Restored> {
        let safety_copy = self.safety_copy(now.naive_local())?;
        let tx = self.conn.transaction()?;
        write_rows(&tx, backup)?;
        tx.commit()?;
        Ok(Restored {
            accountings: backup.accountings.len(),
            tasks: backup.tasks.len(),
            entries: backup.entries.len(),
            safety_copy,
        })
    }

    /// A consistent copy of the database file beside it. Fails rather than overwrite a file.
    fn safety_copy(&self, now: NaiveDateTime) -> crate::Result<Option<PathBuf>> {
        let Some(db) = self.conn.path().filter(|path| !path.is_empty()) else {
            return Ok(None);
        };
        let name = format!("timetracker_db_before_restore_{}.db", now.format(STAMP));
        let copy = Path::new(db).with_file_name(name);
        self.conn
            .execute("VACUUM INTO ?1", [copy.to_string_lossy()])?;
        Ok(Some(copy))
    }
}

/// Deletes every row, then inserts the rows of `backup` with their ids. Entries go first on
/// delete and last on insert, because foreign keys are enforced.
fn write_rows(tx: &rusqlite::Connection, backup: &Backup) -> crate::Result<()> {
    tx.execute_batch("DELETE FROM time_entries; DELETE FROM tasks; DELETE FROM accounting;")?;
    let mut insert = tx.prepare(
        "INSERT INTO accounting (id, name, attributes, is_active, created_utc) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for a in &backup.accountings {
        let attributes = serde_json::to_string(&a.attributes).expect("strings serialize");
        insert.execute(params![
            a.id.0,
            a.name,
            attributes,
            a.is_active,
            Instant(a.created_at)
        ])?;
    }
    let mut insert = tx.prepare(
        "INSERT INTO tasks (id, name, description, kind, accounting_id, created_utc, \
         archived_utc) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for t in &backup.tasks {
        insert.execute(params![
            t.id.0,
            t.name,
            t.description,
            Kind(t.kind),
            t.accounting_id.map(|id| id.0),
            Instant(t.created_at),
            t.archived_at.map(Instant),
        ])?;
    }
    let mut insert = tx.prepare(
        "INSERT INTO time_entries (id, task_id, start_utc, end_utc, duration_seconds, \
         interruption, notes, created_utc, heartbeat_utc) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?;
    for e in &backup.entries {
        insert.execute(params![
            e.id.0,
            e.task_id.0,
            Instant(e.start),
            e.end.map(Instant),
            e.duration_seconds,
            Interrupt(e.interruption),
            e.notes,
            Instant(e.created_at),
            e.heartbeat_at.map(Instant),
        ])?;
    }
    Ok(())
}

/// `timetracker_backup_2026-10-30_170000.json` for a backup taken at that local time.
pub fn file_name(taken_at: NaiveDateTime) -> String {
    format!("{FILE_PREFIX}{}{FILE_EXTENSION}", taken_at.format(STAMP))
}

/// The local time in a backup file name, or `None` for any other file.
pub fn taken_at(file_name: &str) -> Option<NaiveDateTime> {
    let stamp = file_name
        .strip_prefix(FILE_PREFIX)?
        .strip_suffix(FILE_EXTENSION)?;
    NaiveDateTime::parse_from_str(stamp, STAMP).ok()
}

/// The backups among `(file name, size)` pairs of a folder, newest first.
pub fn backups_in(listing: impl IntoIterator<Item = (String, u64)>) -> Vec<BackupInfo> {
    let mut backups: Vec<BackupInfo> = listing
        .into_iter()
        .filter_map(|(file_name, size_bytes)| {
            Some(BackupInfo {
                taken_at: taken_at(&file_name)?,
                file_name,
                size_bytes,
            })
        })
        .collect();
    backups.sort_by(|a, b| b.taken_at.cmp(&a.taken_at));
    backups
}

/// The backups to delete so that `keep` remain, from a newest-first list. The newest one
/// always stays, so `keep = 0` never deletes the backup just made.
pub fn expired(backups: &[BackupInfo], keep: u32) -> &[BackupInfo] {
    let keep = usize::try_from(keep.max(1)).unwrap_or(usize::MAX);
    backups.get(keep..).unwrap_or_default()
}

/// Whether a scheduled backup is due at local time `now`: backups are on, today's backup
/// time has passed, and the last backup is at least `backup_frequency_days` days old.
pub fn should_backup(prefs: &Preferences, now: NaiveDateTime) -> bool {
    if !prefs.backup_enabled || now < now.date().and_time(prefs.backup_time) {
        return false;
    }
    prefs
        .last_backup_date
        .is_none_or(|last| (now.date() - last).num_days() >= i64::from(prefs.backup_frequency_days))
}

/// The backups in `dir`, newest first. A missing folder has none.
pub fn list_backups(dir: &Path) -> io::Result<Vec<BackupInfo>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut listing = Vec::new();
    for entry in entries {
        let entry = entry?;
        let metadata = entry.metadata()?;
        if metadata.is_file() {
            listing.push((
                entry.file_name().to_string_lossy().into_owned(),
                metadata.len(),
            ));
        }
    }
    Ok(backups_in(listing))
}

/// Writes a v2 backup of `store` and `prefs` to `dir`, named after `now`.
pub fn create_backup<Z: TimeZone>(
    store: &Store,
    prefs: &Preferences,
    dir: &Path,
    now: DateTime<Z>,
) -> Result<PathBuf, BackupError> {
    let text = Backup::of(store, prefs, now.to_utc())?.to_json();
    fs::create_dir_all(dir)?;
    let path = dir.join(file_name(now.naive_local()));
    write_atomically(&path, text.as_bytes())?;
    Ok(path)
}

/// The scheduled backup: when [`should_backup`], writes a backup to `prefs.backup_directory`
/// (or `default_dir`), deletes the [`expired`] ones, and sets `prefs.last_backup_date`. The
/// caller saves `prefs`.
///
/// A backup that cannot be deleted stays and is tried again next time; it does not fail the
/// new backup.
pub fn run_scheduled<Z: TimeZone>(
    store: &Store,
    prefs: &mut Preferences,
    default_dir: &Path,
    now: DateTime<Z>,
) -> Result<Option<PathBuf>, BackupError> {
    if !should_backup(prefs, now.naive_local()) {
        return Ok(None);
    }
    let dir = prefs.backup_directory.clone();
    let dir = dir.as_deref().unwrap_or(default_dir);
    let path = create_backup(store, prefs, dir, now.clone())?;
    for old in expired(&list_backups(dir)?, prefs.backup_retention_count) {
        let _ = fs::remove_file(dir.join(&old.file_name));
    }
    prefs.last_backup_date = Some(now.date_naive());
    Ok(Some(path))
}

/// Writes through a temporary file, so a crash leaves no half-written backup.
fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temp_name = path.as_os_str().to_owned();
    temp_name.push(".tmp");
    let temp = Path::new(&temp_name);
    let mut file = File::create(temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temp, path)
}

/// A UTC instant in fixed-width text, `2026-10-30T16:00:00.000000Z`, as the database stores it.
#[derive(Clone, Copy)]
struct Stamp(DateTime<Utc>);

impl Serialize for Stamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&instant_text(self.0))
    }
}

impl<'de> Deserialize<'de> for Stamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Stamp, D::Error> {
        let text = String::deserialize(deserializer)?;
        DateTime::parse_from_rfc3339(&text)
            .map(|t| Stamp(t.to_utc()))
            .map_err(|e| serde::de::Error::custom(format!("{text:?} is not a UTC instant: {e}")))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileV2 {
    app_name: String,
    version: u32,
    created_utc: Stamp,
    data: DataV2,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DataV2 {
    accounting: Vec<AccountingV2>,
    tasks: Vec<TaskV2>,
    time_entries: Vec<EntryV2>,
    preferences: Map<String, Value>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountingV2 {
    id: i64,
    name: String,
    attributes: BTreeMap<String, String>,
    is_active: bool,
    created_utc: Stamp,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskV2 {
    id: i64,
    name: String,
    description: Option<String>,
    kind: String,
    accounting_id: Option<i64>,
    created_utc: Stamp,
    archived_utc: Option<Stamp>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryV2 {
    id: i64,
    task_id: i64,
    start_utc: Stamp,
    end_utc: Option<Stamp>,
    duration_seconds: i64,
    interruption: String,
    notes: Option<String>,
    created_utc: Stamp,
    heartbeat_utc: Option<Stamp>,
}

impl From<&Accounting> for AccountingV2 {
    fn from(a: &Accounting) -> AccountingV2 {
        AccountingV2 {
            id: a.id.0,
            name: a.name.clone(),
            attributes: a.attributes.clone(),
            is_active: a.is_active,
            created_utc: Stamp(a.created_at),
        }
    }
}

impl From<&Task> for TaskV2 {
    fn from(t: &Task) -> TaskV2 {
        TaskV2 {
            id: t.id.0,
            name: t.name.clone(),
            description: t.description.clone(),
            kind: t.kind.code().to_owned(),
            accounting_id: t.accounting_id.map(|id| id.0),
            created_utc: Stamp(t.created_at),
            archived_utc: t.archived_at.map(Stamp),
        }
    }
}

impl From<&TimeEntry> for EntryV2 {
    fn from(e: &TimeEntry) -> EntryV2 {
        EntryV2 {
            id: e.id.0,
            task_id: e.task_id.0,
            start_utc: Stamp(e.start),
            end_utc: e.end.map(Stamp),
            duration_seconds: e.duration_seconds,
            interruption: e.interruption.code().to_owned(),
            notes: e.notes.clone(),
            created_utc: Stamp(e.created_at),
            heartbeat_utc: e.heartbeat_at.map(Stamp),
        }
    }
}

fn from_v2(file: FileV2) -> Result<Backup, BackupError> {
    let data = file.data;
    let accountings = data
        .accounting
        .into_iter()
        .map(|a| Accounting {
            id: AccountingId(a.id),
            name: a.name,
            attributes: a.attributes,
            is_active: a.is_active,
            created_at: a.created_utc.0,
        })
        .collect();
    let tasks = data
        .tasks
        .into_iter()
        .map(|t| {
            Ok(Task {
                id: TaskId(t.id),
                kind: TaskKind::from_code(&t.kind)
                    .ok_or_else(|| invalid(format!("task {} has kind {:?}", t.id, t.kind)))?,
                name: t.name,
                description: t.description,
                accounting_id: t.accounting_id.map(AccountingId),
                created_at: t.created_utc.0,
                archived_at: t.archived_utc.map(|s| s.0),
            })
        })
        .collect::<Result<_, BackupError>>()?;
    let entries = data
        .time_entries
        .into_iter()
        .map(|e| {
            Ok(TimeEntry {
                id: EntryId(e.id),
                task_id: TaskId(e.task_id),
                start: e.start_utc.0,
                end: e.end_utc.map(|s| s.0),
                duration_seconds: e.duration_seconds,
                interruption: Interruption::from_code(&e.interruption).ok_or_else(|| {
                    invalid(format!(
                        "entry {} has interruption {:?}",
                        e.id, e.interruption
                    ))
                })?,
                notes: e.notes,
                created_at: e.created_utc.0,
                heartbeat_at: e.heartbeat_utc.map(|s| s.0),
            })
        })
        .collect::<Result<_, BackupError>>()?;
    let (preferences, notices) = Preferences::from_fields(&data.preferences);
    Ok(Backup {
        format: Format::V2,
        created_at: file.created_utc.0,
        accountings,
        tasks,
        entries,
        preferences: Some(preferences),
        notices,
    })
}

#[derive(Deserialize)]
struct FileV1 {
    created_at: String,
    data: DataV1,
}

#[derive(Deserialize)]
struct DataV1 {
    #[serde(default)]
    accounting: Vec<AccountingV1>,
    #[serde(default)]
    tasks: Vec<TaskV1>,
    #[serde(default)]
    time_entries: Vec<EntryV1>,
    #[serde(default)]
    preferences: Option<Map<String, Value>>,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
struct AccountingV1 {
    id: i64,
    name: String,
    #[serde(default)]
    attributes: BTreeMap<String, String>,
    #[serde(default = "yes")]
    is_active: bool,
}

#[derive(Deserialize)]
struct TaskV1 {
    id: i64,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default = "yes")]
    is_active: bool,
    #[serde(default)]
    accounting_id: Option<i64>,
}

#[derive(Deserialize)]
struct EntryV1 {
    id: i64,
    task_id: i64,
    start_time: String,
    #[serde(default)]
    end_time: Option<String>,
    #[serde(default)]
    duration_seconds: i64,
    #[serde(default)]
    notes: Option<String>,
}

/// A v1 file holds only what the Python export wrote. Every row gets the file's `created_at`,
/// entries are uninterrupted, task kinds come from the names as the schema v2 migration sets
/// them, and a link to a profile the file lacks (the Python export skipped deleted profiles)
/// is dropped.
fn from_v1(file: FileV1) -> Result<Backup, BackupError> {
    let created_at = legacy_instant(&file.created_at)?;
    let data = file.data;
    let profiles: HashSet<i64> = data.accounting.iter().map(|a| a.id).collect();
    let accountings = data
        .accounting
        .into_iter()
        .map(|a| Accounting {
            id: AccountingId(a.id),
            name: a.name,
            attributes: a.attributes,
            is_active: a.is_active,
            created_at,
        })
        .collect();
    let tasks = data
        .tasks
        .into_iter()
        .map(|t| Task {
            id: TaskId(t.id),
            kind: legacy_kind(&t.name),
            name: t.name,
            description: t.description,
            accounting_id: t
                .accounting_id
                .filter(|id| profiles.contains(id))
                .map(AccountingId),
            created_at,
            archived_at: (!t.is_active).then_some(created_at),
        })
        .collect();
    let entries = data
        .time_entries
        .into_iter()
        .map(|e| {
            Ok(TimeEntry {
                id: EntryId(e.id),
                task_id: TaskId(e.task_id),
                start: legacy_instant(&e.start_time)?,
                end: e.end_time.as_deref().map(legacy_instant).transpose()?,
                duration_seconds: e.duration_seconds,
                interruption: Interruption::Uninterrupted,
                notes: e.notes,
                created_at,
                heartbeat_at: None,
            })
        })
        .collect::<Result<_, BackupError>>()?;
    let (preferences, notices) = match data.preferences {
        Some(fields) => {
            let (prefs, notices) = Preferences::from_fields(&fields);
            (Some(prefs), notices)
        }
        None => (None, Vec::new()),
    };
    Ok(Backup {
        format: Format::V1,
        created_at,
        accountings,
        tasks,
        entries,
        preferences,
        notices,
    })
}

/// A Python `isoformat()` wall-clock time, such as `2026-10-30T08:00:00`, as a UTC instant.
fn legacy_instant(text: &str) -> Result<DateTime<Utc>, BackupError> {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f")
        .map(|local| local_to_utc(local, LEGACY_ZONE))
        .map_err(|e| invalid(format!("{text:?} is not a date and time: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDate, NaiveTime};
    use chrono_tz::Europe::Berlin;
    use chrono_tz::Tz;
    use tt_core::model::{NewAccounting, NewTask, NewTimeEntry};

    fn local(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S").unwrap()
    }

    fn berlin(text: &str) -> DateTime<Tz> {
        Berlin.from_local_datetime(&local(text)).single().unwrap()
    }

    fn utc(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text).unwrap().to_utc()
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let dir =
                std::env::temp_dir().join(format!("tt-store-backup-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A store with a deleted profile, an archived task, every interruption state, a running
    /// entry with a heartbeat, and non-ASCII text.
    fn filled(path: &Path) -> Store {
        let store = Store::open(path).unwrap();
        let t0 = utc("2026-03-01T08:00:00Z");
        let mut attributes = BTreeMap::new();
        attributes.insert("Kostenstelle".to_owned(), "KS-1 \"ä\"".to_owned());
        let a = store
            .accountings()
            .create(&NewAccounting {
                name: "Projekt Ü".to_owned(),
                attributes,
                created_at: t0,
            })
            .unwrap();
        let gone = store
            .accountings()
            .create(&NewAccounting {
                name: "Old".to_owned(),
                attributes: BTreeMap::new(),
                created_at: t0,
            })
            .unwrap();
        store.accountings().delete(gone.id).unwrap();
        let work = store
            .tasks()
            .create(&NewTask {
                description: Some("Beschreibung".to_owned()),
                accounting_id: Some(a.id),
                ..NewTask::new("Entwicklung", t0)
            })
            .unwrap();
        let old = store
            .tasks()
            .create(&NewTask {
                accounting_id: Some(gone.id),
                ..NewTask::new("Old task", t0)
            })
            .unwrap();
        store
            .tasks()
            .archive(old.id, utc("2026-03-05T17:00:00Z"))
            .unwrap();
        store
            .tasks()
            .create(&NewTask {
                kind: TaskKind::Vacation,
                ..NewTask::new("Urlaub", t0)
            })
            .unwrap();
        for (i, (task, interruption)) in [
            (work.id, Interruption::Uninterrupted),
            (old.id, Interruption::Pending),
            (work.id, Interruption::Handled),
        ]
        .into_iter()
        .enumerate()
        {
            let start = t0 + chrono::TimeDelta::days(i as i64);
            store
                .entries()
                .create(&NewTimeEntry {
                    task_id: task,
                    start,
                    end: Some(start + chrono::TimeDelta::hours(2)),
                    duration_seconds: 7000,
                    interruption,
                    notes: Some(format!("note {i}")),
                    created_at: start,
                    heartbeat_at: None,
                })
                .unwrap();
        }
        let start = utc("2026-03-10T08:00:00.123456Z");
        store
            .entries()
            .create(&NewTimeEntry {
                task_id: work.id,
                start,
                end: None,
                duration_seconds: 0,
                interruption: Interruption::Uninterrupted,
                notes: None,
                created_at: start,
                heartbeat_at: Some(utc("2026-03-10T08:10:00Z")),
            })
            .unwrap();
        store
    }

    fn prefs() -> Preferences {
        Preferences {
            backup_enabled: true,
            last_backup_date: NaiveDate::from_ymd_opt(2026, 3, 1),
            ..Preferences::default()
        }
    }

    fn rows(store: &Store) -> (Vec<Accounting>, Vec<Task>, Vec<TimeEntry>) {
        (
            store.accountings().all().unwrap(),
            store.tasks().all().unwrap(),
            store.entries().all().unwrap(),
        )
    }

    #[test]
    fn v2_backup_restore_backup_gives_identical_bytes() {
        let dir = TempDir::new("round-trip");
        let source = filled(&dir.0.join("source.db"));
        let now = berlin("2026-03-10T09:30:00");
        let first = Backup::of(&source, &prefs(), now.to_utc())
            .unwrap()
            .to_json();

        let mut target = Store::open(dir.0.join("target.db")).unwrap();
        let backup = Backup::parse(&first).unwrap();
        assert_eq!(backup.format, Format::V2);
        assert!(backup.notices.is_empty());
        let restored = target.restore(&backup, now).unwrap();
        assert_eq!(
            (restored.accountings, restored.tasks, restored.entries),
            (2, 3, 4)
        );
        assert_eq!(rows(&target), rows(&source));
        let again = Backup::of(&target, backup.preferences.as_ref().unwrap(), now.to_utc())
            .unwrap()
            .to_json();
        assert_eq!(again, first);
    }

    #[test]
    fn failing_restore_leaves_the_database_unchanged() {
        let dir = TempDir::new("atomic");
        let source = filled(&dir.0.join("source.db"));
        let mut backup = Backup::of(&source, &prefs(), utc("2026-03-10T08:30:00Z")).unwrap();
        // The last row breaks a constraint after every delete and most inserts have run.
        let mut orphan = backup.entries[0].clone();
        orphan.id = EntryId(999);
        orphan.task_id = TaskId(999);
        backup.entries.push(orphan);

        let target_path = dir.0.join("target.db");
        let mut target = filled(&target_path);
        target
            .tasks()
            .create(&NewTask::new("Only in target", utc("2026-04-01T08:00:00Z")))
            .unwrap();
        let before = rows(&target);
        let result = target.restore(&backup, berlin("2026-04-02T10:00:00"));
        assert!(result.is_err(), "{result:?}");
        assert_eq!(rows(&target), before);

        let copy = dir
            .0
            .join("timetracker_db_before_restore_2026-04-02_100000.db");
        assert_eq!(rows(&Store::open(&copy).unwrap()), before);
    }

    #[test]
    fn safety_copy_holds_the_database_before_the_restore() {
        let dir = TempDir::new("safety");
        let source = filled(&dir.0.join("source.db"));
        let backup = Backup::of(&source, &prefs(), utc("2026-03-10T08:30:00Z")).unwrap();
        let mut target = Store::open(dir.0.join("target.db")).unwrap();
        target
            .tasks()
            .create(&NewTask::new("Before", utc("2026-04-01T08:00:00Z")))
            .unwrap();
        let before = rows(&target);
        let now = berlin("2026-04-02T10:00:00");
        let restored = target.restore(&backup, now).unwrap();
        let copy = restored.safety_copy.unwrap();
        assert_eq!(
            copy.file_name().unwrap(),
            "timetracker_db_before_restore_2026-04-02_100000.db"
        );
        assert_eq!(rows(&Store::open(&copy).unwrap()), before);
        // A second restore in the same second does not overwrite the first copy.
        assert!(target.restore(&backup, now).is_err());
        assert_eq!(rows(&Store::open(&copy).unwrap()), before);

        let mut memory = Store::open_in_memory().unwrap();
        assert_eq!(memory.restore(&backup, now).unwrap().safety_copy, None);
    }

    #[test]
    fn v1_file_reads_with_local_times_and_without_lost_links() {
        let text = r#"{
          "version": "1.0", "created_at": "2026-10-30T17:00:00.250000", "app_name": "TimeTracker",
          "data": {
            "accounting": [{"id": 3, "name": "A", "attributes": {"k": "v"}, "is_active": true}],
            "tasks": [
              {"id": 7, "name": "pause", "description": null, "is_active": true, "accounting_id": 4},
              {"id": 8, "name": "Work", "description": "d", "is_active": true, "accounting_id": 3}
            ],
            "time_entries": [
              {"id": 5, "task_id": 8, "start_time": "2026-03-29T01:30:00",
               "end_time": "2026-03-29T03:30:00", "duration_seconds": 3600, "notes": "n"},
              {"id": 6, "task_id": 7, "start_time": "2026-10-30T16:00:00", "end_time": null,
               "duration_seconds": 0, "notes": null}
            ],
            "preferences": {"language": "de", "backup_time": "9am"}
          }
        }"#;
        let backup = Backup::parse(text).unwrap();
        assert_eq!(backup.format, Format::V1);
        let created = utc("2026-10-30T16:00:00.25Z");
        assert_eq!(backup.created_at, created);
        assert_eq!(backup.tasks[0].kind, TaskKind::Pause);
        assert_eq!(
            backup.tasks[0].accounting_id, None,
            "profile 4 is not in the file"
        );
        assert_eq!(backup.tasks[1].accounting_id, Some(AccountingId(3)));
        assert!(backup.tasks.iter().all(|t| t.created_at == created));
        let e = &backup.entries[0];
        assert_eq!(e.start, utc("2026-03-29T00:30:00Z"));
        assert_eq!(e.end, Some(utc("2026-03-29T01:30:00Z")));
        assert_eq!(e.interruption, Interruption::Uninterrupted);
        assert_eq!(backup.entries[1].end, None);
        let prefs = backup.preferences.unwrap();
        assert_eq!(prefs.language, tt_core::model::LanguagePref::De);
        assert_eq!(prefs.backup_time, NaiveTime::from_hms_opt(9, 0, 0).unwrap());
        assert_eq!(backup.notices.len(), 1);

        let mut store = Store::open_in_memory().unwrap();
        let restored = store
            .restore(&Backup::parse(text).unwrap(), berlin("2026-11-01T10:00:00"))
            .unwrap();
        assert_eq!(
            (restored.accountings, restored.tasks, restored.entries),
            (1, 2, 2)
        );
        assert_eq!(
            store.entries().get(EntryId(6)).unwrap().unwrap().task_id,
            TaskId(7)
        );
    }

    #[test]
    fn unknown_versions_and_shapes_are_refused() {
        assert!(matches!(
            Backup::parse(r#"{"version": 3, "data": {}}"#),
            Err(BackupError::Version(v)) if v == "3"
        ));
        assert!(matches!(
            Backup::parse(r#"{"version": "2.0", "data": {}}"#),
            Err(BackupError::Version(_))
        ));
        assert!(matches!(
            Backup::parse(r#"{"data": {}}"#),
            Err(BackupError::Invalid(_))
        ));
        assert!(matches!(
            Backup::parse("not json"),
            Err(BackupError::Invalid(_))
        ));
        let store = Store::open_in_memory().unwrap();
        let text = Backup::of(&store, &prefs(), utc("2026-03-10T08:30:00Z"))
            .unwrap()
            .to_json()
            .replace("\"data\": {", "\"data\": {\n\"extra\": 1,");
        assert!(matches!(Backup::parse(&text), Err(BackupError::Invalid(_))));
    }

    #[test]
    fn file_names_carry_the_local_time() {
        let name = file_name(local("2026-10-30T17:00:00"));
        assert_eq!(name, "timetracker_backup_2026-10-30_170000.json");
        assert_eq!(taken_at(&name), Some(local("2026-10-30T17:00:00")));
        for other in [
            "timetracker_backup_2026-10-30_170000.json.tmp",
            "timetracker_backup_latest.json",
            "timetracker_db_before_restore_2026-10-30_170000.db",
            "notes.json",
        ] {
            assert_eq!(taken_at(other), None, "{other}");
        }
    }

    #[test]
    fn listing_is_newest_first_and_retention_keeps_the_newest() {
        let listing = [
            ("timetracker_backup_2026-03-01_093000.json", 10),
            ("readme.txt", 1),
            ("timetracker_backup_2026-03-05_093000.json", 30),
            ("timetracker_backup_2026-03-03_093000.json", 20),
        ]
        .map(|(name, size)| (name.to_owned(), size));
        let backups = backups_in(listing);
        let names: Vec<&str> = backups.iter().map(|b| b.file_name.as_str()).collect();
        assert_eq!(
            names,
            [
                "timetracker_backup_2026-03-05_093000.json",
                "timetracker_backup_2026-03-03_093000.json",
                "timetracker_backup_2026-03-01_093000.json",
            ]
        );
        assert_eq!(backups[0].size_bytes, 30);
        assert_eq!(expired(&backups, 2), &backups[2..]);
        assert_eq!(expired(&backups, 5), &[] as &[BackupInfo]);
        assert_eq!(expired(&backups, 0), &backups[1..]);
    }

    #[test]
    fn should_backup_waits_for_the_time_and_the_frequency() {
        let at = |time: &str, last: Option<&str>, days: u32| {
            let prefs = Preferences {
                backup_enabled: true,
                backup_frequency_days: days,
                last_backup_date: last.map(|d| d.parse().unwrap()),
                ..Preferences::default()
            };
            should_backup(&prefs, local(time))
        };
        assert!(!at("2026-03-10T08:59:59", None, 7));
        assert!(at("2026-03-10T09:00:00", None, 7));
        assert!(!at("2026-03-10T10:00:00", Some("2026-03-04"), 7));
        assert!(at("2026-03-10T10:00:00", Some("2026-03-03"), 7));
        assert!(!at("2026-03-10T10:00:00", Some("2026-03-12"), 7));
        let off = Preferences::default();
        assert!(!should_backup(&off, local("2026-03-10T10:00:00")));
    }

    #[test]
    fn scheduled_runs_rotate_and_record_the_date() {
        let dir = TempDir::new("scheduled");
        let store = filled(&dir.0.join("db.sqlite"));
        let mut prefs = Preferences {
            backup_enabled: true,
            backup_frequency_days: 2,
            backup_retention_count: 2,
            ..Preferences::default()
        };
        let backups = dir.0.join("backups");
        let mut created = Vec::new();
        for day in 1..=6 {
            let now = berlin(&format!("2026-03-{day:02}T09:30:00"));
            if let Some(path) = run_scheduled(&store, &mut prefs, &backups, now).unwrap() {
                created.push(path.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
        assert_eq!(created.len(), 3);
        assert_eq!(prefs.last_backup_date, NaiveDate::from_ymd_opt(2026, 3, 5));
        let kept: Vec<String> = list_backups(&backups)
            .unwrap()
            .into_iter()
            .map(|b| b.file_name)
            .collect();
        assert_eq!(kept, [created[2].clone(), created[1].clone()]);
        let newest = Backup::read(&backups.join(&created[2])).unwrap();
        assert_eq!(newest.created_at, utc("2026-03-05T08:30:00Z"));
        assert_eq!(list_backups(&dir.0.join("missing")).unwrap(), []);
    }
}
