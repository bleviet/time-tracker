//! The rules one day is judged by: the daily target, the daily limit, and the German Working
//! Hours Act (Arbeitszeitgesetz, ArbZG) checks for breaks (§4) and rest periods (§5).
//!
//! Working time is time on tasks of kind [`TaskKind::Work`]. Pause is a break, and time off
//! (vacation, sickness, other paid leave) is not work. Every check looks at one calendar day
//! from [`crate::days`], so an entry across midnight counts on each of its days.

use chrono::{DateTime, NaiveDate, Utc};

use crate::calendar::Calendar;
use crate::days::{DaySegment, DayTotals};
use crate::i18n::{Lang, tr_args};
use crate::model::{Preferences, TaskKind};

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;

/// Above this much overtime the day shows an information line.
const OVER_TARGET_NOTICE: i64 = 2 * HOUR;
/// §4: only a break of at least 15 minutes counts toward the required breaks.
const MIN_BREAK: i64 = 15 * MINUTE;
/// §4: no more than 6 hours of work in a row without a break.
const MAX_STRETCH: i64 = 6 * HOUR;
/// §5: at least 11 hours of rest between two work days.
const MIN_REST: i64 = 11 * HOUR;

/// The preferences a day is judged by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorkRules {
    pub calendar: Calendar,
    /// The working time a working day asks for (`work_hours_per_day`).
    pub target_seconds: i64,
    /// The daily maximum (`max_daily_hours`). The history, the timer, and the reports use
    /// this one limit (quirk 11).
    pub max_daily_seconds: i64,
    /// Warn about days above the daily maximum (`enable_german_compliance`).
    pub check_daily_limit: bool,
    /// Warn about missing breaks, ArbZG §4 (`check_breaks`).
    pub check_breaks: bool,
    /// Warn about short rest periods, ArbZG §5 (`check_rest_periods`).
    pub check_rest: bool,
}

impl WorkRules {
    pub fn from_prefs(prefs: &Preferences) -> WorkRules {
        let seconds = |hours: f64| (hours * HOUR as f64).round() as i64;
        WorkRules {
            calendar: Calendar {
                state: prefs.german_state,
                respect_holidays: prefs.respect_holidays,
                respect_weekends: prefs.respect_weekends,
            },
            target_seconds: seconds(prefs.work_hours_per_day),
            max_daily_seconds: seconds(prefs.max_daily_hours),
            check_daily_limit: prefs.enable_german_compliance,
            check_breaks: prefs.check_breaks,
            check_rest: prefs.check_rest_periods,
        }
    }

    /// The target of `date`: the daily target on a working day, nothing on a weekend or a
    /// holiday, as the matrix report counts it.
    pub fn target_on(&self, date: NaiveDate) -> i64 {
        if self.calendar.is_working_day(date) {
            self.target_seconds
        } else {
            0
        }
    }
}

/// How one day's time stands against its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DayBalance {
    pub totals: DayTotals,
    pub target: i64,
}

impl DayBalance {
    /// The time that counts for the day: work and time off. Pause does not count.
    pub fn counted(&self) -> i64 {
        self.totals.work + self.totals.time_off
    }

    /// Seconds above the target, negative below it. Time off credits the target and no
    /// more, so a vacation day ends at zero and time off on a day off adds nothing (quirks 2
    /// and 20).
    pub fn overtime(&self) -> i64 {
        self.totals.work + self.totals.time_off.min(self.target) - self.target
    }
}

/// Something about a day the user should know. All but [`Violation::OverTarget`] are
/// warnings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Violation {
    /// More working time than the daily maximum.
    DailyLimit { worked: i64, limit: i64 },
    /// §4: breaks shorter than 30 minutes after more than 6 hours of work, or shorter than
    /// 45 minutes after more than 9. `breaks` adds the breaks of 15 minutes or more.
    BreakTooShort {
        worked: i64,
        breaks: i64,
        required: i64,
    },
    /// §4: more than 6 hours of work in a row without a break of 15 minutes or more.
    /// `stretch` is the longest such run, start to end.
    NoBreak { stretch: i64 },
    /// §5: less than 11 hours between the end of the previous work and the day's first work.
    RestTooShort { rest: i64 },
    /// More than 2 hours above the day's target. Information, not a breach.
    OverTarget { over: i64, target: i64 },
}

