//! `timer/`: each scenario of `inputs/timer_scenarios.json` replayed through
//! `tt_core::timer` on a fresh database, with the scenario's clock, as `generate.py` drives
//! the Python app.
//!
//! The rows are compared in the Python columns: schema v2 rows shown as the Python app stores
//! them (Berlin wall-clock text, `is_active`, and the two interruption flags). Heartbeats and
//! task kinds have no Python column; `tt-store` tests cover them.

use std::path::Path;

use chrono::{DateTime, NaiveDateTime, TimeDelta, Utc};
use serde_json::{Map, Value, json};
use tt_core::i18n::{Lang, tr, tr_args};
use tt_core::model::{
    Interruption, NewTask, NewTimeEntry, Preferences, TaskId, TaskKind, local_to_utc,
};
use tt_core::timer::{Away, Effect, Event, Timer, TimerRules};
use tt_store::{LEGACY_ZONE, Store};

use crate::Check;
use crate::scratch::Scratch;

pub fn check(check: &mut Check) {
    let spec = scenarios(&check.golden().input("timer_scenarios.json"));
    let scratch = Scratch::new("timer");
    for scenario in spec["scenarios"].as_array().expect("scenarios") {
        let name = text(&scenario["name"]);
        let db = scratch.path(&format!("{name}.db"));
        let result = run_scenario(&spec, scenario, &db, Seed::Scenario);
        check.value(&format!("timer/{name}.json"), &result);
    }
}

/// `timer_scenarios.json`, parsed.
fn scenarios(path: &Path) -> Value {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_slice(&bytes).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

/// What the scenario database holds before the events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seed {
    /// A new database with the scenario's tasks and entries. `db` must not exist.
    Scenario,
    /// The database as it is, such as a copy of real data.
    Keep,
}

