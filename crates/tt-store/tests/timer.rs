//! The timer run on a real database through `Store::start_timer` and `Store::timer_event`.

mod common;

use chrono::{DateTime, NaiveDateTime, TimeDelta, Utc};
use chrono_tz::Europe::Berlin;
use common::Scratch;
use tt_core::model::{
    ChangeSet, EntryDraft, Interruption, NewTask, Preferences, TaskChoice, TaskId, TimeEntry,
    UnlockDefault, local_to_utc,
};
use tt_core::timer::{Away, Effect, Event, State, Timer, TimerRules, TrayMessage};
use tt_store::{Store, StoreError};

fn at(text: &str) -> DateTime<Utc> {
    local_to_utc(
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").unwrap(),
        Berlin,
    )
}

fn rules() -> TimerRules {
    TimerRules::from_prefs(&Preferences::default(), Berlin)
}

fn with_tasks(store: &Store, names: &[&str]) {
    for name in names {
        store
            .tasks()
            .create(&NewTask::new(*name, at("2026-03-01 08:00:00")))
            .unwrap();
    }
}

fn ticks(store: &mut Store, timer: &mut Timer, from: DateTime<Utc>, seconds: i64) -> Vec<Effect> {
    (1..=seconds)
        .flat_map(|s| {
            store
                .timer_event(timer, &Event::Tick, from + TimeDelta::seconds(s))
                .unwrap()
        })
        .collect()
}

#[test]
fn startup_closes_an_entry_left_open_at_its_last_heartbeat() {
    // Quirk 16: the process dies 25 s in; the last heartbeat was at 20 s.
    let scratch = Scratch::new("timer-crash");
    let path = scratch.path("timetracker.db");
    let start = at("2026-03-10 09:00:00");
    {
        let mut store = Store::open(&path).unwrap();
        with_tasks(&store, &["Dev"]);
        let (mut timer, _) = store.start_timer(rules(), start).unwrap();
        store
            .timer_event(&mut timer, &Event::Start(TaskId(1)), start)
            .unwrap();
        ticks(&mut store, &mut timer, start, 25);
        let open = &store.entries().running().unwrap()[0];
        assert_eq!(open.heartbeat_at, Some(start + TimeDelta::seconds(20)));
        assert_eq!(open.duration_seconds, 20);
    }
    let mut store = Store::open(&path).unwrap();
    let (timer, effects) = store
        .start_timer(rules(), start + TimeDelta::seconds(90))
        .unwrap();
    assert_eq!(timer.state(), State::Idle);
    assert_eq!(effects, [Effect::Tray(TrayMessage::Recovered { count: 1 })]);
    let entry = &store.entries().all().unwrap()[0];
    assert_eq!(entry.end, Some(start + TimeDelta::seconds(20)));
    assert_eq!(
        (entry.duration_seconds, &entry.notes, entry.heartbeat_at),
        (20, &None, None)
    );
}

#[test]
fn a_typed_name_creates_or_restores_its_task_and_starts_it() {
    let mut store = Store::open_in_memory().unwrap();
    with_tasks(&store, &["Dev", "Übergabe"]);
    store
        .tasks()
        .archive(TaskId(2), at("2026-03-02 08:00:00"))
        .unwrap();
    let now = at("2026-03-10 09:00:00");
    let (mut timer, _) = store.start_timer(rules(), now).unwrap();
    let by_name = |name: &str, restore| Event::StartByName {
        name: name.into(),
        restore,
    };

    let effects = store
        .timer_event(&mut timer, &by_name("Customer Call", None), now)
        .unwrap();
    let created = store.tasks().get(TaskId(3)).unwrap().unwrap();
    assert_eq!(created.name, "Customer Call");
    assert_eq!(
        effects,
        [
            Effect::TaskAdded(created),
            Effect::Started { task: TaskId(3) }
        ]
    );

    let later = now + TimeDelta::minutes(5);
    let ask = store
        .timer_event(&mut timer, &by_name("ÜBERGABE", None), later)
        .unwrap();
    assert_eq!(
        ask,
        [Effect::AskRestore {
            task: TaskId(2),
            name: "Übergabe".into()
        }]
    );
    let effects = store
        .timer_event(&mut timer, &by_name("ÜBERGABE", Some(true)), later)
        .unwrap();
    let restored = store.tasks().get(TaskId(2)).unwrap().unwrap();
    assert!(!restored.is_archived());
    assert_eq!(
        effects,
        [
            Effect::TaskAdded(restored),
            Effect::Stopped {
                task: TaskId(3),
                total_seconds: 300
            },
            Effect::Started { task: TaskId(2) },
        ]
    );
}

