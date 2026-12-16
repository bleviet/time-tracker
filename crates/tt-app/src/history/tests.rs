//! The window's view model and its changes. The golden fixtures drive the main cases: what
//! the window shows for every day of the `regulations/` months, and what each case of
//! `history/` asks and writes when it runs through [`Model`] as the window runs it.

use std::path::{Path, PathBuf};

use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeDelta, Utc};
use chrono_tz::Europe::Berlin;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value, json};
use tt_core::history::{DayStatus, HistoryContext, PromptKind};
use tt_core::i18n::Lang;
use tt_core::model::{EntryId, NewTask, Preferences, TaskId, local_to_utc};
use tt_core::reports::TimeOffKind;
use tt_core::timer::{Event, TimerRules};
use tt_golden::Golden;
use tt_golden::history::next_absence;
use tt_store::{LEGACY_ZONE, Store, prefs};

use super::*;

fn date(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn utc(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

/// A migrated copy of the seed database with the fixtures' preferences and clock.
struct Seed {
    _dir: tempfile::TempDir,
    path: PathBuf,
    store: Store,
    ctx: HistoryContext,
}

fn seed(lang: Lang) -> Seed {
    let golden = Golden::repo();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("seed.sqlite");
    std::fs::copy(golden.input("seed.sqlite"), &path).unwrap();
    let store = Store::open(&path).unwrap();
    let prefs = prefs::load(&golden.input("user_prefs.json")).unwrap().prefs;
    let scenario: Value =
        serde_json::from_slice(&std::fs::read(golden.input("scenario.json")).unwrap()).unwrap();
    let now = NaiveDateTime::parse_from_str(scenario["now"].as_str().unwrap(), "%Y-%m-%dT%H:%M:%S")
        .unwrap();
    Seed {
        _dir: dir,
        path,
        store,
        ctx: context(&prefs, LEGACY_ZONE, local_to_utc(now, LEGACY_ZONE), lang),
    }
}

fn fixture(rel: &str) -> Value {
    Golden::repo()
        .fixture(rel)
        .unwrap_or_else(|| panic!("{rel} exists"))
        .json()
}

#[test]
fn every_day_of_the_regulations_months_shows_its_fixture() {
    let seed = seed(Lang::En);
    let today = seed.ctx.now.with_timezone(&seed.ctx.zone).date_naive();
    let fixtures = Golden::repo().fixtures("regulations");
    assert_eq!(fixtures.len(), 3);
    for fixture in fixtures {
        let month = fixture
            .rel
            .strip_prefix("regulations/daily_")
            .and_then(|rest| rest.strip_suffix(".json"))
            .unwrap();
        let model = Model::open(date(&format!("{month}-01")), &seed.store, &seed.ctx).unwrap();
        let grid = month_grid(model.first(), model.views(), today);
        let expected = fixture.json();
        let days = expected.as_object().unwrap();
        assert_eq!(model.views().len(), days.len(), "{month}");
        for (day, want) in days {
            let day = date(day);
            let view = model.views().iter().find(|v| v.date == day).unwrap();
            let panel = day_panel(view, Lang::En);
            let cell = grid.iter().find(|c| c.date == day).unwrap();
            let shown = json!({
                "weekday": &panel.title[..3],
                "status": cell.status.code(),
                "holiday": cell.holiday,
                "entries": panel.rows.iter()
                    .map(|r| json!([r.task, r.start, r.end, r.duration, r.notes]))
                    .collect::<Vec<_>>(),
                "summary": panel.summary,
                "total": panel.total,
                "overtime": panel.overtime,
                "limit_exceeded": panel.over_limit,
                "violations": panel.warnings,
            });
            let mut want = want.as_object().unwrap().clone();
            let marked = want.remove("calendar_violations").unwrap();
            assert_eq!(shown, Value::Object(want), "{day}");
            assert!(cell.in_month);
            assert_eq!(
                cell.warning,
                !marked.as_array().unwrap().is_empty(),
                "{day} warning mark"
            );
        }
    }
}

/// Every row of `tasks` and `time_entries`, read through a second connection as the golden
/// harness reads them.
fn rows(path: &Path) -> Value {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    tt_golden::sqlite::tables(&conn).unwrap()
}

/// Rows added and removed per table, as the fixtures list them.
fn changes(before: &Value, after: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    for table in ["tasks", "time_entries"] {
        let (old, new) = (
            before[table].as_array().unwrap(),
            after[table].as_array().unwrap(),
        );
        let added: Vec<&Value> = new.iter().filter(|r| !old.contains(r)).collect();
        let removed: Vec<&Value> = old.iter().filter(|r| !new.contains(r)).collect();
        out.insert(format!("{table}_added"), json!(added));
        out.insert(format!("{table}_removed"), json!(removed));
    }
    out
}

/// The prompts as the fixtures record message boxes.
fn shown(prompt: &Prompt) -> Value {
    json!({"box": prompt.kind.code(), "title": prompt.title, "text": prompt.text})
}

fn recorded(messages: &Value) -> Vec<Value> {
    messages
        .as_array()
        .unwrap()
        .iter()
        .map(|m| json!({"box": m["box"], "title": m["title"], "text": m["text"]}))
        .collect()
}

/// Answers every question with `yes` until the change applies or stops, and returns the
/// prompts shown and the last reply.
fn settle(model: &mut Model, seed: &mut Seed, mut reply: Reply, yes: bool) -> (Vec<Value>, Reply) {
    let mut prompts = Vec::new();
    loop {
        match reply {
            Reply::Ask(prompt) => {
                prompts.push(shown(&prompt));
                reply = model.answer(yes, &mut seed.store, &seed.ctx).unwrap();
            }
            Reply::Message(prompt) => {
                prompts.push(shown(&prompt));
                return (prompts, Reply::Nothing);
            }
            other => return (prompts, other),
        }
    }
}

#[test]
fn manual_entries_ask_and_write_what_the_history_fixture_says() {
    let mut seed = seed(Lang::En);
    let mut model = Model::open(date("2026-03-01"), &seed.store, &seed.ctx).unwrap();
    let cases = fixture("history/manual_entry.json");
    for result in cases.as_array().unwrap() {
        let case = &result["case"];
        let text = |key: &str| case[key].as_str().unwrap_or_default().to_owned();
        let form = Form {
            task: text("task"),
            date: text("date"),
            start: text("start"),
            end: text("end"),
            notes: text("notes"),
        };
        let entry = form.parse(Lang::En).unwrap();
        let yes = case["confirm_new_task"].as_bool().unwrap_or(true);
        let before = rows(&seed.path);
        let reply = model
            .change(Change::Add(entry.clone()), &mut seed.store, &seed.ctx)
            .unwrap();
        let (prompts, last) = settle(&mut model, &mut seed, reply, yes);
        let name = case["name"].as_str().unwrap();
        assert_eq!(prompts, recorded(&result["messages"]), "{name}");
        let mut want = result.as_object().unwrap().clone();
        want.retain(|key, _| key.ends_with("_added") || key.ends_with("_removed"));
        assert_eq!(changes(&before, &rows(&seed.path)), want, "{name}");
        let wrote = !want["time_entries_added"].as_array().unwrap().is_empty();
        assert_eq!(last == Reply::Saved, wrote, "{name}: {last:?}");
        if wrote {
            assert_eq!(model.selected(), entry.date, "{name} shows the entry's day");
            assert!(model.can_undo());
        }
    }
}

#[test]
fn day_status_steps_ask_write_and_color_what_the_history_fixture_says() {
    let mut seed = seed(Lang::En);
    let mut model = Model::open(date("2026-03-01"), &seed.store, &seed.ctx).unwrap();
    let steps = fixture("history/day_status.json");
    for (i, result) in steps.as_array().unwrap().iter().enumerate() {
        let step = &result["step"];
        let before = rows(&seed.path);
        let (prompts, day) = match step["action"].as_str().unwrap() {
            "cycle" => {
                let day = date(step["date"].as_str().unwrap());
                let yes = step["answer"].as_str() != Some("no");
                model.select(day, &seed.store, &seed.ctx).unwrap();
                let next = next_absence(model.selected_view().unwrap().status);
                let reply = model
                    .change(Change::SetStatus(day, next), &mut seed.store, &seed.ctx)
                    .unwrap();
                (settle(&mut model, &mut seed, reply, yes).0, day)
            }
            "undo" => {
                let reply = model.undo(&mut seed.store, &seed.ctx).unwrap();
                assert_eq!(reply, Reply::Changed);
                (Vec::new(), model.selected())
            }
            other => panic!("unknown action {other}"),
        };
        assert_eq!(prompts, recorded(&result["messages"]), "step {i}");
        let mut want = result.as_object().unwrap().clone();
        want.retain(|key, _| key.ends_with("_added") || key.ends_with("_removed"));
        assert_eq!(changes(&before, &rows(&seed.path)), want, "step {i}");
        model.select(day, &seed.store, &seed.ctx).unwrap();
        let today = seed.ctx.now.with_timezone(&seed.ctx.zone).date_naive();
        let cell = month_grid(model.first(), model.views(), today)
            .into_iter()
            .find(|c| c.date == day)
            .unwrap();
        assert_eq!(
            cell.status.code(),
            result["status_after"].as_str().unwrap(),
            "step {i}"
        );
    }
}

#[test]
fn an_edit_checks_like_a_manual_entry_and_undo_puts_the_row_back() {
    let mut seed = seed(Lang::En);
    let mut model = Model::open(date("2026-03-02"), &seed.store, &seed.ctx).unwrap();
    let meetings = model.selected_view().unwrap().rows[2].clone();
    assert_eq!(meetings.task, "Meetings");
    let original = rows(&seed.path);
    let edit = |task: &str, start: &str, end: &str| {
        let form = Form {
            task: task.to_owned(),
            date: "2026-03-02".to_owned(),
            start: start.to_owned(),
            end: end.to_owned(),
            notes: "Moved".to_owned(),
        };
        Change::Edit(meetings.entry_id, form.parse(Lang::En).unwrap())
    };

    // Into the next entry: refused, nothing written.
    let reply = model
        .change(
            edit("Meetings", "12:30", "14:00"),
            &mut seed.store,
            &seed.ctx,
        )
        .unwrap();
    assert!(matches!(&reply, Reply::Message(p) if p.kind == PromptKind::Critical));
    assert_eq!(rows(&seed.path), original);

    // A shorter time and a new task: asks, then changes the row in place.
    let reply = model
        .change(
            edit("Workshop", "12:30", "13:15"),
            &mut seed.store,
            &seed.ctx,
        )
        .unwrap();
    let (prompts, last) = settle(&mut model, &mut seed, reply, true);
    assert_eq!(prompts.len(), 1);
    assert_eq!(last, Reply::Saved);
    let row = model
        .selected_view()
        .unwrap()
        .rows
        .iter()
        .find(|r| r.entry_id == meetings.entry_id)
        .unwrap()
        .clone();
    assert_eq!(
        (row.task.as_str(), row.seconds, row.notes.as_str()),
        ("Workshop", 45 * 60, "Moved")
    );

    // Ctrl+Z: the old row comes back with every column; the new task stays.
    assert_eq!(
        model.undo(&mut seed.store, &seed.ctx).unwrap(),
        Reply::Changed
    );
    let after = changes(&original, &rows(&seed.path));
    assert_eq!(after["time_entries_added"], json!([]));
    assert_eq!(after["time_entries_removed"], json!([]));
    assert_eq!(after["tasks_added"].as_array().unwrap().len(), 1);
    assert!(!model.can_undo());
}

/// An empty store with one task, its timer running since 08:00 UTC on 2026-03-10.
fn running_store() -> (Store, tt_core::timer::Timer, DateTime<Utc>) {
    let mut store = Store::open_in_memory().unwrap();
    let start = utc("2026-03-10T08:00:00Z");
    store.tasks().create(&NewTask::new("Dev", start)).unwrap();
    let rules = TimerRules::from_prefs(&Preferences::default(), Berlin);
    let (mut timer, _) = store.start_timer(rules, start).unwrap();
    store
        .timer_event(&mut timer, &Event::Start(TaskId(1)), start)
        .unwrap();
    (store, timer, start)
}

#[test]
fn deleting_the_running_entry_stops_the_timer_first_and_undo_puts_back_the_closed_entry() {
    let (mut store, mut timer, start) = running_store();
    let now = start + TimeDelta::hours(2);
    let ctx = context(&Preferences::default(), Berlin, now, Lang::En);
    let mut model = Model::open(date("2026-03-10"), &store, &ctx).unwrap();
    let running = model.selected_view().unwrap().rows[0].entry_id;

    let asked = model
        .change(Change::Delete(running), &mut store, &ctx)
        .unwrap();
    assert!(matches!(&asked, Reply::Ask(p) if p.text == tr(Lang::En, "history.delete_confirm")));
    // No leaves the timer and the entry alone.
    assert_eq!(
        model.answer(false, &mut store, &ctx).unwrap(),
        Reply::Nothing
    );
    assert!(store.entries().get(running).unwrap().unwrap().is_running());

    model
        .change(Change::Delete(running), &mut store, &ctx)
        .unwrap();
    assert_eq!(
        model.answer(true, &mut store, &ctx).unwrap(),
        Reply::StopTimer
    );
    assert!(store.entries().get(running).unwrap().is_some());
    store.timer_event(&mut timer, &Event::Stop, now).unwrap();
    assert_eq!(model.resume(&mut store, &ctx).unwrap(), Reply::Changed);
    assert_eq!(store.entries().all().unwrap(), []);

    assert_eq!(model.undo(&mut store, &ctx).unwrap(), Reply::Changed);
    let back = store.entries().all().unwrap();
    assert_eq!(back.len(), 1);
    assert_eq!((back[0].id, back[0].end), (running, Some(now)));
    // The timer starts and ticks on without a missing running entry.
    let later = now + TimeDelta::minutes(1);
    store
        .timer_event(&mut timer, &Event::Start(TaskId(1)), later)
        .unwrap();
    store
        .timer_event(&mut timer, &Event::Tick, later + TimeDelta::seconds(20))
        .unwrap();
}

#[test]
fn editing_the_running_entry_stops_the_timer_and_ends_the_entry_where_the_form_says() {
    let (mut store, mut timer, start) = running_store();
    let now = start + TimeDelta::hours(2);
    let ctx = context(&Preferences::default(), Berlin, now, Lang::En);
    let model = Model::open(date("2026-03-10"), &store, &ctx).unwrap();
    let entry = model.entry(EntryId(1)).unwrap().clone();
    let form = Form::edit(&entry, &model.task_name(&entry), &ctx);
    assert_eq!(
        (form.date.as_str(), form.start.as_str(), form.end.as_str()),
        ("2026-03-10", "09:00", "11:00")
    );
    let mut model = model;
    let change = Change::Edit(
        entry.id,
        Form {
            end: "10:30".to_owned(),
            ..form
        }
        .parse(Lang::En)
        .unwrap(),
    );
    assert_eq!(
        model.change(change, &mut store, &ctx).unwrap(),
        Reply::StopTimer
    );
    store.timer_event(&mut timer, &Event::Stop, now).unwrap();
    assert_eq!(model.resume(&mut store, &ctx).unwrap(), Reply::Saved);
    let edited = store.entries().get(entry.id).unwrap().unwrap();
    assert_eq!(edited.end, Some(utc("2026-03-10T09:30:00Z")));
    assert_eq!(edited.duration_seconds, 5_400);
    // Undo puts back the entry as the stop closed it, not as a running one.
    model.undo(&mut store, &ctx).unwrap();
    let back = store.entries().get(entry.id).unwrap().unwrap();
    assert_eq!(back.end, Some(now));
}

#[test]
fn while_a_question_waits_other_changes_and_undo_wait_too() {
    let mut seed = seed(Lang::En);
    let mut model = Model::open(date("2026-03-12"), &seed.store, &seed.ctx).unwrap();
    // A change to undo.
    let first = model.selected_view().unwrap().rows[0].entry_id;
    model
        .change(Change::Delete(first), &mut seed.store, &seed.ctx)
        .unwrap();
    assert_eq!(
        model.answer(true, &mut seed.store, &seed.ctx).unwrap(),
        Reply::Changed
    );
    assert!(model.can_undo());
    let asked = model
        .change(
            Change::SetStatus(date("2026-03-12"), Some(TimeOffKind::Vacation)),
            &mut seed.store,
            &seed.ctx,
        )
        .unwrap();
    assert!(matches!(asked, Reply::Ask(_)));
    assert!(model.asking());
    let before = rows(&seed.path);
    assert_eq!(
        model
            .change(
                Change::SetStatus(date("2026-03-13"), Some(TimeOffKind::Vacation)),
                &mut seed.store,
                &seed.ctx
            )
            .unwrap(),
        Reply::Nothing
    );
    assert_eq!(
        model.undo(&mut seed.store, &seed.ctx).unwrap(),
        Reply::Nothing
    );
    assert_eq!(rows(&seed.path), before);
    // The answer goes to the first change.
    assert_eq!(
        model.answer(true, &mut seed.store, &seed.ctx).unwrap(),
        Reply::Changed
    );
    assert_eq!(model.selected_view().unwrap().status, DayStatus::Vacation);
}

#[test]
fn the_grid_starts_on_the_monday_before_the_first_and_marks_today() {
    let seed = seed(Lang::En);
    let model = Model::open(date("2026-03-15"), &seed.store, &seed.ctx).unwrap();
    let grid = month_grid(model.first(), model.views(), date("2026-03-16"));
    assert_eq!(grid.len(), GRID_DAYS);
    // 1 March 2026 is a Sunday.
    assert_eq!(grid[0].date, date("2026-02-23"));
    assert_eq!(grid[6].date, date("2026-03-01"));
    assert_eq!(grid.iter().filter(|c| c.in_month).count(), 31);
    assert!(!grid[0].in_month && grid[0].status == DayStatus::Work);
    assert_eq!(
        grid.iter()
            .filter(|c| c.today)
            .map(|c| c.date)
            .collect::<Vec<_>>(),
        [date("2026-03-16")]
    );
    let april = Model::open(date("2026-04-06"), &seed.store, &seed.ctx).unwrap();
    let easter_monday = month_grid(april.first(), april.views(), date("2026-03-16"))
        .into_iter()
        .find(|c| c.date == date("2026-04-06"))
        .unwrap();
    assert_eq!(easter_monday.status, DayStatus::Holiday);
    assert_eq!(easter_monday.holiday.as_deref(), Some("Easter Monday"));
}

#[test]
fn month_arrows_keep_the_day_or_take_the_last_one() {
    let seed = seed(Lang::En);
    let mut model = Model::open(date("2026-01-31"), &seed.store, &seed.ctx).unwrap();
    model.shift_month(1, &seed.store, &seed.ctx).unwrap();
    assert_eq!(model.selected(), date("2026-02-28"));
    assert_eq!(model.first(), date("2026-02-01"));
    model.shift_month(-2, &seed.store, &seed.ctx).unwrap();
    assert_eq!(model.selected(), date("2025-12-28"));
    assert_eq!(model.views().len(), 31);
    // A day of the next month in the grid opens that month.
    model
        .select(date("2026-01-02"), &seed.store, &seed.ctx)
        .unwrap();
    assert_eq!(model.first(), date("2026-01-01"));
}

#[test]
fn dates_read_as_qt_wrote_them_in_both_languages() {
    let day = date("2026-03-03");
    assert_eq!(long_date(day, Lang::En), "Tuesday, March 3, 2026");
    assert_eq!(long_date(day, Lang::De), "Dienstag, 3. März 2026");
    assert_eq!(month_title(day, Lang::De), "März 2026");
    assert_eq!(weekday_heads(Lang::De)[0], "Mo");
    assert_eq!(weekday_heads(Lang::En)[6], "Sun");
}

#[test]
fn the_form_reads_both_date_styles_and_says_which_field_is_wrong() {
    let form = |date: &str, start: &str| Form {
        task: "Dev".to_owned(),
        date: date.to_owned(),
        start: start.to_owned(),
        end: "17:30".to_owned(),
        notes: "a\nb".to_owned(),
    };
    let entry = form(" 13.03.2026 ", "8:05").parse(Lang::En).unwrap();
    assert_eq!(entry.date, date("2026-03-13"));
    assert_eq!(entry.start.format("%H:%M").to_string(), "08:05");
    assert_eq!(entry.notes, "a\nb");
    assert_eq!(
        form("2026-03-13", "08:00").parse(Lang::De).unwrap().date,
        date("2026-03-13")
    );
    let bad_date = form("13/03/2026", "08:00").parse(Lang::De).unwrap_err();
    assert_eq!(
        (bad_date.title.as_str(), bad_date.text.as_str()),
        (
            "Ungültiges Datum",
            "Geben Sie das Datum als TT.MM.JJJJ ein."
        )
    );
    let bad_time = form("2026-03-13", "8h").parse(Lang::En).unwrap_err();
    assert_eq!(bad_time.title, "Invalid Time");
    assert_eq!(
        Form::new_entry(date("2026-03-13"), "09:15".parse().unwrap(), Lang::De),
        Form {
            task: String::new(),
            date: "13.03.2026".to_owned(),
            start: "08:15".to_owned(),
            end: "09:15".to_owned(),
            notes: String::new(),
        }
    );
}

#[test]
fn the_target_moves_in_half_hours_within_one_to_twenty_four() {
    let prefs = Preferences {
        work_hours_per_day: 7.5,
        ..Preferences::default()
    };
    let up = edit_rules(&prefs, RuleEdit::Target(1));
    assert_eq!(up.work_hours_per_day, 8.0);
    assert_eq!(
        edit_rules(&prefs, RuleEdit::Target(-1)).work_hours_per_day,
        7.0
    );
    let low = Preferences {
        work_hours_per_day: 1.0,
        ..Preferences::default()
    };
    assert_eq!(
        edit_rules(&low, RuleEdit::Target(-1)).work_hours_per_day,
        1.0
    );
    let high = Preferences {
        work_hours_per_day: 24.0,
        ..Preferences::default()
    };
    assert_eq!(
        edit_rules(&high, RuleEdit::Target(1)).work_hours_per_day,
        24.0
    );
    let flags = edit_rules(&prefs, RuleEdit::Rest(true));
    assert!(flags.check_rest_periods && !prefs.check_rest_periods);
    assert_eq!(target_text(7.5, Lang::De), "7,50");
    assert_eq!(target_text(8.0, Lang::En), "8.00");
}

#[test]
fn every_label_of_the_window_has_a_text_in_both_languages() {
    // `tr` falls back to the key, so a missing text shows as `history.next_month`.
    let is_key = |text: &str| {
        text.split('.').count() > 1
            && text.split('.').all(|part| {
                !part.is_empty() && part.chars().all(|c| c.is_ascii_lowercase() || c == '_')
            })
    };
    for lang in [Lang::En, Lang::De] {
        let shown = format!(
            "{:?} {:?}",
            window::labels(lang, &Preferences::default()),
            window::form_labels(lang)
        );
        let texts: Vec<&str> = shown.split('"').skip(1).step_by(2).collect();
        assert_eq!(texts.len(), 39, "{shown}");
        let missing: Vec<&&str> = texts.iter().filter(|t| is_key(t)).collect();
        assert!(missing.is_empty(), "{lang:?}: {missing:?}");
    }
}

#[test]
fn a_status_button_sets_the_selected_day_and_undo_reverses_it() {
    let mut seed = seed(Lang::En);
    let day = date("2026-03-27");
    let mut model = Model::open(day, &seed.store, &seed.ctx).unwrap();
    let before = rows(&seed.path);
    let old = model.selected_view().unwrap().status;
    for (kind, status) in [
        (TimeOffKind::Sickness, DayStatus::Sickness),
        (TimeOffKind::Other, DayStatus::TimeOff),
        (TimeOffKind::Vacation, DayStatus::Vacation),
    ] {
        let reply = model
            .change(
                Change::SetStatus(day, Some(kind)),
                &mut seed.store,
                &seed.ctx,
            )
            .unwrap();
        settle(&mut model, &mut seed, reply, true);
        assert_eq!(model.selected_view().unwrap().status, status);
    }
    while model.can_undo() {
        model.undo(&mut seed.store, &seed.ctx).unwrap();
    }
    assert_eq!(model.selected_view().unwrap().status, old);
    let entries = |rows: &serde_json::Value| rows["time_entries"].clone();
    assert_eq!(entries(&rows(&seed.path)), entries(&before));
}

#[test]
fn the_panel_says_why_a_day_takes_no_absence() {
    let seed = seed(Lang::En);
    let reason = |day: &str| {
        let model = Model::open(date(day), &seed.store, &seed.ctx).unwrap();
        day_panel(model.selected_view().unwrap(), Lang::En).day_off
    };
    assert_eq!(reason("2026-03-12"), None);
    assert_eq!(
        reason("2026-03-07").as_deref(),
        Some("No absence needed: weekend.")
    );
    assert_eq!(
        reason("2026-04-06").as_deref(),
        Some("No absence needed: Easter Monday.")
    );
}

#[test]
fn the_selected_row_follows_its_entry_and_never_moves_to_another() {
    // Entry 7 moves down, then goes: Edit and Delete must not act on its neighbor.
    assert_eq!(window::kept_row(Some(7), &[7, 8]), 0);
    assert_eq!(window::kept_row(Some(7), &[5, 6, 7, 8]), 2);
    assert_eq!(window::kept_row(Some(7), &[8]), -1);
    assert_eq!(window::kept_row(None, &[7, 8]), -1);
}
