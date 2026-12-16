use chrono::TimeDelta;
use tt_core::calendar::State;
use tt_core::model::{EntryId, Interruption, NewTask, NewTimeEntry, TaskId, TaskKind};

use super::*;

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

fn january() -> YearMonth {
    YearMonth::new(2027, 1).unwrap()
}

fn task(id: i64, name: &str, kind: TaskKind, archived: bool) -> Task {
    Task {
        id: TaskId(id),
        name: name.to_owned(),
        description: None,
        kind,
        accounting_id: None,
        created_at: at("2026-01-01T00:00:00Z"),
        archived_at: archived.then(|| at("2026-06-01T00:00:00Z")),
    }
}

fn form(period: YearMonth) -> ReportForm {
    ReportForm::new(period, &ReportSettings::default(), Lang::En)
}

#[test]
fn the_calendar_shows_the_holidays_of_the_configured_state() {
    let marks = BTreeMap::new();
    let bavaria = month_days(january(), &Calendar::new(State::BY), Lang::De, &marks);
    let epiphany = &bavaria[5];
    assert_eq!(epiphany.date, day("2027-01-06"));
    assert!(!epiphany.working);
    assert_eq!(epiphany.holiday.as_deref(), Some("Heilige Drei Könige"));

    let rhineland = month_days(january(), &Calendar::new(State::NW), Lang::De, &marks);
    assert!(rhineland[5].working, "6 January is a working day in NW");
    assert_eq!(rhineland[5].holiday, None);
    // New Year is a holiday everywhere.
    assert_eq!(rhineland[0].holiday.as_deref(), Some("Neujahr"));
}

#[test]
fn the_calendar_lays_out_weeks_from_monday() {
    let days = month_days(
        january(),
        &Calendar::new(State::NW),
        Lang::En,
        &BTreeMap::new(),
    );
    assert_eq!(days.len(), 31);
    // 1 January 2027 is a Friday, 4 January the Monday after.
    assert_eq!((days[0].column, days[0].row), (4, 0));
    assert_eq!((days[3].column, days[3].row), (0, 1));
    assert_eq!((days[30].column, days[30].row), (6, 4));
    assert!(!days[1].working, "Saturday");
    let open = Calendar {
        respect_weekends: false,
        ..Calendar::new(State::NW)
    };
    assert!(month_days(january(), &open, Lang::En, &BTreeMap::new())[1].working);
}

#[test]
fn a_click_marks_a_day_with_the_chosen_kind_and_a_second_click_clears_it() {
    let mut form = form(january());
    let monday = day("2027-01-04");
    let mut click = |kind| {
        form.toggle_day(monday, kind);
        form.time_off.get(&monday).copied()
    };
    for kind in TimeOffKind::ALL {
        assert_eq!(click(kind), Some(kind));
        assert_eq!(click(kind), None);
    }
    // Another kind replaces the mark: correcting a day takes one click, not two.
    assert_eq!(click(TimeOffKind::Vacation), Some(TimeOffKind::Vacation));
    assert_eq!(click(TimeOffKind::Sickness), Some(TimeOffKind::Sickness));
}

#[test]
fn options_carry_the_marked_kind_and_exclude_by_name() {
    let tasks = [
        task(1, "Dev", TaskKind::Work, false),
        task(2, "Urlaub", TaskKind::Vacation, false),
        task(3, "Lunch", TaskKind::Work, true),
        task(4, "LUNCH", TaskKind::Work, false),
    ];
    let mut form = form(january());
    form.time_off
        .insert(day("2027-01-05"), TimeOffKind::Vacation);
    form.time_off
        .insert(day("2027-01-07"), TimeOffKind::Sickness);
    form.time_off
        .insert(day("2027-02-01"), TimeOffKind::Vacation);
    form.set_excluded("lunch", true);
    let prefs = Preferences {
        work_hours_per_day: 7.5,
        ..Preferences::default()
    };
    let options = form.options(&tasks, &prefs);
    assert_eq!(options.excluded, BTreeSet::from([TaskId(3), TaskId(4)]));
    assert_eq!(
        options.time_off,
        [
            TimeOffDays {
                name: "Sickness".to_owned(),
                kind: TimeOffKind::Sickness,
                seconds: 27_000,
                days: vec![day("2027-01-07")],
            },
            TimeOffDays {
                name: "Urlaub".to_owned(),
                kind: TimeOffKind::Vacation,
                seconds: 27_000,
                days: vec![day("2027-01-05")],
            },
        ]
    );
    form.set_excluded("Lunch", false);
    assert!(form.options(&tasks, &prefs).excluded.is_empty());
}

