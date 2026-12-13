//! The data the app keeps: tasks, time entries, accounting profiles, and preferences.
//!
//! Every instant is a UTC `DateTime<Utc>`. Code converts to local time only where it reads
//! input or shows output, with [`local_to_utc`] and `DateTime::with_timezone`.

use std::collections::BTreeMap;

use chrono::{DateTime, LocalResult, NaiveDateTime, Offset, TimeDelta, TimeZone, Utc};
use chrono_tz::Tz;

mod changes;
mod preferences;

pub use changes::{ChangeSet, EntryDraft, EntryEdit, TaskChoice};
pub use preferences::{FontScale, LanguagePref, Preferences, PrefsNotice, Theme, UnlockDefault};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TaskId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccountingId(pub i64);

/// What the hours of a task count as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TaskKind {
    Work,
    Vacation,
    Sickness,
    /// A break the user tracks on purpose. It is not work time.
    Pause,
    /// Other paid time off, such as reducing overtime.
    TimeOff,
}

impl TaskKind {
    pub const ALL: [TaskKind; 5] = [
        TaskKind::Work,
        TaskKind::Vacation,
        TaskKind::Sickness,
        TaskKind::Pause,
        TaskKind::TimeOff,
    ];

    /// The text the database stores.
    pub fn code(self) -> &'static str {
        match self {
            TaskKind::Work => "work",
            TaskKind::Vacation => "vacation",
            TaskKind::Sickness => "sickness",
            TaskKind::Pause => "pause",
            TaskKind::TimeOff => "time_off",
        }
    }

    pub fn from_code(code: &str) -> Option<TaskKind> {
        TaskKind::ALL.into_iter().find(|kind| kind.code() == code)
    }

    /// The kind the Python reports guessed from part of the name, for the user to confirm
    /// (quirk 19). `Bildungsurlaub` suggests vacation. The guess is never applied on its own.
    pub fn suggested_by_name(name: &str) -> Option<TaskKind> {
        let name = name.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
        if has(&["krank", "sickness"]) {
            Some(TaskKind::Sickness)
        } else if has(&["urlaub", "vacation"]) {
            Some(TaskKind::Vacation)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    pub id: TaskId,
    pub name: String,
    pub description: Option<String>,
    pub kind: TaskKind,
    pub accounting_id: Option<AccountingId>,
    pub created_at: DateTime<Utc>,
    /// Set while the task is archived. An archived task is hidden from pickers, and its
    /// hours still count.
    pub archived_at: Option<DateTime<Utc>>,
}

impl Task {
    pub fn is_archived(&self) -> bool {
        self.archived_at.is_some()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewTask {
    pub name: String,
    pub description: Option<String>,
    pub kind: TaskKind,
    pub accounting_id: Option<AccountingId>,
    pub created_at: DateTime<Utc>,
}

impl NewTask {
    /// A work task with no description and no accounting profile.
    pub fn new(name: impl Into<String>, created_at: DateTime<Utc>) -> NewTask {
        NewTask {
            name: name.into(),
            description: None,
            kind: TaskKind::Work,
            accounting_id: None,
            created_at,
        }
    }
}

/// Whether a screen lock interrupted an entry, and whether the user has decided what the
/// locked time was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Interruption {
    Uninterrupted,
    /// Interrupted, and the user has not answered yet.
    Pending,
    Handled,
}

impl Interruption {
    /// The text the database stores.
    pub fn code(self) -> &'static str {
        match self {
            Interruption::Uninterrupted => "none",
            Interruption::Pending => "pending",
            Interruption::Handled => "handled",
        }
    }

    pub fn from_code(code: &str) -> Option<Interruption> {
        [
            Interruption::Uninterrupted,
            Interruption::Pending,
            Interruption::Handled,
        ]
        .into_iter()
        .find(|state| state.code() == code)
    }

    /// From the Python columns `was_interrupted` and `interruption_handled`. The Python app
    /// never wrote handled without interrupted; that pair reads as uninterrupted.
    pub fn from_flags(was_interrupted: bool, handled: bool) -> Interruption {
        match (was_interrupted, handled) {
            (false, _) => Interruption::Uninterrupted,
            (true, false) => Interruption::Pending,
            (true, true) => Interruption::Handled,
        }
    }

    /// The Python columns `(was_interrupted, interruption_handled)`.
    pub fn flags(self) -> (bool, bool) {
        match self {
            Interruption::Uninterrupted => (false, false),
            Interruption::Pending => (true, false),
            Interruption::Handled => (true, true),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TimeEntry {
    pub id: EntryId,
    pub task_id: TaskId,
    pub start: DateTime<Utc>,
    /// `None` while the entry is running.
    pub end: Option<DateTime<Utc>>,
    /// The seconds recorded as work. Entries from the Python app can hold less than
    /// `end - start`, because it dropped short locks (quirk 13).
    pub duration_seconds: i64,
    pub interruption: Interruption,
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
    /// The last time the running app confirmed it was still tracking this entry.
    pub heartbeat_at: Option<DateTime<Utc>>,
}

impl TimeEntry {
    pub fn is_running(&self) -> bool {
        self.end.is_none()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewTimeEntry {
    pub task_id: TaskId,
    pub start: DateTime<Utc>,
    pub end: Option<DateTime<Utc>>,
    pub duration_seconds: i64,
    pub interruption: Interruption,
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
    pub heartbeat_at: Option<DateTime<Utc>>,
}

/// A cost object that tasks book their hours to.
#[derive(Clone, Debug, PartialEq)]
pub struct Accounting {
    pub id: AccountingId,
    pub name: String,
    /// Values by column name. The columns are [`Preferences::accounting_columns`].
    pub attributes: BTreeMap<String, String>,
    /// False once the profile is deleted. Deleting keeps the row, so old tasks keep their link.
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewAccounting {
    pub name: String,
    pub attributes: BTreeMap<String, String>,
    pub created_at: DateTime<Utc>,
}

/// Whether two task names are the same name, compared with Unicode case folding (quirk 22).
pub fn names_match(a: &str, b: &str) -> bool {
    unicase::eq(a, b)
}

/// The instant a wall-clock time in `zone` stands for, read as Python reads a time with
/// `fold=0` (PEP 495).
///
/// A time that happens twice, when summer time ends, is its first occurrence. A time that
/// never happens, when summer time starts, uses the offset from before the change, so
/// 02:30 is the instant shown as 03:30 summer time.
pub fn local_to_utc(local: NaiveDateTime, zone: Tz) -> DateTime<Utc> {
    match zone.from_local_datetime(&local) {
        LocalResult::Single(t) | LocalResult::Ambiguous(t, _) => t.with_timezone(&Utc),
        LocalResult::None => {
            let before = zone.offset_from_utc_datetime(&(local - TimeDelta::days(1)));
            Utc.from_utc_datetime(&(local - before.fix()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::Europe::Berlin;

    fn utc(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text).unwrap().to_utc()
    }

    fn local(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").unwrap()
    }

    #[test]
    fn local_times_convert_with_the_offset_of_their_date() {
        // Expected values: Berlin is UTC+1 in winter and UTC+2 in summer.
        let cases = [
            ("2026-01-07 09:00:00", "2026-01-07T08:00:00Z"),
            ("2026-07-01 09:00:00", "2026-07-01T07:00:00Z"),
            ("2026-03-29 01:30:00", "2026-03-29T00:30:00Z"),
            ("2026-03-29 03:30:00", "2026-03-29T01:30:00Z"),
            ("2026-10-25 01:30:00", "2026-10-24T23:30:00Z"),
            ("2026-10-25 03:30:00", "2026-10-25T02:30:00Z"),
        ];
        for (wall, instant) in cases {
            assert_eq!(local_to_utc(local(wall), Berlin), utc(instant), "{wall}");
        }
    }

    #[test]
    fn repeated_time_is_its_first_occurrence() {
        // 02:30 on 2026-10-25 happens at 00:30Z (summer time) and again at 01:30Z.
        assert_eq!(
            local_to_utc(local("2026-10-25 02:30:00"), Berlin),
            utc("2026-10-25T00:30:00Z")
        );
    }

    #[test]
    fn skipped_time_uses_the_offset_from_before_the_change() {
        // 02:30 on 2026-03-29 does not exist. Python's fold=0 reads it as UTC+1: 01:30Z.
        assert_eq!(
            local_to_utc(local("2026-03-29 02:30:00"), Berlin),
            utc("2026-03-29T01:30:00Z")
        );
    }

    #[test]
    fn names_match_under_unicode_case_folding() {
        assert!(names_match("Übergabe", "übergabe"));
        assert!(names_match("ÄRGER", "ärger"));
        assert!(names_match("Maße", "MASSE"));
        assert!(names_match("Meetings", "meetings"));
        assert!(!names_match("Übergabe", "Ubergabe"));
        assert!(!names_match("Meeting", "Meetings"));
    }

    #[test]
    fn name_suggests_time_off_for_the_python_report_substrings() {
        assert_eq!(
            TaskKind::suggested_by_name("Bildungsurlaub"),
            Some(TaskKind::Vacation)
        );
        assert_eq!(
            TaskKind::suggested_by_name("VACATION 2026"),
            Some(TaskKind::Vacation)
        );
        assert_eq!(
            TaskKind::suggested_by_name("Krankheit"),
            Some(TaskKind::Sickness)
        );
        assert_eq!(TaskKind::suggested_by_name("Code Review"), None);
        assert_eq!(TaskKind::suggested_by_name("Pause"), None);
    }

    #[test]
    fn kind_and_interruption_codes_round_trip() {
        for kind in TaskKind::ALL {
            assert_eq!(TaskKind::from_code(kind.code()), Some(kind));
        }
        assert_eq!(TaskKind::from_code("Work"), None);
        for (flags, state) in [
            ((false, false), Interruption::Uninterrupted),
            ((true, false), Interruption::Pending),
            ((true, true), Interruption::Handled),
        ] {
            assert_eq!(Interruption::from_flags(flags.0, flags.1), state);
            assert_eq!(state.flags(), flags);
            assert_eq!(Interruption::from_code(state.code()), Some(state));
        }
        assert_eq!(
            Interruption::from_flags(false, true),
            Interruption::Uninterrupted
        );
    }
}
