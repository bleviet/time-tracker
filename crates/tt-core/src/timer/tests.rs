use chrono::NaiveDateTime;
use chrono_tz::Europe::Berlin;

use super::*;
use crate::calendar::State as GermanState;
use crate::model::{EntryId, Interruption, local_to_utc};

/// Berlin wall-clock time `2026-03-10 09:00:00` as an instant.
fn at(text: &str) -> DateTime<Utc> {
    local_to_utc(
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").unwrap(),
        Berlin,
    )
}

fn minutes(n: i64) -> TimeDelta {
    TimeDelta::minutes(n)
}

fn task(id: i64, name: &str) -> Task {
    Task {
        id: TaskId(id),
        name: name.to_owned(),
        description: None,
        kind: crate::model::TaskKind::Work,
        accounting_id: None,
        created_at: at("2026-03-01 08:00:00"),
        archived_at: None,
    }
}

fn archived(id: i64, name: &str) -> Task {
    Task {
        archived_at: Some(at("2026-03-02 08:00:00")),
        ..task(id, name)
    }
}

fn closed(task: i64, start: &str, end: &str) -> TimeEntry {
    let (start, end) = (at(start), at(end));
    TimeEntry {
        id: EntryId(0),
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

fn rules_with(change: impl FnOnce(&mut Preferences)) -> TimerRules {
    let mut prefs = Preferences::default();
    change(&mut prefs);
    TimerRules::from_prefs(&prefs, Berlin)
}

/// The timer on books kept in memory, with writes applied the way `tt_store` applies them.
struct Sim {
    timer: Timer,
    books: Books,
}

impl Sim {
    fn new(rules: TimerRules, tasks: Vec<Task>, entries: Vec<TimeEntry>, now: &str) -> (Sim, Step) {
        let mut books = Books { tasks, entries };
        for (i, entry) in books.entries.iter_mut().enumerate() {
            entry.id = EntryId(i as i64 + 1);
        }
        let (timer, step) = Timer::startup(rules, &books, at(now));
        let mut sim = Sim { timer, books };
        sim.apply(&step.writes);
        (sim, step)
    }

    fn work(tasks: Vec<Task>) -> Sim {
        Sim::new(rules_with(|_| {}), tasks, Vec::new(), "2026-03-10 08:00:00").0
    }

    fn send(&mut self, event: Event, now: &str) -> Step {
        let step = self.timer.handle(&event, at(now), &self.books);
        self.apply(&step.writes);
        step
    }

    fn running(&mut self, entry: &OpenEntry) -> &mut TimeEntry {
        self.books
            .entries
            .iter_mut()
            .find(|e| e.end.is_none() && e.task_id == entry.task && e.start == entry.since)
            .expect("the running entry")
    }

    fn apply(&mut self, writes: &[Write]) {
        for write in writes {
            match write {
                Write::Open { task, start } => {
                    let id = EntryId(self.books.entries.len() as i64 + 1);
                    self.books.entries.push(TimeEntry {
                        id,
                        task_id: *task,
                        start: *start,
                        end: None,
                        duration_seconds: 0,
                        interruption: Interruption::Uninterrupted,
                        notes: None,
                        created_at: *start,
                        heartbeat_at: Some(*start),
                    });
                }
                Write::Heartbeat { entry, at } => {
                    let seconds = entry.seconds_until(*at);
                    let row = self.running(entry);
                    row.heartbeat_at = Some(*at);
                    row.duration_seconds = seconds;
                }
                Write::Close { entry, end } => {
                    let seconds = entry.seconds_until(*end);
                    let row = self.running(entry);
                    row.end = Some(*end);
                    row.duration_seconds = seconds;
                    row.heartbeat_at = None;
                }
                Write::MarkHandled { entry } => {
                    self.running(entry).interruption = Interruption::Handled;
                }
                Write::CreateTask(new) => {
                    let id = TaskId(self.books.tasks.len() as i64 + 1);
                    self.books.tasks.push(Task {
                        id,
                        name: new.name.clone(),
                        description: new.description.clone(),
                        kind: new.kind,
                        accounting_id: new.accounting_id,
                        created_at: new.created_at,
                        archived_at: None,
                    });
                }
                Write::RestoreTask(id) => {
                    let task = self.books.tasks.iter_mut().find(|t| t.id == *id).unwrap();
                    task.archived_at = None;
                }
            }
        }
    }

    /// (start, end, recorded seconds, interruption) of every entry, in local text.
    fn rows(&self) -> Vec<(String, String, i64, Interruption)> {
        let text = |t: DateTime<Utc>| t.with_timezone(&Berlin).format("%H:%M:%S").to_string();
        self.books
            .entries
            .iter()
            .map(|e| {
                (
                    text(e.start),
                    e.end.map_or("open".to_owned(), text),
                    e.duration_seconds,
                    e.interruption,
                )
            })
            .collect()
    }
}

fn row(start: &str, end: &str, seconds: i64) -> (String, String, i64, Interruption) {
    (
        start.to_owned(),
        end.to_owned(),
        seconds,
        Interruption::Uninterrupted,
    )
}

const ONE: TaskId = TaskId(1);

fn locked_for(sim: &mut Sim, until: &str) -> Step {
    sim.send(Event::Start(ONE), "2026-03-10 09:00:00");
    sim.send(Event::Lock, "2026-03-10 10:00:00");
    sim.send(Event::Unlock { choice: None }, until)
}

#[test]
fn short_lock_counts_as_work_without_a_question() {
    // Quirk 13: a 3 minute lock under a 5 minute threshold resumes, and the time counts.
    let mut sim = Sim::work(vec![task(1, "Dev")]);
    let unlock = locked_for(&mut sim, "2026-03-10 10:03:00");
    assert_eq!(unlock.effects, [Effect::Resumed { task: ONE }]);
    let stop = sim.send(Event::Stop, "2026-03-10 10:13:00");
    assert_eq!(
        stop.effects,
        [Effect::Stopped {
            task: ONE,
            total_seconds: 73 * 60
        }]
    );
    assert_eq!(sim.rows(), [row("09:00:00", "10:13:00", 73 * 60)]);
}

#[test]
fn a_lock_as_long_as_the_threshold_asks() {
    let mut sim = Sim::work(vec![task(1, "Dev")]);
    let unlock = locked_for(&mut sim, "2026-03-10 10:05:00");
    assert_eq!(unlock.effects, [Effect::AskAway { away: minutes(5) }]);
    assert!(unlock.writes.is_empty());
    assert!(matches!(sim.timer.state(), State::Paused { .. }));
}

#[test]
fn answering_work_keeps_one_entry_and_marks_it_handled() {
    let mut sim = Sim::work(vec![task(1, "Dev")]);
    locked_for(&mut sim, "2026-03-10 10:20:00");
    let answer = sim.send(
        Event::Unlock {
            choice: Some(Away::Work),
        },
        "2026-03-10 10:20:00",
    );
    assert_eq!(
        answer.effects,
        [
            Effect::Tray(TrayMessage::TimeAdded { away: minutes(20) }),
            Effect::Resumed { task: ONE },
        ]
    );
    sim.send(Event::Stop, "2026-03-10 10:50:00");
    assert_eq!(
        sim.rows(),
        [(
            "09:00:00".into(),
            "10:50:00".into(),
            110 * 60,
            Interruption::Handled
        )]
    );
}

#[test]
fn answering_break_ends_the_entry_at_the_lock_and_starts_a_new_one() {
    let mut sim = Sim::work(vec![task(1, "Dev")]);
    locked_for(&mut sim, "2026-03-10 10:45:00");
    let answer = sim.send(
        Event::Unlock {
            choice: Some(Away::Break),
        },
        "2026-03-10 10:45:00",
    );
    assert_eq!(
        answer.effects,
        [
            Effect::Stopped {
                task: ONE,
                total_seconds: 3600
            },
            Effect::Started { task: ONE },
        ]
    );
    sim.send(Event::Stop, "2026-03-10 11:15:00");
    assert_eq!(
        sim.rows(),
        [
            row("09:00:00", "10:00:00", 3600),
            row("10:45:00", "11:15:00", 1800)
        ]
    );
}

#[test]
fn without_asking_the_unlock_default_applies_as_its_answer_would() {
    // Quirk 13: ask_on_unlock off applies unlock_default, break unless set to work.
    for (default, effects, rows) in [
        (
            UnlockDefault::Break,
            vec![
                Effect::Stopped {
                    task: ONE,
                    total_seconds: 3600,
                },
                Effect::Started { task: ONE },
            ],
            vec![
                row("09:00:00", "10:00:00", 3600),
                row("10:20:00", "10:50:00", 1800),
            ],
        ),
        (
            UnlockDefault::Work,
            vec![
                Effect::Tray(TrayMessage::TimeAdded { away: minutes(20) }),
                Effect::Resumed { task: ONE },
            ],
            vec![(
                "09:00:00".into(),
                "10:50:00".into(),
                110 * 60,
                Interruption::Handled,
            )],
        ),
    ] {
        let rules = rules_with(|p| {
            p.ask_on_unlock = false;
            p.unlock_default = default;
        });
        let (mut sim, _) = Sim::new(rules, vec![task(1, "Dev")], vec![], "2026-03-10 08:00:00");
        let unlock = locked_for(&mut sim, "2026-03-10 10:20:00");
        assert_eq!(unlock.effects, effects, "{default:?}");
        sim.send(Event::Stop, "2026-03-10 10:50:00");
        assert_eq!(sim.rows(), rows, "{default:?}");
    }
}

#[test]
fn the_default_threshold_lets_a_ten_second_lock_count_as_work() {
    // Quirk 14: Preferences::default has a 5 minute threshold.
    let mut sim = Sim::work(vec![task(1, "Dev")]);
    let unlock = locked_for(&mut sim, "2026-03-10 10:00:10");
    assert_eq!(unlock.effects, [Effect::Resumed { task: ONE }]);
}

#[test]
fn with_pause_on_lock_off_the_timer_ignores_the_lock() {
    let rules = rules_with(|p| p.auto_pause_on_lock = false);
    let (mut sim, _) = Sim::new(rules, vec![task(1, "Dev")], vec![], "2026-03-10 08:00:00");
    let unlock = locked_for(&mut sim, "2026-03-10 10:20:00");
    assert_eq!(unlock, Step::default());
    assert!(matches!(sim.timer.state(), State::Running { .. }));
}

#[test]
fn a_lock_while_idle_only_shows_the_message() {
    let mut sim = Sim::work(vec![task(1, "Dev")]);
    let lock = sim.send(Event::Lock, "2026-03-10 09:00:00");
    assert!(lock.writes.is_empty());
    assert_eq!(lock.effects, [Effect::Tray(TrayMessage::PausedByLock)]);
    let unlock = sim.send(Event::Unlock { choice: None }, "2026-03-10 09:20:00");
    assert_eq!(unlock, Step::default());
    assert_eq!(sim.timer.state(), State::Idle);
}

#[test]
fn a_lock_pauses_with_a_heartbeat_and_a_second_lock_does_nothing() {
    let mut sim = Sim::work(vec![task(1, "Dev")]);
    sim.send(Event::Start(ONE), "2026-03-10 09:00:00");
    let lock = sim.send(Event::Lock, "2026-03-10 09:00:04");
    let entry = OpenEntry {
        task: ONE,
        since: at("2026-03-10 09:00:00"),
    };
    assert_eq!(
        lock.writes,
        [Write::Heartbeat {
            entry,
            at: at("2026-03-10 09:00:04")
        }]
    );
    assert_eq!(
        lock.effects,
        [
            Effect::Paused { task: ONE },
            Effect::Tray(TrayMessage::PausedByLock)
        ]
    );
    assert_eq!(
        sim.send(Event::Lock, "2026-03-10 09:01:00"),
        Step::default()
    );
    assert_eq!(
        sim.send(Event::Tick, "2026-03-10 09:01:00"),
        Step::default()
    );
}

#[test]
fn stopping_or_switching_with_the_question_open_ends_at_the_lock() {
    let mut sim = Sim::work(vec![task(1, "Dev"), task(2, "Meetings")]);
    locked_for(&mut sim, "2026-03-10 10:30:00");
    let switch = sim.send(Event::Start(TaskId(2)), "2026-03-10 10:31:00");
    assert_eq!(
        switch.effects,
        [
            Effect::Stopped {
                task: ONE,
                total_seconds: 3600
            },
            Effect::Started { task: TaskId(2) },
        ]
    );
    sim.send(Event::Lock, "2026-03-10 11:00:00");
    sim.send(Event::Stop, "2026-03-10 12:00:00");
    assert_eq!(
        sim.rows(),
        [
            row("09:00:00", "10:00:00", 3600),
            row("10:31:00", "11:00:00", 29 * 60)
        ]
    );
    // An answer that comes after the stop changes nothing.
    let late = Event::Unlock {
        choice: Some(Away::Work),
    };
    assert_eq!(sim.send(late, "2026-03-10 12:00:01"), Step::default());
}

#[test]
fn a_heartbeat_is_written_every_ten_seconds_of_ticks() {
    let mut sim = Sim::work(vec![task(1, "Dev")]);
    sim.send(Event::Start(ONE), "2026-03-10 09:00:00");
    let mut beats = Vec::new();
    for second in 1..=35 {
        let step = sim.send(Event::Tick, &format!("2026-03-10 09:00:{second:02}"));
        for write in step.writes {
            let Write::Heartbeat { at: when, .. } = write else {
                panic!("a tick wrote {write:?}");
            };
            beats.push((when - at("2026-03-10 09:00:00")).num_seconds());
        }
    }
    assert_eq!(beats, [10, 20, 30]);
    // A tick after a gap, as after the computer slept, beats at once.
    let late = sim.send(Event::Tick, "2026-03-10 09:05:00");
    assert_eq!(late.writes.len(), 1);
}

#[test]
fn the_tick_shows_the_tasks_time_on_the_local_day() {
    // Quirk 10: the 23:30 entry counts only its part after midnight on the new day.
    let mut sim = Sim::work(vec![task(1, "Dev"), task(2, "Meetings")]);
    sim.books.entries = vec![closed(1, "2026-03-10 20:00:00", "2026-03-10 21:00:00")];
    sim.send(Event::Start(ONE), "2026-03-10 23:30:00");
    let before = sim.send(Event::Tick, "2026-03-10 23:59:59");
    let after = sim.send(Event::Tick, "2026-03-11 00:30:00");
    let text = |step: &Step| match &step.effects[..] {
        [Effect::Tick(text)] => text.to_string(),
        other => panic!("{other:?}"),
    };
    assert_eq!(text(&before), "Dev: 01:29:59");
    assert_eq!(text(&after), "Dev: 00:30:00");
}

#[test]
fn durations_are_real_time_across_both_dst_switches() {
    // Quirk 15: one real hour records 3600 s on both switch nights, while the wall clock
    // moves two hours in March and none in October.
    for (start, wall_end) in [
        ("2026-03-29 01:30:00", "03:30:00"),
        ("2026-10-25 02:15:00", "02:15:00"),
    ] {
        let mut sim = Sim::work(vec![task(1, "Dev")]);
        sim.send(Event::Start(ONE), start);
        let end = at(start) + TimeDelta::hours(1);
        let wall = end.with_timezone(&Berlin).format("%H:%M:%S").to_string();
        assert_eq!(wall, wall_end);
        let tick = sim.timer.handle(&Event::Tick, end, &sim.books);
        let shown = Effect::Tick(TickText {
            task: "Dev".into(),
            seconds: 3600,
        });
        assert!(tick.effects.contains(&shown), "{start}: {:?}", tick.effects);
        let stop = sim.timer.handle(&Event::Stop, end, &sim.books);
        sim.apply(&stop.writes);
        assert_eq!(sim.books.entries[0].duration_seconds, 3600, "{start}");
    }
}

#[test]
fn target_and_limit_notify_once_when_crossed_with_archived_hours() {
    // Quirk 1: the archived task's hour counts; 7.5 h target, 9 h limit.
    let rules = rules_with(|p| {
        p.work_hours_per_day = 7.5;
        p.max_daily_hours = 9.0;
    });
    let tasks = vec![task(1, "Dev"), archived(2, "Old")];
    let entries = vec![
        closed(2, "2026-03-10 07:00:00", "2026-03-10 08:00:00"),
        closed(1, "2026-03-10 08:00:00", "2026-03-10 14:00:00"),
    ];
    let (mut sim, _) = Sim::new(rules, tasks, entries, "2026-03-10 14:00:00");
    sim.send(Event::Start(ONE), "2026-03-10 14:00:00");
    let mut notices = Vec::new();
    let mut now = at("2026-03-10 14:00:00");
    for _ in 0..(3 * 3600) {
        now += TimeDelta::seconds(1);
        let step = sim.timer.handle(&Event::Tick, now, &sim.books);
        sim.apply(&step.writes);
        for effect in step.effects {
            if !matches!(effect, Effect::Tick(_)) {
                let local = now.with_timezone(&Berlin).format("%H:%M:%S").to_string();
                notices.push((local, effect));
            }
        }
    }
    assert_eq!(
        notices,
        [
            (
                "14:30:00".to_owned(),
                Effect::TargetReached {
                    target_seconds: 27_000
                }
            ),
            (
                "16:00:00".to_owned(),
                Effect::LimitReached {
                    limit_seconds: 32_400
                }
            ),
        ]
    );
}

#[test]
fn no_notice_for_a_target_met_before_tracking_or_on_a_weekend() {
    let entries = vec![closed(1, "2026-03-10 08:00:00", "2026-03-10 16:00:00")];
    let (mut sim, _) = Sim::new(
        rules_with(|_| {}),
        vec![task(1, "Dev")],
        entries,
        "2026-03-10 16:00:00",
    );
    sim.send(Event::Start(ONE), "2026-03-10 16:00:00");
    let tick = sim.send(Event::Tick, "2026-03-10 16:30:00");
    assert!(
        !tick
            .effects
            .iter()
            .any(|e| matches!(e, Effect::TargetReached { .. }))
    );

    // Saturday 2026-03-14: no target, so nine hours bring no target notice.
    let mut sim = Sim::work(vec![task(1, "Dev")]);
    sim.send(Event::Start(ONE), "2026-03-14 08:00:00");
    let tick = sim.send(Event::Tick, "2026-03-14 17:00:00");
    assert!(
        !tick
            .effects
            .iter()
            .any(|e| matches!(e, Effect::TargetReached { .. }))
    );
}

#[test]
fn startup_creates_the_default_tasks_only_without_active_tasks() {
    let (_, step) = Sim::new(
        rules_with(|_| {}),
        vec![archived(1, "Old")],
        vec![],
        "2026-03-10 09:00:00",
    );
    let names: Vec<&str> = step
        .writes
        .iter()
        .map(|w| match w {
            Write::CreateTask(new) => new.name.as_str(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(names, ["General Admin", "Software Development", "Meetings"]);
    let (_, step) = Sim::new(
        rules_with(|_| {}),
        vec![task(1, "Dev")],
        vec![],
        "2026-03-10 09:00:00",
    );
    assert_eq!(step, Step::default());
}

#[test]
fn startup_closes_entries_left_open_at_their_heartbeat() {
    // Quirk 16: the Rust entry closes at its heartbeat; the Python one, which has none, at
    // its start plus its saved duration. Notes stay as they were.
    let mut rust = closed(1, "2026-03-09 09:00:00", "2026-03-09 09:00:00");
    rust.end = None;
    rust.duration_seconds = 120;
    rust.heartbeat_at = Some(at("2026-03-09 09:02:30"));
    let mut python = closed(1, "2026-03-10 07:00:00", "2026-03-10 07:00:00");
    python.end = None;
    python.duration_seconds = 59;
    python.notes = Some("note".into());
    let (sim, step) = Sim::new(
        rules_with(|_| {}),
        vec![task(1, "Dev")],
        vec![rust, python],
        "2026-03-10 09:00:00",
    );
    assert_eq!(
        step.effects,
        [Effect::Tray(TrayMessage::Recovered { count: 2 })]
    );
    assert_eq!(
        sim.rows(),
        [
            row("09:00:00", "09:02:30", 150),
            row("07:00:00", "07:00:59", 59)
        ]
    );
    assert_eq!(sim.books.entries[1].notes.as_deref(), Some("note"));
    assert!(sim.books.entries.iter().all(|e| e.heartbeat_at.is_none()));
}

#[test]
fn startup_tells_about_weekends_and_holidays() {
    let notice = |now: &str| {
        let (_, step) = Sim::new(rules_with(|_| {}), vec![task(1, "Dev")], vec![], now);
        step.effects
            .iter()
            .filter_map(|e| e.tray_text(Lang::En))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        notice("2026-03-14 09:00:00"),
        [(
            "Holiday Notice".into(),
            "It's the weekend. Time to relax!".into()
        )]
    );
    assert_eq!(
        notice("2026-01-06 09:00:00"),
        [(
            "Holiday Notice".into(),
            "Today is Epiphany. Enjoy your day!".into()
        )]
    );
    assert_eq!(notice("2026-03-10 09:00:00"), []);
    // Epiphany is no holiday in Berlin.
    let berlin = rules_with(|p| p.german_state = GermanState::BE);
    let (_, step) = Sim::new(berlin, vec![task(1, "Dev")], vec![], "2026-01-06 09:00:00");
    assert_eq!(step, Step::default());
}

#[test]
fn a_typed_name_starts_restores_or_creates_its_task() {
    // Quirk 22: Unicode case folding finds the archived Übergabe from übergabe.
    let tasks = vec![task(1, "Dev"), archived(2, "Übergabe"), task(3, "Maße")];
    let by_name = |name: &str, restore| Event::StartByName {
        name: name.into(),
        restore,
    };
    let mut sim = Sim::work(tasks);
    let step = sim.send(by_name("  MASSE ", None), "2026-03-10 09:00:00");
    assert_eq!(step.effects, [Effect::Started { task: TaskId(3) }]);

    let ask = sim.send(by_name("übergabe", None), "2026-03-10 09:05:00");
    assert_eq!(
        ask,
        Step {
            writes: vec![],
            effects: vec![Effect::AskRestore {
                task: TaskId(2),
                name: "Übergabe".into()
            }],
        }
    );
    assert_eq!(
        sim.send(by_name("übergabe", Some(false)), "2026-03-10 09:05:00"),
        Step::default()
    );
    let restore = sim.send(by_name("übergabe", Some(true)), "2026-03-10 09:05:00");
    assert_eq!(restore.writes, [Write::RestoreTask(TaskId(2))]);
    assert!(restore.effects.is_empty());
    // The store runs the event again once the task is active.
    let again = sim.send(by_name("übergabe", Some(true)), "2026-03-10 09:05:00");
    assert_eq!(
        again.effects,
        [
            Effect::Stopped {
                task: TaskId(3),
                total_seconds: 300
            },
            Effect::Started { task: TaskId(2) },
        ]
    );

    let create = sim.send(by_name("Customer Call", None), "2026-03-10 09:06:00");
    assert_eq!(
        create.writes,
        [Write::CreateTask(NewTask::new(
            "Customer Call",
            at("2026-03-10 09:06:00")
        ))]
    );
    assert_eq!(
        sim.send(by_name("   ", None), "2026-03-10 09:07:00"),
        Step::default()
    );
}

#[test]
fn an_active_task_wins_over_an_archived_one_of_the_same_name() {
    let mut sim = Sim::work(vec![archived(1, "Dev"), task(2, "DEV")]);
    let step = sim.send(
        Event::StartByName {
            name: "dev".into(),
            restore: None,
        },
        "2026-03-10 09:00:00",
    );
    assert_eq!(step.effects, [Effect::Started { task: TaskId(2) }]);
}

#[test]
fn an_unknown_task_id_changes_nothing() {
    let mut sim = Sim::work(vec![task(1, "Dev")]);
    sim.send(Event::Start(ONE), "2026-03-10 09:00:00");
    assert_eq!(
        sim.send(Event::Start(TaskId(9)), "2026-03-10 09:10:00"),
        Step::default()
    );
    assert!(matches!(sim.timer.state(), State::Running { .. }));
}

#[test]
fn messages_read_in_both_languages() {
    let time_added = Effect::Tray(TrayMessage::TimeAdded {
        away: TimeDelta::seconds(10),
    });
    assert_eq!(
        time_added.tray_text(Lang::En),
        Some(("Time Added".into(), "Added 0.2 minutes to task".into()))
    );
    assert_eq!(
        time_added.tray_text(Lang::De).unwrap().1,
        "0,2 Minuten zur Aufgabe hinzugefügt"
    );
    let target = Effect::TargetReached {
        target_seconds: 27_000,
    };
    assert_eq!(
        target.tray_text(Lang::En).unwrap().1,
        "Congratulations! You have reached your daily target of 7.5 hours."
    );
    assert!(
        target
            .tray_text(Lang::De)
            .unwrap()
            .1
            .contains("7,5 Stunden")
    );
    let recovered = Effect::Tray(TrayMessage::Recovered { count: 2 });
    assert_eq!(
        recovered.tray_text(Lang::En).unwrap().1,
        "Recovered 2 unfinished task(s) from previous session."
    );
    assert_eq!(Effect::Started { task: ONE }.tray_text(Lang::En), None);
    assert_eq!(
        TickText {
            task: "Dev".into(),
            seconds: 100 * 3600 + 61
        }
        .to_string(),
        "Dev: 100:01:01"
    );
}