fn entry(id: i64, task: i64, start: &str, end: &str) -> TimeEntry {
    let (start, end) = (at(start), at(end));
    TimeEntry {
        id: EntryId(id),
        task_id: TaskId(task),
        start,
        end: Some(end),
        duration_seconds: (end - start).num_seconds(),
        interruption: Interruption::Uninterrupted,
        notes: None,
        created_at: start,
        heartbeat_at: None,
    }
}

#[test]
fn the_excluded_list_puts_tasks_with_time_in_the_month_first() {
    let tasks = [
        task(1, "admin", TaskKind::Work, false),
        task(2, "Old", TaskKind::Work, true),
        task(3, "Gone", TaskKind::Work, true),
        task(4, "Dev", TaskKind::Work, false),
        task(5, "DEV", TaskKind::Work, true),
        task(6, "Before", TaskKind::Work, true),
    ];
    let entries = [
        entry(1, 2, "2027-01-05T08:00:00Z", "2027-01-05T09:00:00Z"),
        // 23:00 to 02:00 Berlin time into January: two of the three hours count.
        entry(2, 4, "2026-12-31T22:00:00Z", "2027-01-01T01:00:00Z"),
        entry(3, 5, "2027-01-06T08:00:00Z", "2027-01-06T08:30:00Z"),
        // Ends at the month's first instant.
        entry(4, 6, "2026-12-31T22:00:00Z", "2026-12-31T23:00:00Z"),
    ];
    let excluded = BTreeSet::from(["OLD".to_owned()]);
    let rows: Vec<(String, bool, i64)> = excludable(
        january(),
        &tasks,
        &entries,
        &excluded,
        chrono_tz::Europe::Berlin,
        at("2027-02-01T00:00:00Z"),
    )
    .into_iter()
    .map(|row| (row.name, row.excluded, row.seconds))
    .collect();
    assert_eq!(
        rows,
        [
            ("Dev".to_owned(), false, 9000),
            ("Old".to_owned(), true, 3600),
            ("admin".to_owned(), false, 0),
        ]
    );
}

#[test]
fn excluding_all_then_including_one_leaves_the_rest_excluded() {
    let tasks = [
        task(1, "Dev", TaskKind::Work, false),
        task(2, "Lunch", TaskKind::Work, false),
        task(3, "Admin", TaskKind::Work, false),
    ];
    let mut form = form(january());
    form.set_excluded("LUNCH", true);
    let names = ["Admin", "Dev", "Lunch"].map(str::to_owned);

    form.set_all_excluded(&names, true);
    form.set_excluded("Dev", false);
    let options = form.options(&tasks, &Preferences::default());
    assert_eq!(options.excluded, BTreeSet::from([TaskId(2), TaskId(3)]));

    form.set_all_excluded(&names, false);
    assert!(form.excluded.is_empty());
}

#[test]
fn the_choices_survive_the_settings_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report_settings.yaml");
    let mut form = form(january());
    form.kind = ReportKind::Detailed;
    form.lang = Lang::De;
    form.time_off
        .insert(day("2027-01-05"), TimeOffKind::Vacation);
    form.time_off.insert(day("2026-12-30"), TimeOffKind::Other);
    form.set_excluded("Pause", true);
    write_settings(&path, &form.remembered()).unwrap();

    let read = ReportForm::new(january(), &read_settings(&path), Lang::En);
    assert_eq!(read, form);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("2026-12:"), "{text}");
}

#[test]
fn a_python_or_broken_settings_file_gives_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report_settings.yaml");
    assert_eq!(read_settings(&path), ReportSettings::default());
    for text in ["history: {}\n", "", "history: [1, 2\n"] {
        std::fs::write(&path, text).unwrap();
        assert_eq!(read_settings(&path), ReportSettings::default(), "{text:?}");
    }
    std::fs::write(&path, "kind: pdf\nlanguage: fr\n").unwrap();
    let form = ReportForm::new(january(), &read_settings(&path), Lang::De);
    assert_eq!((form.kind, form.lang), (ReportKind::Excel, Lang::En));
}