#[test]
fn the_tick_counts_an_entry_added_while_tracking() {
    // The books the timer keeps between ticks are read again after any write.
    let mut store = Store::open_in_memory().unwrap();
    with_tasks(&store, &["Dev"]);
    let start = at("2026-03-10 13:00:00");
    let (mut timer, _) = store.start_timer(rules(), start).unwrap();
    store
        .timer_event(&mut timer, &Event::Start(TaskId(1)), start)
        .unwrap();
    ticks(&mut store, &mut timer, start, 3);
    store
        .apply(&ChangeSet {
            create_entries: vec![EntryDraft {
                task: TaskChoice::Existing(TaskId(1)),
                start: at("2026-03-10 08:00:00"),
                end: at("2026-03-10 09:00:00"),
                duration_seconds: 3600,
                notes: None,
                created_at: start,
            }],
            ..ChangeSet::default()
        })
        .unwrap();
    let effects = ticks(&mut store, &mut timer, start + TimeDelta::seconds(3), 1);
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::Tick(t) if t.to_string() == "Dev: 01:00:04")),
        "{effects:?}"
    );
}

#[test]
fn a_write_to_a_vanished_running_entry_fails_and_keeps_the_timer() {
    let mut store = Store::open_in_memory().unwrap();
    with_tasks(&store, &["Dev"]);
    let start = at("2026-03-10 09:00:00");
    let (mut timer, _) = store.start_timer(rules(), start).unwrap();
    store
        .timer_event(&mut timer, &Event::Start(TaskId(1)), start)
        .unwrap();
    let id = store.entries().running().unwrap()[0].id;
    store.entries().delete(id).unwrap();
    let before = timer.clone();
    let error = store
        .timer_event(&mut timer, &Event::Stop, start + TimeDelta::minutes(1))
        .unwrap_err();
    assert!(
        matches!(error, StoreError::NoRunningEntry { task: 1, .. }),
        "{error}"
    );
    assert_eq!(timer, before);
}

/// xorshift64*: a small, fixed generator, so every run tries the same sequences.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

