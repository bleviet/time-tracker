//! The report window: a month's matrix CSV, detailed CSV or Excel workbook, with the
//! holidays of the configured state (quirk 7), time-off days marked in a calendar, and
//! excluded tasks. The last choices stay in `report_settings.yaml`, the file where the Python
//! window kept its history, and the last folder in `reports_directory`.
//!
//! Generate opens the save dialog; the file is written when the dialog answers.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, Months, NaiveDate, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use slint::{CloseRequestResponse, ComponentHandle, Model, ModelRc, VecModel};
use tt_core::calendar::Calendar;
use tt_core::days::segments;
use tt_core::history::duration_text;
use tt_core::i18n::{Lang, tr, tr_args};
use tt_core::model::{Preferences, Task, TaskId, TimeEntry, names_match};
use tt_core::regulations::WorkRules;
use tt_core::reports::{
    ReportData, ReportInput, ReportKind, ReportOptions, TimeOffDays, TimeOffKind, YearMonth,
};
use tt_store::{ReportRows, Store, prefs};

use crate::commands::Command;
use crate::forms::{self, Question};
use crate::shell::{App, post};
use crate::{DayKind, ReportDay, ReportTask, ReportWindow, apply_lang, apply_look};

/// The kinds in the order of the window's list.
pub const KINDS: [ReportKind; 3] = [ReportKind::Matrix, ReportKind::Detailed, ReportKind::Excel];
const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    PreviousMonth,
    NextMonth,
    /// A day of the calendar was clicked while this kind was chosen.
    ToggleDay(usize, TimeOffKind),
    /// A task's box in the excluded list.
    ToggleTask(usize, bool),
    /// The box above the excluded list: excludes or includes every listed task.
    ToggleAllTasks(bool),
    Generate,
    /// The save dialog's answer.
    Save(Option<PathBuf>),
    OpenFolder(PathBuf),
    Close,
}

/// What the window's fields hold.
#[derive(Clone, Debug, PartialEq)]
pub struct ReportForm {
    pub period: YearMonth,
    pub kind: ReportKind,
    pub lang: Lang,
    /// Days marked as time off, in any month.
    pub time_off: BTreeMap<NaiveDate, TimeOffKind>,
    /// Names of tasks left out of every total, matched with Unicode case folding (quirk 3).
    pub excluded: BTreeSet<String>,
}

/// `report_settings.yaml`. The Python window wrote `history: {}` and nothing else.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub excluded_tasks: Vec<String>,
    /// Time-off days per month, by `YYYY-MM`.
    pub history: BTreeMap<String, MonthHistory>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonthHistory {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub vacation: Vec<NaiveDate>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sickness: Vec<NaiveDate>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub time_off: Vec<NaiveDate>,
}

impl MonthHistory {
    fn days_mut(&mut self, kind: TimeOffKind) -> &mut Vec<NaiveDate> {
        match kind {
            TimeOffKind::Vacation => &mut self.vacation,
            TimeOffKind::Sickness => &mut self.sickness,
            TimeOffKind::Other => &mut self.time_off,
        }
    }
}

/// The settings file, or empty settings when it is missing or cannot be read: the window
/// opens either way.
pub fn read_settings(path: &Path) -> ReportSettings {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_yaml::from_str::<Option<ReportSettings>>(&text).ok())
        .flatten()
        .unwrap_or_default()
}

pub fn write_settings(path: &Path, settings: &ReportSettings) -> std::io::Result<()> {
    let text = serde_yaml::to_string(settings).map_err(std::io::Error::other)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)
}

impl ReportForm {
    /// The form for `period` with the choices `settings` remembered.
    pub fn new(period: YearMonth, settings: &ReportSettings, lang: Lang) -> ReportForm {
        let mut time_off = BTreeMap::new();
        for month in settings.history.values() {
            for (kind, days) in [
                (TimeOffKind::Vacation, &month.vacation),
                (TimeOffKind::Sickness, &month.sickness),
                (TimeOffKind::Other, &month.time_off),
            ] {
                time_off.extend(days.iter().map(|day| (*day, kind)));
            }
        }
        ReportForm {
            period,
            kind: settings
                .kind
                .as_deref()
                .and_then(ReportKind::from_code)
                .unwrap_or(ReportKind::Excel),
            lang: settings.language.as_deref().map_or(lang, Lang::from_code),
            time_off,
            excluded: settings.excluded_tasks.iter().cloned().collect(),
        }
    }

