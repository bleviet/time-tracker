use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use chrono_tz::Europe::Berlin;

use super::*;
use crate::days::segments;
use crate::i18n::Lang;
use crate::model::{
    Accounting, AccountingId, EntryId, Interruption, Preferences, Task, TaskId, TaskKind,
    TimeEntry, local_to_utc,
};
use crate::regulations::{WorkRules, check_day};

fn at(text: &str) -> DateTime<Utc> {
    local_to_utc(
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap(),
        Berlin,
    )
}

fn date(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

/// A small database: tasks, profiles, and entries, built up by the test.
struct Db {
    tasks: Vec<Task>,
    entries: Vec<TimeEntry>,
    accountings: Vec<Accounting>,
    prefs: Preferences,
}

impl Db {
    fn new() -> Db {
        Db {
            tasks: Vec::new(),
            entries: Vec::new(),
            accountings: Vec::new(),
            prefs: Preferences {
                work_hours_per_day: 8.0,
                accounting_columns: vec!["Cost Center".to_owned()],
                enable_german_compliance: true,
                max_daily_hours: 10.0,
                ..Preferences::default()
            },
        }
    }

    fn profile(&mut self, name: &str, cost_center: &str) -> AccountingId {
        let id = AccountingId(self.accountings.len() as i64 + 1);
        self.accountings.push(Accounting {
            id,
            name: name.to_owned(),
            attributes: BTreeMap::from([("Cost Center".to_owned(), cost_center.to_owned())]),
            is_active: true,
            created_at: at("2026-01-01 00:00"),
        });
        id
    }

    fn task(&mut self, name: &str, kind: TaskKind, profile: Option<AccountingId>) -> TaskId {
        let id = TaskId(self.tasks.len() as i64 + 1);
        self.tasks.push(Task {
            id,
            name: name.to_owned(),
            description: None,
            kind,
            accounting_id: profile,
            created_at: at("2026-01-01 00:00"),
            archived_at: None,
        });
        id
    }

    fn entry(&mut self, task: TaskId, start: &str, end: Option<&str>, notes: &str) {
        let (start, end) = (at(start), end.map(at));
        self.entries.push(TimeEntry {
            id: EntryId(self.entries.len() as i64 + 1),
            task_id: task,
            start,
            end,
            duration_seconds: end.map_or(0, |end| (end - start).num_seconds()),
            interruption: Interruption::Uninterrupted,
            notes: (!notes.is_empty()).then(|| notes.to_owned()),
            created_at: start,
            heartbeat_at: None,
        });
    }

    fn report(&self, month: &str, options: &ReportOptions, lang: Lang) -> ReportData {
        ReportData::build(&ReportInput {
            period: month.parse().unwrap(),
            tasks: &self.tasks,
            entries: &self.entries,
            accountings: &self.accountings,
            prefs: &self.prefs,
            options,
            zone: Berlin,
            now: at("2026-06-30 12:00"),
            lang,
        })
    }
}

fn day<'d>(data: &'d ReportData, text: &str) -> &'d Day {
    data.days.iter().find(|d| d.date == date(text)).unwrap()
}

const H: i64 = 3600;

#[test]
fn excluded_work_is_listed_apart_and_never_counted() {
    let mut db = Db::new();
    let apollo = db.profile("Apollo", "CC-1");
    let dev = db.task("Dev", TaskKind::Work, Some(apollo));
    let lunch = db.task("Lunch", TaskKind::Work, Some(apollo));
    db.entry(dev, "2026-06-01 08:00", Some("2026-06-01 12:00"), "");
    db.entry(lunch, "2026-06-01 12:00", Some("2026-06-01 13:00"), "");
    let config = ReportConfig {
        excluded_tasks: vec!["LUNCH".to_owned()],
        ..ReportConfig::default()
    };
    let data = db.report("2026-06", &config.options(&db.tasks), Lang::En);
    assert_eq!(day(&data, "2026-06-01").work, 4 * H);
    assert_eq!(data.counted.len(), 1);
    assert_eq!(data.counted[0].tasks, "Dev");
    assert_eq!(data.not_counted.len(), 1);
    assert_eq!(data.not_counted[0].tasks, "Lunch");
    assert_eq!(data.not_counted[0].profile.as_ref().unwrap().name, "Apollo");
    assert_eq!(
        data.lines.len(),
        1,
        "the detailed CSV leaves out excluded tasks"
    );
    assert_eq!(data.slices.len(), 1);
    assert_eq!(data.slices[0].seconds, 4 * H);

    let without = db.report("2026-06", &ReportOptions::default(), Lang::En);
    assert_eq!(day(&without, "2026-06-01").work, 5 * H);
    assert!(without.not_counted.is_empty());
}

