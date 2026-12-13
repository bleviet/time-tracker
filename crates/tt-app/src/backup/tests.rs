use chrono::NaiveDateTime;

use super::*;

#[test]
fn sizes_read_as_the_python_dialog_wrote_them() {
    assert_eq!(size_text(0, Lang::En), "0.0 B");
    assert_eq!(size_text(1023, Lang::En), "1023.0 B");
    assert_eq!(size_text(1536, Lang::En), "1.5 KB");
    assert_eq!(size_text(1536, Lang::De), "1,5 KB");
    assert_eq!(size_text(5 * 1024 * 1024, Lang::En), "5.0 MB");
}

#[test]
fn the_list_shows_when_how_big_and_which_app() {
    let taken: NaiveDateTime = "2026-10-30T17:00:00".parse().unwrap();
    let info = BackupInfo {
        file_name: backup::file_name(taken),
        taken_at: taken,
        size_bytes: 12_595,
    };
    let own = Listed {
        path: PathBuf::from("/own").join(&info.file_name),
        info: info.clone(),
        python: false,
    };
    let python = Listed {
        path: PathBuf::from("/python").join(&info.file_name),
        info,
        python: true,
    };
    assert_eq!(
        list_rows(&[own.clone(), python.clone()], Lang::En),
        [
            "2026-10-30 17:00:00 (12.3 KB)",
            "2026-10-30 17:00:00 (12.3 KB, previous Time Tracker)"
        ]
    );
    assert_eq!(
        list_rows(&[own, python], Lang::De),
        [
            "30.10.2026 17:00:00 (12,3 KB)",
            "30.10.2026 17:00:00 (12,3 KB, bisheriger Time Tracker)"
        ]
    );
}

#[test]
fn the_apps_backups_come_first_then_the_python_apps() {
    let dir = tempfile::tempdir().unwrap();
    let own = dir.path().join("own");
    let python = dir.path().join("python");
    for (folder, stamp) in [
        (&own, "2026-12-01_120000"),
        (&own, "2026-12-02_120000"),
        (&python, "2026-06-01_120000"),
    ] {
        std::fs::create_dir_all(folder).unwrap();
        let name = format!("timetracker_backup_{stamp}.json");
        std::fs::write(folder.join(name), "{}").unwrap();
    }
    std::fs::write(python.join("notes.txt"), "not a backup").unwrap();

    let rows = listed(&own, &python);
    let shown: Vec<(&str, bool)> = rows
        .iter()
        .map(|r| (r.info.file_name.as_str(), r.python))
        .collect();
    assert_eq!(
        shown,
        [
            ("timetracker_backup_2026-12-02_120000.json", false),
            ("timetracker_backup_2026-12-01_120000.json", false),
            ("timetracker_backup_2026-06-01_120000.json", true),
        ]
    );
    assert_eq!(rows[2].path, python.join(&rows[2].info.file_name));
    assert_eq!(listed(&own, &own).len(), 2, "one folder is listed once");
    assert!(listed(&dir.path().join("none"), &python)[0].python);
}

#[test]
fn the_python_backup_folder_comes_from_its_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let paths = DataPaths {
        data_dir: dir.path().to_owned(),
        config_dir: dir.path().to_owned(),
    };
    assert_eq!(python_dir(&paths), dir.path().join("backups"));
    let custom = dir.path().join("elsewhere");
    let prefs = serde_json::json!({ "backup_directory": custom });
    std::fs::write(paths.python().preferences, prefs.to_string()).unwrap();
    assert_eq!(python_dir(&paths), custom);
}

#[test]
fn the_restore_message_counts_rows_and_names_the_safety_copy() {
    let restored = backup::Restored {
        accountings: 4,
        tasks: 10,
        entries: 113,
        safety_copy: Some(PathBuf::from("/data/timetracker_db_before_restore_x.db")),
    };
    let text = restored_text(&restored, Lang::En);
    for part in [
        "Accounting profiles: 4",
        "Tasks: 10",
        "Time entries: 113",
        "/data/timetracker_db_before_restore_x.db",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
    let without = backup::Restored {
        safety_copy: None,
        ..restored
    };
    assert!(!restored_text(&without, Lang::De).contains("before_restore"));
}
