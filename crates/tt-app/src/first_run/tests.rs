//! The first start on the golden inputs, in temp folders laid out as the Windows and Linux
//! data folders (`DataPaths::resolve` with a fake environment).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use rusqlite::{Connection, OpenFlags};
use tempfile::TempDir;
use tt_core::calendar::State;
use tt_core::model::{LanguagePref, NewTask, Preferences};
use tt_golden::Golden;
use tt_os::Os;

use super::*;

/// A temp home with the Python app's files where `os` keeps them.
struct Home {
    _dir: TempDir,
    os: Os,
    paths: DataPaths,
}

fn home(os: Os, database: &str) -> Home {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_owned();
    let env = move |key: &str| match (os, key) {
        (Os::Windows, "APPDATA") => Some(OsString::from(root.join("AppData").join("Roaming"))),
        (Os::Linux, "HOME") => Some(OsString::from(root.join("home"))),
        _ => None,
    };
    let paths = DataPaths::resolve(os, env).unwrap();
    let python = paths.python();
    let golden = Golden::repo();
    fs::create_dir_all(&paths.data_dir).unwrap();
    fs::create_dir_all(&paths.config_dir).unwrap();
    fs::copy(golden.input(database), &python.database).unwrap();
    match os {
        Os::Windows => {
            let mut prefs: serde_json::Map<String, serde_json::Value> =
                serde_json::from_slice(&fs::read(golden.input("user_prefs.json")).unwrap())
                    .unwrap();
            prefs.insert("language".into(), "de".into());
            prefs.insert(
                "backup_directory".into(),
                python.backups_dir.to_string_lossy().into_owned().into(),
            );
            prefs.insert("last_backup_date".into(), "2026-01-05".into());
            fs::write(&python.preferences, serde_json::to_vec(&prefs).unwrap()).unwrap();
        }
        _ => {
            fs::write(&python.preferences, r#"{"language": "de"}"#).unwrap();
            fs::write(
                &python.settings_yaml,
                "german_state: NW\nwork_hours_per_day: 7.8\n",
            )
            .unwrap();
        }
    }
    fs::write(&python.report_settings_yaml, "history: {}\n").unwrap();
    fs::create_dir_all(&python.backups_dir).unwrap();
    fs::write(
        python
            .backups_dir
            .join("timetracker_backup_2026-01-05_120000.json"),
        "{}",
    )
    .unwrap();
    Home {
        _dir: dir,
        os,
        paths,
    }
}

/// Every file of the Python app's folders, outside the app's own folder, with its bytes.
fn python_files(paths: &DataPaths) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(dir: &Path, skip: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.starts_with(skip) {
                continue;
            }
            if path.is_dir() {
                walk(&path, skip, out);
            } else {
                out.insert(path.clone(), fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(&paths.data_dir, &paths.app_dir(), &mut out);
    walk(&paths.config_dir, &paths.app_dir(), &mut out);
    out
}

fn own_files(paths: &DataPaths) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(paths.app_dir())
        .map(|entries| {
            entries
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Row counts of the Python database, read without writing it.
fn python_counts(path: &Path) -> [usize; 3] {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    ["accounting", "tasks", "time_entries"].map(|table| {
        conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get::<_, i64>(0)
        })
        .map_or(0, |n| n as usize)
    })
}

fn own_counts(path: &Path) -> [usize; 3] {
    let store = Store::open(path).unwrap();
    [
        store.accountings().all().unwrap().len(),
        store.tasks().all().unwrap().len(),
        store.entries().all().unwrap().len(),
    ]
}

#[test]
fn the_golden_databases_import_into_windows_and_linux_folders() {
    for os in [Os::Windows, Os::Linux] {
        for database in ["seed.sqlite", "legacy_v1.sqlite"] {
            let case = format!("{os:?} {database}");
            let home = home(os, database);
            let paths = &home.paths;
            let before = python_files(paths);
            assert!(!paths.app_dir().exists(), "{case}");

            let imported = prepare(paths).unwrap().expect("an import");

            assert_eq!(
                python_files(paths),
                before,
                "{case}: Python files unchanged"
            );
            assert_eq!(
                own_files(paths),
                ["report_settings.yaml", "timetracker.db", "user_prefs.json"],
                "{case}: nothing half done left"
            );
            assert_eq!(
                own_counts(&paths.database()),
                python_counts(&paths.python().database),
                "{case}"
            );
            assert_eq!(imported.folder, paths.app_dir());
            assert_eq!(imported.notices, []);
            let seed = database == "seed.sqlite";
            let expected_kinds: Vec<(&str, TaskKind)> = if seed {
                vec![("Bildungsurlaub", TaskKind::Vacation)]
            } else {
                vec![]
            };
            let kinds: Vec<(&str, TaskKind)> = imported
                .kinds_to_confirm
                .iter()
                .map(|q| (q.name.as_str(), q.suggested))
                .collect();
            assert_eq!(kinds, expected_kinds, "{case}");
            assert_eq!(imported.python_running_since.is_some(), seed, "{case}");

            let prefs = prefs::load(&paths.preferences()).unwrap();
            assert_eq!(prefs.notices, []);
            assert_eq!(prefs.prefs.language, LanguagePref::De, "{case}");
            assert_eq!(prefs.prefs.backup_directory, None, "{case}");
            assert_eq!(prefs.prefs.last_backup_date, None, "{case}");
            if home.os == Os::Linux {
                assert_eq!(prefs.prefs.german_state, State::NW, "{case}: YAML merged");
                assert_eq!(prefs.prefs.work_hours_per_day, 7.8, "{case}");
            }
            assert_eq!(
                fs::read(paths.report_settings()).unwrap(),
                b"history: {}\n",
                "{case}"
            );
        }
    }
}

#[test]
fn the_second_start_imports_nothing_and_keeps_the_apps_data() {
    let home = home(Os::Windows, "seed.sqlite");
    let paths = &home.paths;
    prepare(paths).unwrap().expect("an import");
    let store = Store::open(paths.database()).unwrap();
    let created = NaiveDate::from_ymd_opt(2026, 12, 1)
        .unwrap()
        .and_hms_opt(9, 0, 0)
        .unwrap()
        .and_utc();
    store
        .tasks()
        .create(&NewTask::new("Made in this app", created))
        .unwrap();
    drop(store);
    let mine = Preferences {
        work_hours_per_day: 6.0,
        ..prefs::load(&paths.preferences()).unwrap().prefs
    };
    prefs::save(&paths.preferences(), &mine).unwrap();
    let before = python_files(paths);

    assert_eq!(prepare(paths).unwrap(), None);

    let store = Store::open(paths.database()).unwrap();
    assert!(
        store
            .tasks()
            .find_by_name("Made in this app")
            .unwrap()
            .is_some()
    );
    assert_eq!(prefs::load(&paths.preferences()).unwrap().prefs, mine);
    assert_eq!(python_files(paths), before);
}

#[test]
fn without_python_data_nothing_is_imported_or_created() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_owned();
    let paths =
        DataPaths::resolve(Os::Linux, move |_| Some(root.clone().into_os_string())).unwrap();
    assert_eq!(prepare(&paths).unwrap(), None);
    assert!(!paths.app_dir().exists());
}

#[test]
fn a_failed_migration_leaves_no_database_and_the_python_files_as_they_were() {
    let home = home(Os::Windows, "seed.sqlite");
    let paths = &home.paths;
    let python = paths.python();
    let conn = Connection::open(&python.database).unwrap();
    conn.execute(
        "UPDATE time_entries SET start_time = 'not a time' \
         WHERE id = (SELECT max(id) FROM time_entries)",
        [],
    )
    .unwrap();
    drop(conn);
    let before = python_files(paths);

    let error = prepare(paths).unwrap_err();

    assert!(
        matches!(error, ImportError::Store(StoreError::BadValue { .. })),
        "{error:?}"
    );
    assert_eq!(python_files(paths), before);
    assert_eq!(own_files(paths), Vec::<String>::new());
}

#[test]
fn a_failure_after_the_migration_leaves_no_database_and_the_next_start_imports() {
    let home = home(Os::Linux, "seed.sqlite");
    let paths = &home.paths;
    // Saving the preferences fails: their path is a folder.
    fs::create_dir_all(paths.preferences()).unwrap();
    let before = python_files(paths);

    let error = prepare(paths).unwrap_err();

    assert!(matches!(error, ImportError::Io(_)), "{error:?}");
    assert_eq!(python_files(paths), before);
    assert!(!paths.database().exists());
    assert!(
        own_files(paths)
            .iter()
            .all(|name| !name.starts_with("timetracker.db")),
        "{:?}",
        own_files(paths)
    );

    fs::remove_dir(paths.preferences()).unwrap();
    assert!(prepare(paths).unwrap().is_some());
    assert_eq!(python_files(paths), before);
    assert_eq!(
        own_counts(&paths.database()),
        python_counts(&paths.python().database)
    );
}

#[test]
fn what_an_interrupted_start_left_does_not_spoil_the_next() {
    let home = home(Os::Windows, "seed.sqlite");
    let paths = &home.paths;
    fs::create_dir_all(paths.app_dir()).unwrap();
    let partial = with_suffix(&paths.database(), ".import");
    fs::write(&partial, "half a database").unwrap();
    fs::write(with_suffix(&partial, "-journal"), "a stale journal").unwrap();
    fs::write(with_suffix(&paths.report_settings(), ".tmp"), "half").unwrap();

    prepare(paths).unwrap().expect("an import");

    assert_eq!(
        own_counts(&paths.database()),
        python_counts(&paths.python().database)
    );
    assert!(!partial.exists());
    assert!(!with_suffix(&partial, "-journal").exists());
}

#[test]
fn a_journal_a_crash_left_is_not_rolled_into_the_next_copy() {
    let home = home(Os::Linux, "seed.sqlite");
    let paths = &home.paths;
    fs::create_dir_all(paths.app_dir()).unwrap();
    let partial = with_suffix(&paths.database(), ".import");
    // A crash in the middle of a write: the file holds changed pages, the journal the old ones.
    let crashed = home._dir.path().join("crashed.db");
    fs::copy(&paths.python().database, &crashed).unwrap();
    let writer = Connection::open(&crashed).unwrap();
    writer
        .execute_batch(
            "PRAGMA cache_size = 1; BEGIN; \
             UPDATE time_entries SET notes = hex(randomblob(400)); \
             UPDATE tasks SET name = hex(randomblob(40));",
        )
        .unwrap();
    fs::copy(&crashed, &partial).unwrap();
    fs::copy(
        with_suffix(&crashed, "-journal"),
        with_suffix(&partial, "-journal"),
    )
    .unwrap();
    drop(writer);

    prepare(paths).unwrap().expect("an import");

    let store = Store::open(paths.database()).unwrap();
    assert!(
        store
            .tasks()
            .find_by_name("Bildungsurlaub")
            .unwrap()
            .is_some()
    );
    assert_eq!(
        own_counts(&paths.database()),
        python_counts(&paths.python().database)
    );
    let notes: Vec<Option<String>> = store
        .entries()
        .all()
        .unwrap()
        .into_iter()
        .map(|e| e.notes)
        .collect();
    assert!(
        notes
            .iter()
            .all(|n| n.as_ref().is_none_or(|n| n.len() < 400))
    );
}

#[test]
fn the_notice_names_the_folder_and_says_who_tracks() {
    let mut imported = Imported {
        folder: PathBuf::from("/data/rust"),
        kinds_to_confirm: Vec::new(),
        python_running_since: None,
        notices: Vec::new(),
    };
    let zone = tt_store::LEGACY_ZONE;
    let quiet = notice_text(&imported, zone, Lang::En);
    assert!(quiet.contains("/data/rust"), "{quiet}");
    assert!(quiet.contains("unchanged"), "{quiet}");
    assert!(
        quiet.contains(tr(Lang::En, "first_run.quit_python")),
        "{quiet}"
    );

    imported.python_running_since = Some("2026-06-28T07:30:00Z".parse().unwrap());
    imported.notices.push(PrefsNotice::InvalidField {
        field: "font_scale".into(),
        value: 5.0.into(),
    });
    let busy = notice_text(&imported, zone, Lang::De);
    assert!(busy.contains("28.06.2026 09:30"), "{busy}");
    assert!(
        !busy.contains(tr(Lang::De, "first_run.quit_python")),
        "{busy}"
    );
    assert!(busy.contains("font_scale"), "{busy}");
    assert!(notice_text(&imported, zone, Lang::En).contains("2026-06-28 09:30"));

    let error = ImportError::Io(io::Error::other("disk full"));
    assert!(failed_text(&error, Lang::En).contains("disk full"));
}

#[test]
fn every_first_run_text_exists_in_both_languages() {
    for key in [
        "first_run.copied",
        "first_run.failed",
        "first_run.kind_question",
        "first_run.kind_title",
        "first_run.python_running",
        "first_run.quit_python",
        "first_run.title",
    ] {
        for lang in [Lang::En, Lang::De] {
            assert_ne!(tr(lang, key), key, "{key} in {lang:?}");
        }
    }
}