impl Violation {
    pub fn text(&self, lang: Lang) -> String {
        let h = |seconds: i64| hours(lang, seconds);
        let min = |seconds: i64| (seconds / MINUTE).to_string();
        match *self {
            Violation::DailyLimit { worked, limit } => tr_args(
                lang,
                "regulations.limit_exceeded",
                &[("limit", &h(limit)), ("hours", &h(worked))],
            ),
            Violation::BreakTooShort {
                worked,
                breaks,
                required,
            } => tr_args(
                lang,
                "regulations.break_too_short",
                &[
                    ("minutes", &min(breaks)),
                    ("hours", &h(worked)),
                    ("required", &min(required)),
                ],
            ),
            Violation::NoBreak { stretch } => {
                tr_args(lang, "regulations.no_break", &[("hours", &h(stretch))])
            }
            Violation::RestTooShort { rest } => {
                tr_args(lang, "regulations.rest_too_short", &[("hours", &h(rest))])
            }
            Violation::OverTarget { over, target } => tr_args(
                lang,
                "regulations.over_target",
                &[("hours", &h(over)), ("target", &h(target))],
            ),
        }
    }
}

/// Hours with one decimal, in the language's number format: `11.5` or `11,5`.
pub fn hours(lang: Lang, seconds: i64) -> String {
    let text = format!("{:.1}", seconds as f64 / HOUR as f64);
    match lang {
        Lang::En => text,
        Lang::De => text.replace('.', ","),
    }
}

/// The verdict on one day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayCheck {
    pub balance: DayBalance,
    /// Warnings first, in the order of [`Violation`], then the information line.
    pub violations: Vec<Violation>,
}

impl DayCheck {
    /// Whether the day breaks the daily maximum.
    pub fn limit_exceeded(&self) -> bool {
        self.violations
            .iter()
            .any(|v| matches!(v, Violation::DailyLimit { .. }))
    }
}

/// Judges `date` by `rules`. `segments` must hold the previous day too: the rest-period check
/// looks back to the last work before `date`.
pub fn check_day(date: NaiveDate, segments: &[DaySegment], rules: &WorkRules) -> DayCheck {
    let totals = DayTotals::on(date, segments);
    let balance = DayBalance {
        totals,
        target: rules.target_on(date),
    };
    let mut violations = Vec::new();
    if rules.check_daily_limit && totals.work > rules.max_daily_seconds {
        violations.push(Violation::DailyLimit {
            worked: totals.work,
            limit: rules.max_daily_seconds,
        });
    }
    if rules.check_breaks {
        let day = work_blocks(segments.iter().filter(|s| s.date == date));
        let required = match totals.work {
            w if w > 9 * HOUR => 45 * MINUTE,
            w if w > 6 * HOUR => 30 * MINUTE,
            _ => 0,
        };
        let breaks: i64 = gaps(&day).filter(|gap| *gap >= MIN_BREAK).sum();
        if breaks < required {
            violations.push(Violation::BreakTooShort {
                worked: totals.work,
                breaks,
                required,
            });
        }
        let stretch = longest_stretch(&day);
        if stretch > MAX_STRETCH {
            violations.push(Violation::NoBreak { stretch });
        }
    }
    if rules.check_rest
        && let Some(rest) = rest_before(date, segments)
        && rest < MIN_REST
    {
        violations.push(Violation::RestTooShort { rest });
    }
    let over = balance.overtime();
    if over > OVER_TARGET_NOTICE {
        violations.push(Violation::OverTarget {
            over,
            target: balance.target,
        });
    }
    DayCheck {
        balance,
        violations,
    }
}