    /// What `report_settings.yaml` keeps of the form.
    pub fn remembered(&self) -> ReportSettings {
        let mut history: BTreeMap<String, MonthHistory> = BTreeMap::new();
        for (day, kind) in &self.time_off {
            history
                .entry(YearMonth::of(*day).to_string())
                .or_default()
                .days_mut(*kind)
                .push(*day);
        }
        ReportSettings {
            kind: Some(self.kind.code().to_owned()),
            language: Some(self.lang.code().to_owned()),
            excluded_tasks: self.excluded.iter().cloned().collect(),
            history,
        }
    }

    /// Marks a day as `kind`, or clears it when it is marked as that already.
    pub fn toggle_day(&mut self, day: NaiveDate, kind: TimeOffKind) {
        if self.time_off.insert(day, kind) == Some(kind) {
            self.time_off.remove(&day);
        }
    }

    /// Excludes or includes every task named `name`.
    pub fn set_excluded(&mut self, name: &str, excluded: bool) {
        self.excluded.retain(|n| !names_match(n, name));
        if excluded {
            self.excluded.insert(name.to_owned());
        }
    }

    /// Excludes or includes every task in `names`.
    pub fn set_all_excluded(&mut self, names: &[String], excluded: bool) {
        for name in names {
            self.set_excluded(name, excluded);
        }
    }

    /// The tasks and days the report leaves out and adds. A month's marked days count as
    /// time off of their kind for the daily target (`work_hours_per_day`) each; the row
    /// names a task of that kind when there is one.
    pub fn options(&self, tasks: &[Task], prefs: &Preferences) -> ReportOptions {
        let excluded = tasks
            .iter()
            .filter(|t| self.excluded.iter().any(|n| names_match(n, &t.name)))
            .map(|t| t.id)
            .collect();
        let seconds = WorkRules::from_prefs(prefs).target_seconds;
        let time_off = TimeOffKind::ALL
            .into_iter()
            .filter_map(|kind| {
                let days: Vec<NaiveDate> = self
                    .time_off
                    .iter()
                    .filter(|(day, k)| **k == kind && YearMonth::of(**day) == self.period)
                    .map(|(day, _)| *day)
                    .collect();
                (!days.is_empty()).then(|| TimeOffDays {
                    name: time_off_name(kind, tasks, self.lang),
                    kind,
                    seconds,
                    days,
                })
            })
            .collect();
        ReportOptions { excluded, time_off }
    }
}

/// The name of an active task of this kind, else the kind's name in `lang`.
fn time_off_name(kind: TimeOffKind, tasks: &[Task], lang: Lang) -> String {
    tasks
        .iter()
        .filter(|t| !t.is_archived() && TimeOffKind::of(t.kind) == Some(kind))
        .min_by_key(|t| t.id)
        .map_or_else(
            || tr(lang, kind.status_key()).to_owned(),
            |t| t.name.clone(),
        )
}

/// One day of the calendar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayView {
    pub date: NaiveDate,
    /// 0 is Monday.
    pub column: usize,
    pub row: usize,
    /// The day has a target, so time off on it counts.
    pub working: bool,
    /// The holiday that makes it a day off.
    pub holiday: Option<String>,
    pub mark: Option<TimeOffKind>,
}