/// Runs one scenario on the database at `db` and returns the result in the shape of
/// `expected/timer/<name>.json`.
pub fn run_scenario(spec: &Value, scenario: &Value, db: &Path, seed_with: Seed) -> Value {
    let start = local(&scenario["start"]);
    let mut store = Store::open(db).expect("the scenario database opens");
    if seed_with == Seed::Scenario {
        seed(&store, spec, scenario, start);
    }
    let fields = scenario["preferences"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let (prefs, notices) = Preferences::from_fields(&fields);
    assert!(notices.is_empty(), "scenario preferences: {notices:?}");
    let rules = TimerRules::from_prefs(&prefs, LEGACY_ZONE);

    let mut run = Run {
        clock: start,
        observed: Vec::new(),
        last_tick: None,
    };
    let (mut timer, effects) = store.start_timer(rules, start).expect("startup");
    run.observe(effects);
    let mut log = vec![json!({
        "at": wall(start),
        "event": {"type": "app_start"},
        "observed": std::mem::take(&mut run.observed),
    })];
    for event in scenario["events"].as_array().expect("events") {
        let at = run.clock;
        run.last_tick = None;
        match text(&event["type"]) {
            "start" => {
                let task = TaskId(event["task_id"].as_i64().expect("task_id"));
                send(&mut run, &mut store, &mut timer, Event::Start(task));
            }
            "start_by_name" => {
                let name = text(&event["name"]).to_owned();
                let ask = Event::StartByName {
                    name: name.clone(),
                    restore: None,
                };
                if send(&mut run, &mut store, &mut timer, ask).asked_restore {
                    let answer = event["restore_answer"].as_str().unwrap_or("yes") == "yes";
                    let restore = Some(answer);
                    send(
                        &mut run,
                        &mut store,
                        &mut timer,
                        Event::StartByName { name, restore },
                    );
                }
            }
            "stop" => {
                send(&mut run, &mut store, &mut timer, Event::Stop);
            }
            "advance" => {
                for _ in 0..event["seconds"].as_i64().expect("seconds") {
                    run.clock += TimeDelta::seconds(1);
                    send(&mut run, &mut store, &mut timer, Event::Tick);
                }
            }
            "lock" => {
                send(&mut run, &mut store, &mut timer, Event::Lock);
            }
            "unlock" => {
                let unlock = Event::Unlock { choice: None };
                if send(&mut run, &mut store, &mut timer, unlock).asked_away {
                    let choice = match event["dialog_choice"].as_str() {
                        Some("track") => Away::Work,
                        Some("ignore") => Away::Break,
                        other => panic!("the dialog was shown and the event answers {other:?}"),
                    };
                    let answer = Event::Unlock {
                        choice: Some(choice),
                    };
                    send(&mut run, &mut store, &mut timer, answer);
                }
            }
            "restart" => {
                // The process dies: the timer and the connection are gone.
                drop(store);
                store = Store::open(db).expect("the scenario database opens again");
                let (restarted, effects) = store.start_timer(rules, run.clock).expect("startup");
                timer = restarted;
                run.observe(effects);
            }
            other => panic!("unknown event {other}"),
        }
        let mut item = json!({
            "at": wall(at),
            "event": event,
            "observed": std::mem::take(&mut run.observed),
        });
        if let Some(tick) = run.last_tick.take() {
            item["last_tick"] = tick.into();
        }
        log.push(item);
    }
    let mut result = Map::new();
    result.insert("name".into(), scenario["name"].clone());
    result.insert("description".into(), scenario["description"].clone());
    result.insert("log".into(), log.into());
    result.insert("tasks".into(), task_rows(&store));
    result.insert("time_entries".into(), entry_rows(&store));
    Value::Object(result)
}

/// The scenario's tasks, entries, and archive dates, written with the clock at `start`, as
/// `generate.py` `seed_data` writes them.
fn seed(store: &Store, spec: &Value, scenario: &Value, start: DateTime<Utc>) {
    let tasks = scenario.get("tasks").unwrap_or(&spec["default_tasks"]);
    let tasks = tasks.as_array().expect("tasks");
    for task in tasks {
        let created = store
            .tasks()
            .create(&NewTask {
                description: task["description"].as_str().map(str::to_owned),
                kind: TaskKind::Work,
                ..NewTask::new(text(&task["name"]), start)
            })
            .expect("task");
        assert_eq!(Some(created.id.0), task["id"].as_i64(), "seeded task id");
    }
    for entry in scenario["time_entries"].as_array().into_iter().flatten() {
        let flag = |key: &str| entry[key].as_bool().unwrap_or(false);
        store
            .entries()
            .create(&NewTimeEntry {
                task_id: TaskId(entry["task_id"].as_i64().expect("task_id")),
                start: local(&entry["start_time"]),
                end: entry.get("end_time").filter(|v| !v.is_null()).map(local),
                duration_seconds: entry["duration_seconds"].as_i64().expect("duration"),
                interruption: Interruption::from_flags(
                    flag("was_interrupted"),
                    flag("interruption_handled"),
                ),
                notes: entry["notes"].as_str().map(str::to_owned),
                created_at: start,
                heartbeat_at: None,
            })
            .expect("entry");
    }
    for task in tasks {
        if let Some(at) = task.get("archived_at").filter(|v| !v.is_null()) {
            let id = TaskId(task["id"].as_i64().expect("id"));
            store.tasks().archive(id, local(at)).expect("archive");
        }
    }
}

/// Sends `event` at the run's clock and logs what it showed.
fn send(run: &mut Run, store: &mut Store, timer: &mut Timer, event: Event) -> Asked {
    let effects = store
        .timer_event(timer, &event, run.clock)
        .unwrap_or_else(|e| panic!("{event:?}: {e}"));
    run.observe(effects)
}

/// What one scenario showed so far.
struct Run {
    clock: DateTime<Utc>,
    observed: Vec<Value>,
    last_tick: Option<String>,
}

/// Which questions an event asked, so the scenario can answer them.
#[derive(Default)]
struct Asked {
    asked_restore: bool,
    asked_away: bool,
}

impl Run {
    /// Logs `effects` with the kinds and fields `generate.py` records.
    fn observe(&mut self, effects: Vec<Effect>) -> Asked {
        let at = wall(self.clock);
        let mut asked = Asked::default();
        for effect in effects {
            let item = match &effect {
                Effect::Started { task } => json!({"kind": "task_started", "task_id": task.0}),
                Effect::Stopped {
                    task,
                    total_seconds,
                } => {
                    json!({"kind": "task_stopped", "task_id": task.0, "total_seconds": total_seconds})
                }
                Effect::Paused { task } => json!({"kind": "task_paused", "task_id": task.0}),
                Effect::Resumed { task } => json!({"kind": "task_resumed", "task_id": task.0}),
                Effect::Tick(text) => {
                    self.last_tick = Some(text.to_string());
                    continue;
                }
                Effect::TargetReached { target_seconds } => {
                    json!({"kind": "target_reached", "hours": hours(*target_seconds)})
                }
                Effect::LimitReached { limit_seconds } => {
                    json!({"kind": "limit_reached", "hours": hours(*limit_seconds)})
                }
                Effect::AskAway { away } => {
                    asked.asked_away = true;
                    let minutes = away.num_milliseconds() as f64 / 60_000.0;
                    json!({"kind": "interruption_dialog", "elapsed_minutes": minutes})
                }
                Effect::AskRestore { name, .. } => {
                    asked.asked_restore = true;
                    json!({
                        "kind": "message_box",
                        "box": "question",
                        "title": tr(Lang::En, "task.restore_title"),
                        "text": tr_args(Lang::En, "task.restore_message", &[("name", name)]),
                    })
                }
                Effect::TaskAdded(task) => {
                    json!({"kind": "task_created", "task_id": task.id.0, "name": task.name})
                }
                Effect::Tray(_) => Value::Null,
            };
            for mut item in [item]
                .into_iter()
                .chain(effect.tray_text(Lang::En).map(
                    |(title, body)| json!({"kind": "tray_message", "title": title, "body": body}),
                ))
                .filter(|item| !item.is_null())
            {
                item["at"] = at.clone().into();
                self.observed.push(item);
            }
        }
        asked
    }
}

fn hours(seconds: i64) -> f64 {
    seconds as f64 / 3600.0
}

fn task_rows(store: &Store) -> Value {
    let tasks = store.tasks().all().expect("tasks");
    tasks
        .iter()
        .map(|t| {
            json!({
                "accounting_id": t.accounting_id.map(|id| id.0),
                "archived_at": t.archived_at.map(python_text),
                "created_at": python_text(t.created_at),
                "description": t.description,
                "id": t.id.0,
                "is_active": i64::from(!t.is_archived()),
                "name": t.name,
            })
        })
        .collect()
}

fn entry_rows(store: &Store) -> Value {
    let mut entries = store.entries().all().expect("entries");
    entries.sort_by_key(|e| e.id);
    entries
        .iter()
        .map(|e| {
            let (interrupted, handled) = e.interruption.flags();
            json!({
                "created_at": python_text(e.created_at),
                "duration_seconds": e.duration_seconds,
                "end_time": e.end.map(python_text),
                "id": e.id.0,
                "interruption_handled": i64::from(handled),
                "notes": e.notes,
                "start_time": python_text(e.start),
                "task_id": e.task_id.0,
                "was_interrupted": i64::from(interrupted),
            })
        })
        .collect()
}

/// An instant as the Python app stored it: Berlin wall-clock text in SQLAlchemy's format.
fn python_text(t: DateTime<Utc>) -> String {
    t.with_timezone(&LEGACY_ZONE)
        .format("%Y-%m-%d %H:%M:%S%.6f")
        .to_string()
}

/// An instant as the fixtures' `at` shows it: naive Berlin wall-clock ISO text.
fn wall(t: DateTime<Utc>) -> String {
    t.with_timezone(&LEGACY_ZONE)
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string()
}

/// A naive Berlin wall-clock ISO time; an ambiguous one is its first occurrence.
fn local(value: &Value) -> DateTime<Utc> {
    let local = NaiveDateTime::parse_from_str(text(value), "%Y-%m-%dT%H:%M:%S")
        .unwrap_or_else(|e| panic!("{value}: {e}"));
    local_to_utc(local, LEGACY_ZONE)
}

fn text(value: &Value) -> &str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("{value} is not text"))
}