/// A run of working time without any gap.
#[derive(Clone, Copy, Debug)]
struct Block {
    /// The day the run starts on.
    date: NaiveDate,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
}

/// The work segments merged where they touch or overlap, in time order.
fn work_blocks<'a>(segments: impl Iterator<Item = &'a DaySegment>) -> Vec<Block> {
    let mut work: Vec<&DaySegment> = segments.filter(|s| s.kind == TaskKind::Work).collect();
    work.sort_by_key(|s| s.start);
    let mut blocks: Vec<Block> = Vec::new();
    for segment in work {
        match blocks.last_mut() {
            Some(last) if segment.start <= last.end => last.end = last.end.max(segment.end),
            _ => blocks.push(Block {
                date: segment.date,
                start: segment.start,
                end: segment.end,
            }),
        }
    }
    blocks
}

/// The seconds between consecutive blocks.
fn gaps(blocks: &[Block]) -> impl Iterator<Item = i64> + '_ {
    blocks
        .windows(2)
        .map(|pair| (pair[1].start - pair[0].end).num_seconds())
}

/// The longest time from start to end of blocks that only gaps shorter than a break separate.
fn longest_stretch(blocks: &[Block]) -> i64 {
    let mut longest = 0;
    let mut run_start = None;
    for (i, block) in blocks.iter().enumerate() {
        let start = *run_start.get_or_insert(block.start);
        longest = longest.max((block.end - start).num_seconds());
        let next_is_after_a_break = blocks
            .get(i + 1)
            .is_none_or(|next| (next.start - block.end).num_seconds() >= MIN_BREAK);
        if next_is_after_a_break {
            run_start = None;
        }
    }
    longest
}