/// The days of `period` in weeks from Monday, as `calendar` counts them.
pub fn month_days(
    period: YearMonth,
    calendar: &Calendar,
    lang: Lang,
    marks: &BTreeMap<NaiveDate, TimeOffKind>,
) -> Vec<DayView> {
    let offset = period.first_day().weekday().num_days_from_monday() as usize;
    period
        .days()
        .enumerate()
        .map(|(i, date)| {
            let working = calendar.is_working_day(date);
            DayView {
                date,
                column: (offset + i) % 7,
                row: (offset + i) / 7,
                working,
                holiday: if working {
                    None
                } else {
                    calendar.holiday_name(date, lang)
                },
                mark: marks.get(&date).copied(),
            }
        })
        .collect()
}

/// One row of the excluded list: every task of one name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExcludeRow {
    pub name: String,
    pub excluded: bool,
    /// The time in the month, as the report counts it.
    pub seconds: i64,
}

/// The tasks the excluded list offers: active tasks, archived tasks with time in the month
/// (their hours count, quirk 1), and names already excluded. Those with time in the month
/// come first, as only they change the report; each group is sorted by name.
pub fn excludable(
    period: YearMonth,
    tasks: &[Task],
    entries: &[TimeEntry],
    excluded: &BTreeSet<String>,
    zone: Tz,
    now: DateTime<Utc>,
) -> Vec<ExcludeRow> {
    let mut seconds: HashMap<TaskId, i64> = HashMap::new();
    for segment in segments(entries, tasks, zone, now) {
        if YearMonth::of(segment.date) == period {
            *seconds.entry(segment.task_id).or_default() += segment.seconds;
        }
    }
    let mut rows: Vec<ExcludeRow> = Vec::new();
    let mut add =
        |name: &str, seconds: i64| match rows.iter_mut().find(|row| names_match(&row.name, name)) {
            Some(row) => row.seconds += seconds,
            None => rows.push(ExcludeRow {
                name: name.to_owned(),
                excluded: excluded.iter().any(|n| names_match(n, name)),
                seconds,
            }),
        };
    for task in tasks {
        let seconds = seconds.get(&task.id).copied().unwrap_or(0);
        if !task.is_archived() || seconds > 0 {
            add(&task.name, seconds);
        }
    }
    for name in excluded {
        add(name, 0);
    }
    rows.sort_by_key(|row| (row.seconds == 0, row.name.to_lowercase()));
    rows
}

/// `report_01_2027.xlsx`, as the Python window named reports; the detailed CSV gets its own
/// name so it does not replace the matrix CSV.
pub fn default_file_name(kind: ReportKind, period: YearMonth) -> String {
    let stamp = format!("{:02}_{}", period.month(), period.year());
    match kind {
        ReportKind::Detailed => format!("report_detailed_{stamp}.csv"),
        _ => format!("report_{stamp}.{}", kind.extension()),
    }
}

/// The file content. The CSV files start with a UTF-8 byte order mark, as the Python window
/// wrote them, so Excel reads their umlauts.
pub fn file_bytes(
    kind: ReportKind,
    data: &ReportData,
) -> Result<Vec<u8>, tt_core::reports::XlsxError> {
    let bytes = kind.write(data)?;
    Ok(match kind {
        ReportKind::Excel => bytes,
        ReportKind::Matrix | ReportKind::Detailed => [UTF8_BOM, &bytes].concat(),
    })
}

/// Builds the report of `form` from the database and writes it to `path`.
pub fn write_report(
    store: &Store,
    prefs: &Preferences,
    form: &ReportForm,
    zone: Tz,
    now: DateTime<Utc>,
    path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let ReportRows {
        tasks,
        entries,
        accountings,
    } = store.report_rows(form.period, zone)?;
    let options = form.options(&tasks, prefs);
    let data = ReportData::build(&ReportInput {
        period: form.period,
        tasks: &tasks,
        entries: &entries,
        accountings: &accountings,
        prefs,
        options: &options,
        zone,
        now,
        lang: form.lang,
    });
    std::fs::write(path, file_bytes(form.kind, &data)?)?;
    Ok(())
}

/// `Januar 2027`.
pub fn period_label(period: YearMonth, lang: Lang) -> String {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let key = format!("month.long.{}", MONTHS[period.month() as usize - 1]);
    format!("{} {}", tr(lang, &key), period.year())
}