#[test]
fn pause_is_listed_apart_by_its_kind() {
    let mut db = Db::new();
    let admin = db.task("Admin", TaskKind::Work, None);
    let pause = db.task("Coffee", TaskKind::Pause, None);
    db.entry(admin, "2026-06-01 08:00", Some("2026-06-01 12:00"), "");
    db.entry(pause, "2026-06-01 12:00", Some("2026-06-01 12:30"), "");
    let data = db.report("2026-06", &ReportOptions::default(), Lang::En);
    assert_eq!(day(&data, "2026-06-01").total(), 4 * H);
    assert_eq!(data.counted[0].tasks, "Admin");
    assert!(data.counted[0].profile.is_none());
    assert_eq!(data.not_counted[0].tasks, "Coffee");
    assert_eq!(data.lines.len(), 2, "the detailed CSV lists breaks");
    let csv = matrix_csv(&data);
    assert!(csv.contains("\nNot included in totals above (breaks and excluded tasks)\n"));
}

#[test]
fn time_off_credits_the_target_sickness_first() {
    let mut db = Db::new();
    let sick = db.task("Krank", TaskKind::Sickness, None);
    let vacation = db.task("Urlaub", TaskKind::Vacation, None);
    let work = db.task("Dev", TaskKind::Work, None);
    // Monday: 6 h sick and 6 h vacation against an 8 h target.
    db.entry(sick, "2026-06-01 08:00", Some("2026-06-01 14:00"), "");
    db.entry(vacation, "2026-06-01 14:00", Some("2026-06-01 20:00"), "");
    // Tuesday: 4 h vacation and 5 h work.
    db.entry(vacation, "2026-06-02 08:00", Some("2026-06-02 12:00"), "");
    db.entry(work, "2026-06-02 12:00", Some("2026-06-02 17:00"), "");
    let data = db.report("2026-06", &ReportOptions::default(), Lang::En);
    let monday = day(&data, "2026-06-01");
    assert_eq!(monday.credited.get(TimeOffKind::Sickness), 6 * H);
    assert_eq!(monday.credited.get(TimeOffKind::Vacation), 2 * H);
    assert_eq!((monday.total(), monday.overtime()), (8 * H, 0));
    assert_eq!(monday.info(Lang::En), "Sickness");
    let tuesday = day(&data, "2026-06-02");
    assert_eq!((tuesday.total(), tuesday.overtime()), (9 * H, H));
    assert_eq!(tuesday.info(Lang::De), "Urlaub");
    let off: Vec<_> = data
        .counted
        .iter()
        .filter_map(|row| Some((row.time_off?, row.tasks.as_str(), row.total())))
        .collect();
    assert_eq!(
        off,
        [
            (TimeOffKind::Sickness, "Krank", 6 * H),
            (TimeOffKind::Vacation, "Urlaub", 6 * H),
        ]
    );
}

#[test]
fn time_off_on_a_day_without_target_is_flagged() {
    let mut db = Db::new();
    db.task("Vacation", TaskKind::Vacation, None);
    let config = ReportConfig {
        time_off_configs: vec![TimeOffConfig {
            task_name: "vacation".to_owned(),
            // Whit Monday (a holiday in every state), a Saturday, and a Monday.
            days: vec![date("2026-05-25"), date("2026-05-30"), date("2026-05-18")],
            daily_hours: 8.0,
        }],
        ..ReportConfig::default()
    };
    let options = config.options(&db.tasks);
    assert_eq!(options.time_off[0].kind, TimeOffKind::Vacation);
    let en = db.report("2026-05", &options, Lang::En);
    assert_eq!(
        day(&en, "2026-05-25").info(Lang::En),
        "Holiday: Whit Monday (Vacation not counted)"
    );
    assert_eq!(
        day(&en, "2026-05-30").info(Lang::En),
        "Vacation not counted"
    );
    assert_eq!(
        day(&en, "2026-05-30").info(Lang::De),
        "Urlaub nicht angerechnet"
    );
    assert_eq!(day(&en, "2026-05-18").info(Lang::En), "Vacation");
    assert_eq!(en.total(), 8 * H);
    for text in ["2026-05-25", "2026-05-30"] {
        assert_eq!(day(&en, text).total(), 0, "{text}");
        assert_eq!(day(&en, text).overtime(), 0, "{text}");
    }
}