/// The rest before the first work that starts on `date`, if `segments` hold earlier work.
/// Work that runs on from the previous day across midnight is not a new start.
fn rest_before(date: NaiveDate, segments: &[DaySegment]) -> Option<i64> {
    let blocks = work_blocks(segments.iter());
    let first = blocks.iter().position(|b| b.date == date)?;
    let previous = blocks.get(first.checked_sub(1)?)?;
    Some((blocks[first].start - previous.end).num_seconds())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::State;
    use crate::days::segments;
    use crate::model::{EntryId, Interruption, Task, TaskId, TimeEntry, local_to_utc};
    use chrono::NaiveDateTime;
    use chrono_tz::Europe::Berlin;

    const WORK: TaskId = TaskId(1);
    const PAUSE: TaskId = TaskId(2);
    const VACATION: TaskId = TaskId(3);

    fn at(text: &str) -> DateTime<Utc> {
        local_to_utc(
            NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap(),
            Berlin,
        )
    }

    fn date(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn tasks() -> Vec<Task> {
        [
            (WORK, TaskKind::Work),
            (PAUSE, TaskKind::Pause),
            (VACATION, TaskKind::Vacation),
        ]
        .into_iter()
        .map(|(id, kind)| Task {
            id,
            name: format!("{kind:?}"),
            description: None,
            kind,
            accounting_id: None,
            created_at: at("2026-01-01 00:00"),
            archived_at: None,
        })
        .collect()
    }

    /// Entries as (task, start, end), with the recorded duration equal to end minus start.
    fn day(entries: &[(TaskId, &str, &str)]) -> Vec<DaySegment> {
        let entries: Vec<TimeEntry> = entries
            .iter()
            .enumerate()
            .map(|(i, (task, start, end))| TimeEntry {
                id: EntryId(i as i64 + 1),
                task_id: *task,
                start: at(start),
                end: Some(at(end)),
                duration_seconds: (at(end) - at(start)).num_seconds(),
                interruption: Interruption::Uninterrupted,
                notes: None,
                created_at: at("2026-01-01 00:00"),
                heartbeat_at: None,
            })
            .collect();
        segments(&entries, &tasks(), Berlin, at("2026-12-31 00:00"))
    }

    /// The seed's preferences: 7.5 h target, 9.5 h limit, every check on.
    fn rules() -> WorkRules {
        WorkRules {
            calendar: Calendar::new(State::BY),
            target_seconds: 27_000,
            max_daily_seconds: 34_200,
            check_daily_limit: true,
            check_breaks: true,
            check_rest: true,
        }
    }

    fn violations(on: &str, segments: &[DaySegment]) -> Vec<Violation> {
        check_day(date(on), segments, &rules()).violations
    }

    #[test]
    fn six_hours_one_minute_without_a_break_warns() {
        let segments = day(&[(WORK, "2026-03-02 08:00", "2026-03-02 14:01")]);
        assert_eq!(
            violations("2026-03-02", &segments),
            [
                Violation::BreakTooShort {
                    worked: 6 * HOUR + MINUTE,
                    breaks: 0,
                    required: 30 * MINUTE
                },
                Violation::NoBreak {
                    stretch: 6 * HOUR + MINUTE
                },
            ]
        );
    }

    #[test]
    fn six_hours_without_a_break_is_allowed() {
        let segments = day(&[(WORK, "2026-03-02 08:00", "2026-03-02 14:00")]);
        assert_eq!(violations("2026-03-02", &segments), []);
    }

    #[test]
    fn nine_hours_one_minute_with_a_thirty_minute_break_warns() {
        let segments = day(&[
            (WORK, "2026-03-02 07:00", "2026-03-02 12:00"),
            (PAUSE, "2026-03-02 12:00", "2026-03-02 12:30"),
            (WORK, "2026-03-02 12:30", "2026-03-02 16:31"),
        ]);
        assert_eq!(
            violations("2026-03-02", &segments),
            [Violation::BreakTooShort {
                worked: 9 * HOUR + MINUTE,
                breaks: 30 * MINUTE,
                required: 45 * MINUTE
            }]
        );
    }

    #[test]
    fn breaks_are_gaps_and_pauses_of_fifteen_minutes_or_more() {
        // 7 h of work: a 20 min gap and a 10 min pause. Only the gap counts, so 20 of 30.
        let segments = day(&[
            (WORK, "2026-03-02 08:00", "2026-03-02 11:00"),
            (WORK, "2026-03-02 11:20", "2026-03-02 13:00"),
            (PAUSE, "2026-03-02 13:00", "2026-03-02 13:10"),
            (WORK, "2026-03-02 13:10", "2026-03-02 15:30"),
        ]);
        assert_eq!(
            violations("2026-03-02", &segments),
            [Violation::BreakTooShort {
                worked: 7 * HOUR,
                breaks: 20 * MINUTE,
                required: 30 * MINUTE
            }]
        );
        // Two 15 min gaps make the 30 minutes.
        let segments = day(&[
            (WORK, "2026-03-02 08:00", "2026-03-02 11:00"),
            (WORK, "2026-03-02 11:15", "2026-03-02 13:00"),
            (WORK, "2026-03-02 13:15", "2026-03-02 15:30"),
        ]);
        assert_eq!(violations("2026-03-02", &segments), []);
    }

    #[test]
    fn a_short_gap_does_not_end_a_stretch() {
        // 08:00 to 14:10 with a 10 min gap: 6 h 10 min in a row, and a 30 min break later.
        let segments = day(&[
            (WORK, "2026-03-02 08:00", "2026-03-02 11:00"),
            (WORK, "2026-03-02 11:10", "2026-03-02 14:10"),
            (WORK, "2026-03-02 14:40", "2026-03-02 15:00"),
        ]);
        assert_eq!(
            violations("2026-03-02", &segments),
            [Violation::NoBreak {
                stretch: 6 * HOUR + 10 * MINUTE
            }]
        );
    }

    #[test]
    fn ten_hours_fifty_nine_minutes_of_rest_between_days_warns() {
        let segments = day(&[
            (WORK, "2026-03-02 13:00", "2026-03-02 21:01"),
            (WORK, "2026-03-03 08:00", "2026-03-03 10:00"),
        ]);
        assert_eq!(
            violations("2026-03-03", &segments),
            [Violation::RestTooShort {
                rest: 10 * HOUR + 59 * MINUTE
            }]
        );
        let segments = day(&[
            (WORK, "2026-03-02 13:00", "2026-03-02 21:00"),
            (WORK, "2026-03-03 08:00", "2026-03-03 10:00"),
        ]);
        assert_eq!(violations("2026-03-03", &segments), []);
    }

    #[test]
    fn rest_counts_from_where_night_work_ends() {
        // 22:00 to 01:30 runs on across midnight: the rest before 08:00 is 6.5 h, not 8 h.
        let segments = day(&[
            (WORK, "2026-03-05 22:00", "2026-03-06 01:30"),
            (WORK, "2026-03-06 08:00", "2026-03-06 10:00"),
        ]);
        assert_eq!(
            violations("2026-03-06", &segments),
            [Violation::RestTooShort {
                rest: 6 * HOUR + 30 * MINUTE
            }]
        );
    }

    #[test]
    fn each_check_has_its_own_switch() {
        let segments = day(&[
            (WORK, "2026-03-02 13:00", "2026-03-02 20:00"),
            (WORK, "2026-03-03 04:00", "2026-03-03 15:00"),
        ]);
        let all = violations("2026-03-03", &segments);
        assert_eq!(all.len(), 5, "{all:?}");
        let off = WorkRules {
            check_daily_limit: false,
            check_breaks: false,
            check_rest: false,
            ..rules()
        };
        // The information line does not depend on the switches.
        assert_eq!(
            check_day(date("2026-03-03"), &segments, &off).violations,
            [Violation::OverTarget {
                over: 11 * HOUR - 27_000,
                target: 27_000
            }]
        );
    }

    #[test]
    fn pause_is_not_working_time_and_time_off_credits_the_target() {
        // 9 h 30 min of work plus a 30 min pause stays at the 9.5 h limit.
        let segments = day(&[
            (WORK, "2026-03-02 07:00", "2026-03-02 12:00"),
            (PAUSE, "2026-03-02 12:00", "2026-03-02 12:30"),
            (WORK, "2026-03-02 12:30", "2026-03-02 17:00"),
            (VACATION, "2026-03-09 09:00", "2026-03-09 17:00"),
        ]);
        let monday = check_day(date("2026-03-02"), &segments, &rules());
        assert!(!monday.limit_exceeded());
        assert_eq!(monday.balance.counted(), 9 * HOUR + 30 * MINUTE);
        assert_eq!(monday.balance.overtime(), 2 * HOUR);
        let vacation = check_day(date("2026-03-09"), &segments, &rules());
        assert_eq!(vacation.balance.counted(), 8 * HOUR);
        assert_eq!(vacation.balance.overtime(), 0);
    }

    #[test]
    fn days_off_have_no_target() {
        // Saturday and Good Friday: every hour is overtime, and time off adds nothing.
        let segments = day(&[
            (WORK, "2026-03-07 10:00", "2026-03-07 13:00"),
            (VACATION, "2026-04-03 09:00", "2026-04-03 17:00"),
        ]);
        let saturday = check_day(date("2026-03-07"), &segments, &rules());
        assert_eq!(
            (saturday.balance.target, saturday.balance.overtime()),
            (0, 3 * HOUR)
        );
        let good_friday = check_day(date("2026-04-03"), &segments, &rules());
        assert_eq!(good_friday.balance.overtime(), 0);
    }

    #[test]
    fn texts_use_the_language_number_format() {
        let limit = Violation::DailyLimit {
            worked: 11 * HOUR,
            limit: 34_200,
        };
        assert_eq!(limit.text(Lang::En), "⚠️ Exceeded 9.5h limit: 11.0h worked");
        assert!(
            limit.text(Lang::De).contains("9,5"),
            "{}",
            limit.text(Lang::De)
        );
        // Half a tenth rounds to even, as Python's format does.
        assert_eq!(hours(Lang::En, 8_100), "2.2");
    }
}
