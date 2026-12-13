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
fn the_list_shows_when_and_how_big() {
    let taken: NaiveDateTime = "2026-10-30T17:00:00".parse().unwrap();
    let backups = [BackupInfo {
        file_name: backup::file_name(taken),
        taken_at: taken,
        size_bytes: 12_595,
    }];
    assert_eq!(
        list_rows(&backups, Lang::En),
        ["2026-10-30 17:00:00 (12.3 KB)"]
    );
    assert_eq!(
        list_rows(&backups, Lang::De),
        ["30.10.2026 17:00:00 (12,3 KB)"]
    );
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