#[test]
fn any_event_sequence_records_at_most_the_real_time_and_never_overlaps() {
    // Starts next to midnight and both DST switches as well as on a plain morning.
    let origins = [
        "2026-03-10 08:00:00",
        "2026-03-10 23:00:00",
        "2026-03-29 01:00:00",
        "2026-10-25 01:30:00",
    ];
    let names = ["dev", "ÜBERGABE", "new task", "NEW TASK", " "];
    // How often each kind of effect came up, to show the sequences reach every branch.
    let mut seen = std::collections::BTreeMap::<&str, usize>::new();
    for case in 0..100u64 {
        let mut rng = Rng(case.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let prefs = Preferences {
            auto_pause_on_lock: rng.chance(80),
            ask_on_unlock: rng.chance(50),
            auto_pause_threshold_minutes: rng.below(11) as u32,
            unlock_default: if rng.chance(50) {
                UnlockDefault::Work
            } else {
                UnlockDefault::Break
            },
            work_hours_per_day: 0.5 + rng.below(16) as f64 / 2.0,
            max_daily_hours: 0.5 + rng.below(20) as f64 / 2.0,
            ..Preferences::default()
        };
        let rules = TimerRules::from_prefs(&prefs, Berlin);

        let t0 = at(origins[rng.below(origins.len() as u64) as usize]);
        let mut store = Store::open_in_memory().unwrap();
        with_tasks(&store, &["Dev", "Meetings", "Übergabe"]);
        store.tasks().archive(TaskId(3), t0).unwrap();
        let mut now = t0;
        let (mut timer, _) = store.start_timer(rules, now).unwrap();
        for step in 0..80 {
            let event = match rng.below(12) {
                0 | 1 => Event::Start(TaskId(1 + rng.below(4) as i64)),
                2 => Event::StartByName {
                    name: names[rng.below(names.len() as u64) as usize].into(),
                    restore: [None, Some(true), Some(false)][rng.below(3) as usize],
                },
                3 => Event::Stop,
                4 | 5 => Event::Lock,
                6 | 7 => Event::Unlock {
                    choice: [None, None, None, Some(Away::Work), Some(Away::Break)]
                        [rng.below(5) as usize],
                },
                8 if rng.chance(20) => {
                    // The process dies; a new one starts on the same database.
                    let (restarted, effects) = store.start_timer(rules, now).unwrap();
                    timer = restarted;
                    tally(&mut seen, &effects);
                    check(&store, &timer, t0, now, case, step);
                    continue;
                }
                _ => {
                    // Seconds or minutes pass with ticks, or hours without, as in sleep.
                    let gap = match rng.below(3) {
                        0 => TimeDelta::seconds(1 + rng.below(5) as i64),
                        1 => TimeDelta::seconds(1 + rng.below(900) as i64),
                        _ => TimeDelta::seconds(1 + rng.below(4 * 3600) as i64),
                    };
                    now += gap;
                    Event::Tick
                }
            };
            let effects = store
                .timer_event(&mut timer, &event, now)
                .unwrap_or_else(|e| panic!("case {case} step {step} {event:?}: {e}"));
            tally(&mut seen, &effects);
            check(&store, &timer, t0, now, case, step);
        }
    }
    let kinds = [
        "Started",
        "Stopped",
        "Paused",
        "Resumed",
        "AskAway",
        "AskRestore",
        "TaskAdded",
        "TimeAdded",
        "Recovered",
        "TargetReached",
        "LimitReached",
    ];
    for kind in kinds {
        assert!(
            seen.get(kind).copied().unwrap_or(0) >= 10,
            "{kind}: {seen:?}"
        );
    }
}

fn tally(seen: &mut std::collections::BTreeMap<&'static str, usize>, effects: &[Effect]) {
    for effect in effects {
        let kind = match effect {
            Effect::Started { .. } => "Started",
            Effect::Stopped { .. } => "Stopped",
            Effect::Paused { .. } => "Paused",
            Effect::Resumed { .. } => "Resumed",
            Effect::Tick(_) => "Tick",
            Effect::TargetReached { .. } => "TargetReached",
            Effect::LimitReached { .. } => "LimitReached",
            Effect::AskAway { .. } => "AskAway",
            Effect::AskRestore { .. } => "AskRestore",
            Effect::TaskAdded(_) => "TaskAdded",
            Effect::Tray(TrayMessage::TimeAdded { .. }) => "TimeAdded",
            Effect::Tray(TrayMessage::Recovered { .. }) => "Recovered",
            Effect::Tray(_) => "Tray",
        };
        *seen.entry(kind).or_default() += 1;
    }
}

fn check(
    store: &Store,
    timer: &Timer,
    t0: DateTime<Utc>,
    now: DateTime<Utc>,
    case: u64,
    step: usize,
) {
    let at = format!("case {case} step {step}");
    let mut entries: Vec<TimeEntry> = store.entries().all().unwrap();
    entries.sort_by_key(|e| (e.start, e.id));
    let open: Vec<&TimeEntry> = entries.iter().filter(|e| e.is_running()).collect();
    match timer.state() {
        State::Idle => assert!(open.is_empty(), "{at}: idle with {open:?}"),
        State::Running { entry, .. } | State::Paused { entry, .. } => {
            assert_eq!(open.len(), 1, "{at}: {open:?}");
            assert_eq!(
                (open[0].task_id, open[0].start),
                (entry.task, entry.since),
                "{at}"
            );
        }
    }
    let mut recorded = 0;
    for pair in entries.windows(2) {
        let end = pair[0].end.unwrap_or(now);
        assert!(
            end <= pair[1].start,
            "{at}: {:?} overlaps {:?}",
            pair[0],
            pair[1]
        );
    }
    for entry in &entries {
        assert!(entry.start >= t0, "{at}: {entry:?}");
        let end = entry.end.unwrap_or(now);
        let real = (end - entry.start).num_seconds();
        let seconds = if entry.is_running() {
            real
        } else {
            entry.duration_seconds
        };
        assert!(
            (0..=real).contains(&seconds),
            "{at}: {entry:?} records {seconds} of {real}"
        );
        // No gap inside an entry: a closed entry records all of its real time.
        assert!(entry.is_running() || seconds == real, "{at}: {entry:?}");
        assert!(
            entry.interruption != Interruption::Pending,
            "{at}: the timer never leaves an entry pending"
        );
        recorded += seconds;
    }
    assert!(
        recorded <= (now - t0).num_seconds(),
        "{at}: {recorded} s recorded"
    );
}