/// The window and what it shows.
pub struct Reports {
    pub window: ReportWindow,
    form: ReportForm,
    /// The month's rows, read when the month changes.
    tasks: Vec<Task>,
    entries: Vec<TimeEntry>,
    /// The names of the excluded list, by row.
    listed: Vec<String>,
}

impl App {
    pub(crate) fn open_reports(&mut self, now: DateTime<Utc>) {
        if self.forms.reports.is_none() {
            let window = match ReportWindow::new() {
                Ok(window) => window,
                Err(e) => return self.show_error(&e.to_string()),
            };
            wire(&window);
            let settings = read_settings(&self.paths.report_settings());
            let today = now.with_timezone(&self.zone).date_naive();
            self.forms.reports = Some(Reports {
                window,
                form: ReportForm::new(YearMonth::of(today), &settings, self.lang),
                tasks: Vec::new(),
                entries: Vec::new(),
                listed: Vec::new(),
            });
        }
        let (look, lang) = (self.look, self.lang);
        let Some(reports) = &mut self.forms.reports else {
            return;
        };
        apply_look!(reports.window, look);
        apply_lang!(reports.window, lang);
        let window = &reports.window;
        let kind = KINDS
            .iter()
            .position(|k| *k == reports.form.kind)
            .unwrap_or(0);
        window.set_kind_index(kind as i32);
        window.set_language_index(i32::from(reports.form.lang == Lang::De));
        window.set_status(Default::default());
        window.set_busy(false);
        self.load_report_month();
        if let Some(reports) = &self.forms.reports {
            let w = &reports.window;
            forms::show(w.window(), w.get_natural_width(), w.get_natural_height());
        }
    }

    /// The report window on `period`, as the history window's Generate Report opens it.
    pub(crate) fn open_reports_on(&mut self, period: YearMonth, now: DateTime<Utc>) {
        self.open_reports(now);
        if let Some(reports) = &mut self.forms.reports {
            reports.form.period = period;
        }
        self.load_report_month();
    }

    pub(crate) fn reports_msg(&mut self, msg: Msg, now: DateTime<Utc>) {
        let Some(reports) = &mut self.forms.reports else {
            return;
        };
        match msg {
            Msg::PreviousMonth | Msg::NextMonth => {
                let first = reports.form.period.first_day();
                let moved = if msg == Msg::NextMonth {
                    first.checked_add_months(Months::new(1))
                } else {
                    first.checked_sub_months(Months::new(1))
                };
                if let Some(day) = moved {
                    reports.form.period = YearMonth::of(day);
                }
                self.load_report_month();
            }
            Msg::ToggleDay(index, kind) => {
                if let Some(day) = reports.form.period.days().nth(index) {
                    reports.form.toggle_day(day, kind);
                }
                self.show_report_days();
            }
            Msg::ToggleTask(row, excluded) => {
                if let Some(name) = reports.listed.get(row) {
                    reports.form.set_excluded(&name.clone(), excluded);
                    // A click already shows it; this keeps the model in step for scripts.
                    let model = reports.window.get_tasks();
                    if let Some(mut task) = model.row_data(row) {
                        task.excluded = excluded;
                        model.set_row_data(row, task);
                    }
                }
                self.show_excluded_count();
            }
            Msg::ToggleAllTasks(excluded) => {
                reports.form.set_all_excluded(&reports.listed, excluded);
                self.show_report_tasks();
            }
            Msg::Generate => self.choose_report_file(),
            Msg::Save(path) => {
                reports.window.set_busy(false);
                if let Some(path) = path {
                    self.save_report(&path, now);
                }
            }
            Msg::OpenFolder(dir) => {
                if let Err(e) = forms::open_folder(&dir) {
                    self.show_error(&format!("{}: {e}", dir.display()));
                }
            }
            Msg::Close => {
                let _ = reports.window.hide();
            }
        }
    }