#[test]
fn overtime_agrees_with_the_history_window_on_every_day() {
    let mut db = Db::new();
    db.prefs.respect_weekends = true;
    let p = db.profile("P", "1");
    let work = db.task("Dev", TaskKind::Work, Some(p));
    let loose = db.task("Admin", TaskKind::Work, None);
    let pause = db.task("Pause", TaskKind::Pause, None);
    let vacation = db.task("Vacation", TaskKind::Vacation, None);
    let sick = db.task("Sickness", TaskKind::Sickness, None);
    let other = db.task("Overtime off", TaskKind::TimeOff, None);
    let plan = [
        (work, "2026-03-02 08:00", "2026-03-02 17:30"),
        (pause, "2026-03-02 12:00", "2026-03-02 12:45"),
        (vacation, "2026-03-03 09:00", "2026-03-03 17:30"),
        (sick, "2026-03-04 09:00", "2026-03-04 12:00"),
        (loose, "2026-03-04 13:00", "2026-03-04 19:00"),
        (work, "2026-03-06 22:00", "2026-03-07 03:00"),
        (other, "2026-03-09 08:00", "2026-03-09 12:00"),
        (vacation, "2026-03-14 08:00", "2026-03-14 16:00"),
        (loose, "2026-03-28 22:00", "2026-03-29 04:00"),
        (work, "2026-03-31 20:00", "2026-04-01 02:00"),
    ];
    for (task, start, end) in plan {
        db.entry(task, start, Some(end), "");
    }
    let data = db.report("2026-03", &ReportOptions::default(), Lang::En);
    let rules = WorkRules::from_prefs(&db.prefs);
    let parts = segments(&db.entries, &db.tasks, Berlin, at("2026-06-30 12:00"));
    for d in &data.days {
        let history = check_day(d.date, &parts, &rules).balance;
        assert_eq!(d.overtime(), history.overtime(), "{}", d.date);
        assert_eq!(d.total(), d.target + d.overtime(), "{}", d.date);
    }
    assert!(data.has_other_time_off());
    // The night of 31 March counts 4 h in March; the rest belongs to April.
    assert_eq!(day(&data, "2026-03-31").work, 4 * H);
}

#[test]
fn slices_follow_the_first_task_with_time() {
    let mut db = Db::new();
    let vacation = db.task("Vacation", TaskKind::Vacation, None);
    let b = db.profile("B", "2");
    let a = db.profile("A", "1");
    let on_b = db.task("On B", TaskKind::Work, Some(b));
    let on_a = db.task("On A", TaskKind::Work, Some(a));
    db.entry(on_a, "2026-06-01 08:00", Some("2026-06-01 10:00"), "");
    db.entry(on_b, "2026-06-01 10:00", Some("2026-06-01 11:00"), "");
    db.entry(vacation, "2026-06-02 08:00", Some("2026-06-02 18:00"), "");
    let data = db.report("2026-06", &ReportOptions::default(), Lang::En);
    let labels: Vec<String> = data.slices.iter().map(|s| s.label.text(Lang::En)).collect();
    assert_eq!(labels, ["Vacation", "B", "A"]);
    assert_eq!(data.slices[0].seconds, 8 * H, "credited, not recorded");
    let rows: Vec<&str> = data.counted.iter().map(|r| r.tasks.as_str()).collect();
    assert_eq!(rows, ["On A", "On B", "Vacation"], "profile rows by name");
}

#[test]
fn archived_tasks_count_and_are_named_only_with_time() {
    let mut db = Db::new();
    let p = db.profile("P", "1");
    let old = db.task("Old", TaskKind::Work, Some(p));
    let gone = db.task("Gone", TaskKind::Work, Some(p));
    let idle = db.task("Idle", TaskKind::Work, Some(p));
    for id in [old, gone] {
        db.tasks[id.0 as usize - 1].archived_at = Some(at("2026-05-01 00:00"));
    }
    db.entry(old, "2026-06-01 08:00", Some("2026-06-01 09:00"), "");
    let data = db.report("2026-06", &ReportOptions::default(), Lang::En);
    assert_eq!(data.counted[0].tasks, "Idle, Old");
    assert_eq!(data.total(), H);
    let _ = idle;
}

