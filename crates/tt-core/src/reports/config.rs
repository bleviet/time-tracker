use std::collections::BTreeSet;

use chrono::NaiveDate;
use serde::{Deserialize, Deserializer};

use super::period::YearMonth;
use crate::model::{Task, TaskId, TaskKind, names_match};

/// Paid time off by what it counts as. The order is the order the day's target is credited
/// in, and the order of weight for a day's status.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TimeOffKind {
    Sickness,
    Vacation,
    /// Other paid leave, such as reducing overtime.
    Other,
}

impl TimeOffKind {
    pub const ALL: [TimeOffKind; 3] = [
        TimeOffKind::Sickness,
        TimeOffKind::Vacation,
        TimeOffKind::Other,
    ];

    pub fn of(kind: TaskKind) -> Option<TimeOffKind> {
        match kind {
            TaskKind::Sickness => Some(TimeOffKind::Sickness),
            TaskKind::Vacation => Some(TimeOffKind::Vacation),
            TaskKind::TimeOff => Some(TimeOffKind::Other),
            TaskKind::Work | TaskKind::Pause => None,
        }
    }

    /// The kind of task this time off is booked on.
    pub fn task_kind(self) -> TaskKind {
        match self {
            TimeOffKind::Sickness => TaskKind::Sickness,
            TimeOffKind::Vacation => TaskKind::Vacation,
            TimeOffKind::Other => TaskKind::TimeOff,
        }
    }

    pub fn status_key(self) -> &'static str {
        match self {
            TimeOffKind::Sickness => "status.sickness",
            TimeOffKind::Vacation => "status.vacation",
            TimeOffKind::Other => "status.time_off",
        }
    }

    pub(crate) fn index(self) -> usize {
        self as usize
    }
}

/// What a report leaves out and adds, as task ids and dates. Build it from a
/// [`ReportConfig`] with [`ReportConfig::options`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReportOptions {
    /// Tasks whose time never counts (quirk 3).
    pub excluded: BTreeSet<TaskId>,
    pub time_off: Vec<TimeOffDays>,
}

/// Configured time off: days that count as time off without an entry.
#[derive(Clone, Debug, PartialEq)]
pub struct TimeOffDays {
    /// The name the configuration gives, shown in the time-off row.
    pub name: String,
    pub kind: TimeOffKind,
    /// Per day.
    pub seconds: i64,
    pub days: Vec<NaiveDate>,
}

/// A report configuration file as `scripts/generate_report.py` reads it (YAML), or the
/// `report` part of the golden scenario (JSON). Unknown keys are ignored.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ReportConfig {
    #[serde(deserialize_with = "period")]
    pub period: Option<YearMonth>,
    pub time_off_configs: Vec<TimeOffConfig>,
    /// Task names.
    pub excluded_tasks: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TimeOffConfig {
    pub task_name: String,
    #[serde(default, deserialize_with = "dates")]
    pub days: Vec<NaiveDate>,
    #[serde(default = "eight_hours")]
    pub daily_hours: f64,
}

fn eight_hours() -> f64 {
    8.0
}

impl ReportConfig {
    /// Names matched to `tasks` with Unicode case folding (quirk 22). Every task with an
    /// excluded name is excluded, archived ones too. A time-off name takes the kind of its
    /// task when that task is time off, else [`TimeOffKind::Other`] (quirk 19).
    pub fn options(&self, tasks: &[Task]) -> ReportOptions {
        let excluded = tasks
            .iter()
            .filter(|t| self.excluded_tasks.iter().any(|n| names_match(n, &t.name)))
            .map(|t| t.id)
            .collect();
        let time_off = self
            .time_off_configs
            .iter()
            .map(|config| {
                let task = tasks
                    .iter()
                    .filter(|t| names_match(&t.name, &config.task_name))
                    .min_by_key(|t| (t.is_archived(), t.id));
                TimeOffDays {
                    name: config.task_name.clone(),
                    kind: task
                        .and_then(|t| TimeOffKind::of(t.kind))
                        .unwrap_or(TimeOffKind::Other),
                    seconds: (config.daily_hours * 3600.0).round() as i64,
                    days: config.days.clone(),
                }
            })
            .collect();
        ReportOptions { excluded, time_off }
    }
}

fn period<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<YearMonth>, D::Error> {
    Option::<String>::deserialize(deserializer)?
        .map(|text| text.parse().map_err(serde::de::Error::custom))
        .transpose()
}

/// `DD.MM.YYYY`, as the Python configuration wrote dates, or ISO `YYYY-MM-DD`.
fn dates<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<NaiveDate>, D::Error> {
    Vec::<String>::deserialize(deserializer)?
        .iter()
        .map(|text| {
            NaiveDate::parse_from_str(text, "%d.%m.%Y")
                .or_else(|_| text.parse())
                .map_err(|_| serde::de::Error::custom(format!("{text:?} is not DD.MM.YYYY")))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, Utc};

    fn task(id: i64, name: &str, kind: TaskKind, archived: bool) -> Task {
        let at = DateTime::<Utc>::UNIX_EPOCH;
        Task {
            id: TaskId(id),
            name: name.to_owned(),
            description: None,
            kind,
            accounting_id: None,
            created_at: at,
            archived_at: archived.then_some(at),
        }
    }

    #[test]
    fn names_become_ids_and_kinds() {
        let tasks = [
            task(1, "Pause", TaskKind::Pause, false),
            task(2, "pause", TaskKind::Work, true),
            task(3, "Urlaub", TaskKind::Vacation, true),
            task(4, "Urlaub", TaskKind::Work, false),
            task(5, "Bildungsurlaub", TaskKind::Work, false),
            task(6, "Krank", TaskKind::Sickness, false),
        ];
        let config: ReportConfig = serde_json::from_str(
            r#"{"period": "01.2026", "output_path": "x.csv", "excluded_tasks": ["PAUSE", "Lunch"],
                "time_off_configs": [
                  {"task_name": "urlaub", "days": ["02.01.2026", "2026-01-05"]},
                  {"task_name": "Bildungsurlaub", "daily_hours": 7.5},
                  {"task_name": "krank"},
                  {"task_name": "Kur"}]}"#,
        )
        .unwrap();
        assert_eq!(config.period, YearMonth::new(2026, 1));
        let options = config.options(&tasks);
        assert_eq!(options.excluded, BTreeSet::from([TaskId(1), TaskId(2)]));
        let kinds: Vec<_> = options.time_off.iter().map(|t| t.kind).collect();
        // "urlaub" finds the active work task first, so its kind is not time off.
        assert_eq!(
            kinds,
            [
                TimeOffKind::Other,
                TimeOffKind::Other,
                TimeOffKind::Sickness,
                TimeOffKind::Other
            ]
        );
        assert_eq!(options.time_off[0].seconds, 28_800);
        assert_eq!(options.time_off[1].seconds, 27_000);
        assert_eq!(options.time_off[0].days.len(), 2);
    }

    #[test]
    fn bad_period_or_date_is_an_error() {
        assert!(serde_json::from_str::<ReportConfig>(r#"{"period": "2026-13"}"#).is_err());
        assert!(
            serde_json::from_str::<ReportConfig>(
                r#"{"time_off_configs": [{"task_name": "V", "days": ["31.02.2026"]}]}"#
            )
            .is_err()
        );
    }
}