    /// Reads the form's kind and language from the window.
    fn read_report_form(&mut self) -> Option<ReportForm> {
        let reports = self.forms.reports.as_mut()?;
        let window = &reports.window;
        reports.form.kind = KINDS
            .get(window.get_kind_index() as usize)
            .copied()
            .unwrap_or(ReportKind::Excel);
        reports.form.lang = if window.get_language_index() == 1 {
            Lang::De
        } else {
            Lang::En
        };
        Some(reports.form.clone())
    }

    fn choose_report_file(&mut self) {
        let Some(form) = self.read_report_form() else {
            return;
        };
        let Some(reports) = &self.forms.reports else {
            return;
        };
        let lang = self.lang;
        let filter = match form.kind {
            ReportKind::Excel => tr(lang, "report.filter_excel"),
            _ => tr(lang, "report.filter_csv"),
        };
        let dialog = forms::file_dialog(
            reports.window.window(),
            tr(lang, "report.save_title"),
            self.prefs.reports_directory.as_deref(),
        )
        .set_file_name(default_file_name(form.kind, form.period))
        .add_filter(filter, &[form.kind.extension()])
        .save_file();
        reports.window.set_busy(true);
        forms::wait_for_dialog(dialog, |path| crate::shell::Msg::Reports(Msg::Save(path)));
    }

    /// Writes the report to `path`, remembers the choices, and offers to open the folder.
    pub(crate) fn save_report(&mut self, path: &Path, now: DateTime<Utc>) {
        let Some(form) = self.read_report_form() else {
            return;
        };
        let lang = self.lang;
        if let Err(e) = write_report(&self.store, &self.prefs, &form, self.zone, now, path) {
            return self.show_error(&tr_args(lang, "report.failed", &[("error", &e)]));
        }
        if let Err(e) = write_settings(&self.paths.report_settings(), &form.remembered()) {
            eprintln!("report settings: {e}");
        }
        let dir = path.parent().map(Path::to_path_buf);
        if dir.is_some() && self.prefs.reports_directory != dir {
            self.prefs.reports_directory = dir.clone();
            if let Err(e) = prefs::save(&self.paths.preferences(), &self.prefs) {
                eprintln!("preferences: {e}");
            }
        }
        if let Some(reports) = &self.forms.reports {
            reports.window.set_status(tr(lang, "report.done").into());
            let _ = reports.window.hide();
        }
        let message = tr_args(lang, "report.saved_to", &[("path", &path.display())]);
        let question = Question {
            heading: tr(lang, "report.success").to_owned(),
            message,
            yes: tr(lang, "action.open_folder").to_owned(),
            no: tr(lang, "dialog.ok").to_owned(),
            on_yes: crate::shell::Msg::Reports(Msg::OpenFolder(dir.unwrap_or_default())),
        };
        self.forms.confirm.ask(self.look, question);
    }

    /// Reads the rows of the form's month and shows the month.
    fn load_report_month(&mut self) {
        let Some(reports) = &mut self.forms.reports else {
            return;
        };
        match self.store.report_rows(reports.form.period, self.zone) {
            Ok(rows) => {
                reports.tasks = rows.tasks;
                reports.entries = rows.entries;
            }
            Err(e) => return self.show_error(&e.to_string()),
        }
        let state = self.prefs.german_state;
        let note = tr_args(
            self.lang,
            "report.holidays_of",
            &[("state", &crate::settings::state_label(state, self.lang))],
        );
        reports.window.set_holidays_of(note.into());
        self.show_report_tasks();
        self.show_report_days();
    }

    /// Fills the excluded list. The new model also resets boxes the user clicked.
    fn show_report_tasks(&mut self) {
        let Some(reports) = &mut self.forms.reports else {
            return;
        };
        let listed = excludable(
            reports.form.period,
            &reports.tasks,
            &reports.entries,
            &reports.form.excluded,
            self.zone,
            self.clock.now(),
        );
        let rows: Vec<ReportTask> = listed
            .iter()
            .map(|row| ReportTask {
                name: row.name.as_str().into(),
                excluded: row.excluded,
                time: if row.seconds > 0 {
                    duration_text(row.seconds).into()
                } else {
                    Default::default()
                },
            })
            .collect();
        reports.listed = listed.into_iter().map(|row| row.name).collect();
        reports.window.set_tasks(ModelRc::new(VecModel::from(rows)));
        self.show_excluded_count();
    }

