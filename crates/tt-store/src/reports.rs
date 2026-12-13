//! What the monthly reports read: the month's rows from the database, and the report
//! configuration file that `scripts/generate_report.py` took.

use std::io;
use std::path::Path;

use chrono_tz::Tz;
use tt_core::model::{Accounting, Task, TimeEntry};
use tt_core::reports::{ReportConfig, YearMonth};

use crate::{Result, Store};

/// The rows a report of one month is built from.
#[derive(Clone, Debug, PartialEq)]
pub struct ReportRows {
    /// Every task, archived ones included.
    pub tasks: Vec<Task>,
    /// Every entry that overlaps the month in `zone`.
    pub entries: Vec<TimeEntry>,
    /// Every profile, deleted ones included.
    pub accountings: Vec<Accounting>,
}

impl Store {
    pub fn report_rows(&self, period: YearMonth, zone: Tz) -> Result<ReportRows> {
        let (from, to) = period.utc_range(zone);
        Ok(ReportRows {
            tasks: self.tasks().all()?,
            entries: self.entries().overlapping(from, to)?,
            accountings: self.accountings().all()?,
        })
    }
}

/// A YAML report configuration, such as `config/matrix_report_example.yaml`.
pub fn read_report_config(path: &Path) -> io::Result<ReportConfig> {
    let text = std::fs::read_to_string(path)?;
    serde_yaml::from_str(&text).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {e}", path.display()),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, Utc};
    use tt_core::model::{Interruption, NewTask, NewTimeEntry};

    #[test]
    fn rows_overlap_the_month_in_the_zone() {
        let store = Store::open_in_memory().unwrap();
        let at = |text: &str| DateTime::parse_from_rfc3339(text).unwrap().to_utc();
        let task = store
            .tasks()
            .create(&NewTask::new("Night", at("2026-01-01T00:00:00Z")))
            .unwrap();
        // 22:30 to 00:30 Berlin time across the end of February, then one in March.
        for (start, end) in [
            ("2026-02-28T21:30:00Z", "2026-02-28T23:30:00Z"),
            ("2026-02-27T08:00:00Z", "2026-02-27T09:00:00Z"),
            ("2026-03-02T08:00:00Z", "2026-03-02T09:00:00Z"),
        ] {
            store
                .entries()
                .create(&NewTimeEntry {
                    task_id: task.id,
                    start: at(start),
                    end: Some(at(end)),
                    duration_seconds: (at(end) - at(start)).num_seconds(),
                    interruption: Interruption::Uninterrupted,
                    notes: None,
                    created_at: at(start),
                    heartbeat_at: None,
                })
                .unwrap();
        }
        let march = YearMonth::new(2026, 3).unwrap();
        let rows = store.report_rows(march, chrono_tz::Europe::Berlin).unwrap();
        let starts: Vec<DateTime<Utc>> = rows.entries.iter().map(|e| e.start).collect();
        assert_eq!(
            starts,
            [at("2026-02-28T21:30:00Z"), at("2026-03-02T08:00:00Z")]
        );
        assert_eq!(rows.tasks.len(), 1);
    }

    #[test]
    fn the_example_configuration_reads() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/matrix_report_example.yaml");
        let config = read_report_config(&path).unwrap();
        assert_eq!(config.period, YearMonth::new(2026, 1));
        assert_eq!(config.time_off_configs.len(), 2);
        assert_eq!(config.time_off_configs[0].days.len(), 2);
        assert_eq!(config.excluded_tasks, ["Pause", "Break", "Lunch"]);
        let bad =
            std::env::temp_dir().join(format!("tt-store-bad-report-{}.yaml", std::process::id()));
        std::fs::write(&bad, "period: \"2026/01\"\n").unwrap();
        assert_eq!(
            read_report_config(&bad).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        std::fs::remove_file(&bad).unwrap();
    }
}