#[test]
fn a_running_entry_counts_up_to_now() {
    let mut db = Db::new();
    let work = db.task("Dev", TaskKind::Work, None);
    db.entry(work, "2026-06-30 09:00", None, "");
    db.entries[0].duration_seconds = 60;
    let data = db.report("2026-06", &ReportOptions::default(), Lang::En);
    assert_eq!(day(&data, "2026-06-30").work, 3 * H);
    assert!(detailed_csv(&data).contains(r#""03:00:00","3.0""#));
}

#[test]
fn detailed_csv_quotes_by_rfc_4180() {
    let mut db = Db::new();
    db.prefs.accounting_columns = vec!["Cost, Center".to_owned(), "Code".to_owned()];
    let p = db.profile("P \"1\"", "CC");
    let work = db.task("Dev", TaskKind::Work, Some(p));
    db.entry(
        work,
        "2026-06-01 08:00",
        Some("2026-06-01 08:20"),
        "Fixed \"login\", then\nleft",
    );
    let text = detailed_csv(&db.report("2026-06", &ReportOptions::default(), Lang::En));
    assert_eq!(
        text,
        "Accounting Profile,\"Cost, Center\",Code,Task,Start Date,Duration,Hours,Notes\n\
         \"P \"\"1\"\"\",\"\",\"\",\"Dev\",\"2026-06-01 08:00:00\",\"00:20:00\",\"0.33\",\
         \"Fixed \"\"login\"\", then\nleft\"\n\
         Total,,,,,,0.33,"
    );
}

#[test]
fn matrix_csv_quotes_like_python() {
    let mut db = Db::new();
    let p = db.profile("A;B", "x\"y");
    let work = db.task("Dev", TaskKind::Work, Some(p));
    db.entry(work, "2026-06-01 08:00", Some("2026-06-01 09:00"), "");
    let text = matrix_csv(&db.report("2026-06", &ReportOptions::default(), Lang::De));
    let row = text.lines().nth(2).unwrap();
    assert!(row.starts_with("Dev;\"A;B\";\"x\"\"y\";1,0;"), "{row}");
    assert!(text.ends_with('\n'));
}

#[test]
fn an_empty_month_writes_every_report() {
    let db = Db::new();
    let data = db.report("2026-02", &ReportOptions::default(), Lang::De);
    assert!(data.counted.is_empty() && data.not_counted.is_empty() && data.slices.is_empty());
    assert_eq!(data.days.len(), 28);
    for kind in ReportKind::ALL {
        let bytes = kind.write(&data).unwrap();
        assert!(!bytes.is_empty(), "{kind:?}");
    }
    assert!(detailed_csv(&data).ends_with("\nTotal,,,,,0.0,"));
    let matrix = matrix_csv(&data);
    assert!(matrix.contains("\nGesamtarbeit;;;0,0;;"), "{matrix}");
    assert!(!matrix.contains("Regelverstöße"));
}

#[test]
fn compliance_notes_flag_working_time_only() {
    let mut db = Db::new();
    let work = db.task("Dev", TaskKind::Work, None);
    let vacation = db.task("Vacation", TaskKind::Vacation, None);
    db.entry(work, "2026-06-01 07:00", Some("2026-06-01 17:30"), "");
    db.entry(work, "2026-06-02 07:00", Some("2026-06-02 15:00"), "");
    db.entry(vacation, "2026-06-02 15:00", Some("2026-06-02 19:00"), "");
    let data = db.report("2026-06", &ReportOptions::default(), Lang::En);
    assert!(day(&data, "2026-06-01").over_limit);
    assert!(!day(&data, "2026-06-02").over_limit);
    let notes = matrix_csv(&data)
        .lines()
        .find(|l| l.starts_with("Compliance Notes"))
        .unwrap()
        .to_owned();
    assert_eq!(notes.matches("> 10.0h!").count(), 1);
}

#[test]
fn report_kinds_round_trip() {
    let codes: BTreeSet<&str> = ReportKind::ALL.iter().map(|k| k.code()).collect();
    assert_eq!(codes.len(), 3);
    for kind in ReportKind::ALL {
        assert_eq!(ReportKind::from_code(kind.code()), Some(kind));
    }
    assert_eq!(ReportKind::Excel.extension(), "xlsx");
    assert_eq!(ReportKind::from_code("pdf"), None);
}