#[test]
fn file_names_follow_the_python_window_and_keep_the_kinds_apart() {
    let names: Vec<String> = KINDS
        .iter()
        .map(|kind| default_file_name(*kind, january()))
        .collect();
    assert_eq!(
        names,
        [
            "report_01_2027.csv",
            "report_detailed_01_2027.csv",
            "report_01_2027.xlsx"
        ]
    );
    assert_eq!(period_label(january(), Lang::De), "Januar 2027");
    assert_eq!(
        period_label(YearMonth::new(2026, 3).unwrap(), Lang::En),
        "March 2026"
    );
}

/// The store with one Dev task tracked 8:00 to 16:00 Berlin time on 6 January 2027.
fn store_with_epiphany_work() -> Store {
    let store = Store::open_in_memory().unwrap();
    let created = at("2026-12-01T00:00:00Z");
    let dev = store.tasks().create(&NewTask::new("Dev", created)).unwrap();
    let start = at("2027-01-06T07:00:00Z");
    store
        .entries()
        .create(&NewTimeEntry {
            task_id: dev.id,
            start,
            end: Some(start + TimeDelta::hours(8)),
            duration_seconds: 8 * 3600,
            interruption: Interruption::Uninterrupted,
            notes: None,
            created_at: start,
            heartbeat_at: None,
        })
        .unwrap();
    store
}

/// The cell of `row` under the header of 6 January.
fn epiphany_cell(csv: &str, row: &str) -> String {
    let lines: Vec<Vec<&str>> = csv.lines().map(|l| l.split(';').collect()).collect();
    let column = lines[0]
        .iter()
        .position(|h| h.contains("Jan 06"))
        .expect("a column for 6 January");
    let cells = lines.iter().find(|cells| cells[0] == row).expect("the row");
    cells[column].to_owned()
}

#[test]
fn the_report_counts_holidays_of_the_configured_state() {
    let store = store_with_epiphany_work();
    let dir = tempfile::tempdir().unwrap();
    let now = at("2027-02-01T12:00:00Z");
    let mut targets = Vec::new();
    for state in [State::BY, State::NW] {
        let prefs = Preferences {
            german_state: state,
            ..Preferences::default()
        };
        let path = dir.path().join(format!("{}.csv", state.code()));
        let mut form = form(january());
        form.kind = ReportKind::Matrix;
        write_report(&store, &prefs, &form, chrono_tz::Europe::Berlin, now, &path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(
            bytes.starts_with(UTF8_BOM),
            "the window's CSV starts with a BOM"
        );
        let csv = String::from_utf8(bytes[UTF8_BOM.len()..].to_vec()).unwrap();
        targets.push((
            epiphany_cell(&csv, "Daily Target"),
            epiphany_cell(&csv, "Overtime"),
            epiphany_cell(&csv, "Day Info"),
        ));
    }
    assert_eq!(
        targets,
        [
            ("0.0".into(), "8.0".into(), "Holiday: Epiphany".into()),
            ("8.0".into(), "0.0".into(), String::new()),
        ]
    );
}

#[test]
fn the_files_are_the_report_bytes_with_a_bom_on_csv() {
    let store = store_with_epiphany_work();
    let prefs = Preferences::default();
    let rows = store
        .report_rows(january(), chrono_tz::Europe::Berlin)
        .unwrap();
    let options = ReportOptions::default();
    let data = ReportData::build(&ReportInput {
        period: january(),
        tasks: &rows.tasks,
        entries: &rows.entries,
        accountings: &rows.accountings,
        prefs: &prefs,
        options: &options,
        zone: chrono_tz::Europe::Berlin,
        now: at("2027-02-01T12:00:00Z"),
        lang: Lang::En,
    });
    for kind in [ReportKind::Matrix, ReportKind::Detailed] {
        let file = file_bytes(kind, &data).unwrap();
        assert_eq!(&file[..3], UTF8_BOM);
        assert_eq!(file[3..], kind.write(&data).unwrap()[..]);
    }
    let excel = file_bytes(ReportKind::Excel, &data).unwrap();
    assert_eq!(&excel[..2], b"PK", "an xlsx file is a zip archive");
}
