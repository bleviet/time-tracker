//! `tt-cli backup`: write, restore, and list backup files. The clock is the system clock read
//! in `Europe/Berlin`, the zone of the stored data.

use std::fmt::Write;
use std::path::Path;
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use tt_core::model::Preferences;
use tt_store::backup::{self, Backup, Format};
use tt_store::{LEGACY_ZONE, Store, prefs};

pub const USAGE: &str =
    "tt-cli backup create <database> <folder>   (migrates the database in place)
  tt-cli backup restore <file> <database>   (replaces every row; writes user_prefs.json beside it)
  tt-cli backup list <folder>";

pub fn run(args: &[String]) -> Result<String, String> {
    let result = match args {
        [command, db, dir] if command == "create" => create(Path::new(db), Path::new(dir)),
        [command, file, db] if command == "restore" => restore(Path::new(file), Path::new(db)),
        [command, dir] if command == "list" => list(Path::new(dir)),
        _ => return Err(format!("usage:\n  {USAGE}")),
    };
    result.map_err(|e| e.to_string())
}

type Outcome<T> = Result<T, Box<dyn std::error::Error>>;

fn create(db: &Path, dir: &Path) -> Outcome<String> {
    let store = Store::open(db)?;
    let prefs_path = db.with_file_name(tt_os::PREFERENCES_FILE);
    let prefs = if prefs_path.is_file() {
        prefs::load(&prefs_path)?.prefs
    } else {
        Preferences::default()
    };
    let now = DateTime::<Utc>::from(SystemTime::now()).with_timezone(&LEGACY_ZONE);
    let path = backup::create_backup(&store, &prefs, dir, now)?;
    Ok(format!("backup\t{}\n", path.display()))
}

fn restore(file: &Path, db: &Path) -> Outcome<String> {
    let backup = Backup::read(file)?;
    let mut store = Store::open(db)?;
    let now = DateTime::<Utc>::from(SystemTime::now()).with_timezone(&LEGACY_ZONE);
    let restored = store.restore(&backup, now)?;
    let mut out = String::new();
    let format = match backup.format {
        Format::V1 => "v1",
        Format::V2 => "v2",
    };
    writeln!(out, "format\t{format}")?;
    writeln!(out, "accounting\t{}", restored.accountings)?;
    writeln!(out, "tasks\t{}", restored.tasks)?;
    writeln!(out, "time_entries\t{}", restored.entries)?;
    if let Some(copy) = &restored.safety_copy {
        writeln!(out, "safety_copy\t{}", copy.display())?;
    }
    if let Some(prefs) = &backup.preferences {
        let prefs_path = db.with_file_name(tt_os::PREFERENCES_FILE);
        prefs::save(&prefs_path, prefs)?;
        writeln!(
            out,
            "preferences\t{}, {} notices",
            prefs_path.display(),
            backup.notices.len()
        )?;
    }
    Ok(out)
}

fn list(dir: &Path) -> Outcome<String> {
    let mut out = String::new();
    for b in backup::list_backups(dir)? {
        writeln!(out, "{}\t{}\t{}", b.taken_at, b.size_bytes, b.file_name)?;
    }
    Ok(out)
}