    /// Shows how many listed tasks are excluded, and ticks the box above the list when all are.
    fn show_excluded_count(&self) {
        let Some(reports) = &self.forms.reports else {
            return;
        };
        let tasks = reports.window.get_tasks();
        let excluded = tasks.iter().filter(|t| t.excluded).count();
        reports.window.set_excluded_count(excluded as i32);
        reports
            .window
            .set_all_excluded(excluded > 0 && excluded == tasks.row_count());
    }

    fn show_report_days(&mut self) {
        let Some(reports) = &self.forms.reports else {
            return;
        };
        let calendar = WorkRules::from_prefs(&self.prefs).calendar;
        let form = &reports.form;
        let days: Vec<ReportDay> = month_days(form.period, &calendar, self.lang, &form.time_off)
            .into_iter()
            .map(|day| ReportDay {
                label: day.date.day().to_string().into(),
                column: day.column as i32,
                row: day.row as i32,
                working: day.working,
                holiday: day.holiday.unwrap_or_default().into(),
                mark: match day.mark {
                    None => DayKind::Work,
                    Some(TimeOffKind::Vacation) => DayKind::Vacation,
                    Some(TimeOffKind::Sickness) => DayKind::Sickness,
                    Some(TimeOffKind::Other) => DayKind::TimeOff,
                },
            })
            .collect();
        reports.window.set_days(ModelRc::new(VecModel::from(days)));
        reports
            .window
            .set_period_label(period_label(form.period, self.lang).into());
    }

    #[cfg(feature = "dev-hooks")]
    pub(crate) fn dev_report(&mut self, rest: &str) {
        // report <matrix|detailed|excel> <YYYY-MM> <file>
        let mut parts = rest.splitn(3, ' ');
        let (Some(kind), Some(month), Some(path)) = (
            parts.next().and_then(ReportKind::from_code),
            parts.next().and_then(|m| m.parse::<YearMonth>().ok()),
            parts.next(),
        ) else {
            return eprintln!("dev: report <matrix|detailed|excel> <YYYY-MM> <file>");
        };
        let now = self.clock.now();
        self.open_reports(now);
        if let Some(reports) = &mut self.forms.reports {
            reports.form.period = month;
            let index = KINDS.iter().position(|k| *k == kind).unwrap_or(0);
            reports.window.set_kind_index(index as i32);
        }
        self.load_report_month();
        self.reports_msg(Msg::Save(Some(PathBuf::from(path))), now);
    }
}

fn wire(window: &ReportWindow) {
    use crate::shell::Msg as AppMsg;
    window.on_previous_month(|| post(AppMsg::Reports(Msg::PreviousMonth)));
    window.on_next_month(|| post(AppMsg::Reports(Msg::NextMonth)));
    window.on_toggle_day(|i, kind| {
        let kind = match kind {
            DayKind::Vacation => TimeOffKind::Vacation,
            DayKind::Sickness => TimeOffKind::Sickness,
            DayKind::TimeOff => TimeOffKind::Other,
            DayKind::Work | DayKind::Holiday => return,
        };
        post(AppMsg::Reports(Msg::ToggleDay(i as usize, kind)));
    });
    window.on_toggle_task(|i, on| post(AppMsg::Reports(Msg::ToggleTask(i as usize, on))));
    window.on_toggle_all_tasks(|on| post(AppMsg::Reports(Msg::ToggleAllTasks(on))));
    window.on_generate(|| post(AppMsg::Reports(Msg::Generate)));
    window.on_close_window(|| post(AppMsg::Reports(Msg::Close)));
    window.on_show_timer(|| post(AppMsg::Command(Command::ShowTimer)));
    window
        .window()
        .on_close_requested(|| CloseRequestResponse::HideWindow);
}

#[cfg(test)]
mod tests;
