//! The settings dialog over the single preferences file (quirk 8).
//!
//! [`form_of`] turns the preferences into the dialog's widget values and [`prefs_of`] turns
//! them back; both are pure. Theme, font size and language show while the dialog is open and
//! go back on Cancel. Save writes `user_prefs.json`, sets the autostart entry, and applies
//! everything at once: the timer's rules, the look and the language of every window.
//!
//! Not in the dialog: `accounting_columns` (the accounting window edits them),
//! `default_report_template` (no report reads it, in Python neither), `last_backup_date`
//! (shown, set by backups).

use std::path::PathBuf;

use chrono::{NaiveDate, NaiveTime, Timelike};
use slint::{CloseRequestResponse, ComponentHandle, ModelRc, SharedString, VecModel};
use tt_core::calendar::State;
use tt_core::i18n::{Lang, tr, tr_args};
use tt_core::model::{FontScale, LanguagePref, Preferences, Theme, UnlockDefault};
use tt_core::timer::TimerRules;
use tt_os::Autostart;
use tt_store::prefs;

use crate::commands::Command;
use crate::config::{self, Look};
use crate::forms;
use crate::shell::{App, post};
use crate::{SettingsForm, SettingsWindow, apply_lang, apply_look};

/// The backup frequencies the dialog offers, in days, as the Python dialog did.
pub const FREQUENCIES: [u32; 5] = [1, 3, 7, 14, 30];

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// Theme, font size or language changed: show them.
    LookChanged,
    /// The daily maximum changed: relabel the limit switch.
    HoursChanged,
    BrowseReports,
    BrowseBackups,
    ReportsFolder(Option<PathBuf>),
    BackupsFolder(Option<PathBuf>),
    Save,
    Cancel,
}

/// A value the dialog cannot save, with the i18n key of its message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    WorkHours,
    MaxHours,
}

impl Invalid {
    pub fn key(self) -> &'static str {
        match self {
            Invalid::WorkHours => "settings.invalid_work_hours",
            Invalid::MaxHours => "settings.invalid_max_hours",
        }
    }
}

/// The frequencies to offer: the usual ones, and the stored one when it is another.
pub fn frequencies(current: u32) -> Vec<u32> {
    let mut days = FREQUENCIES.to_vec();
    if !days.contains(&current) {
        days.push(current);
        days.sort_unstable();
    }
    days
}

pub fn frequency_label(days: u32, lang: Lang) -> String {
    match days {
        1 => tr(lang, "backup.daily").to_owned(),
        3 => tr(lang, "backup.every_3_days").to_owned(),
        7 => tr(lang, "backup.weekly").to_owned(),
        14 => tr(lang, "backup.every_2_weeks").to_owned(),
        30 => tr(lang, "backup.monthly").to_owned(),
        _ => tr_args(lang, "backup.every_n_days", &[("days", &days)]),
    }
}

/// `Bayern (BY)` in German, `Bavaria (BY)` in English.
pub fn state_label(state: State, lang: Lang) -> String {
    use State::*;
    let (en, de) = match state {
        BW => ("Baden-Württemberg", "Baden-Württemberg"),
        BY => ("Bavaria", "Bayern"),
        BE => ("Berlin", "Berlin"),
        BB => ("Brandenburg", "Brandenburg"),
        HB => ("Bremen", "Bremen"),
        HH => ("Hamburg", "Hamburg"),
        HE => ("Hesse", "Hessen"),
        MV => ("Mecklenburg-Western Pomerania", "Mecklenburg-Vorpommern"),
        NI => ("Lower Saxony", "Niedersachsen"),
        NW => ("North Rhine-Westphalia", "Nordrhein-Westfalen"),
        RP => ("Rhineland-Palatinate", "Rheinland-Pfalz"),
        SL => ("Saarland", "Saarland"),
        SN => ("Saxony", "Sachsen"),
        ST => ("Saxony-Anhalt", "Sachsen-Anhalt"),
        SH => ("Schleswig-Holstein", "Schleswig-Holstein"),
        TH => ("Thuringia", "Thüringen"),
    };
    let name = match lang {
        Lang::En => en,
        Lang::De => de,
    };
    format!("{name} ({})", state.code())
}

/// Hours as the language writes them: `7.5` or `7,5`, `8` without decimals.
pub fn hours_text(hours: f64, lang: Lang) -> String {
    let text = format!("{:.2}", hours);
    let text = text.trim_end_matches('0').trim_end_matches('.').to_owned();
    match lang {
        Lang::En => text,
        Lang::De => text.replace('.', ","),
    }
}

/// Hours typed with a point or a comma, above 0 and up to 24.
pub fn parse_hours(text: &str) -> Option<f64> {
    let hours: f64 = text.trim().replace(',', ".").parse().ok()?;
    (hours > 0.0 && hours <= 24.0).then_some(hours)
}

/// The label of the daily limit switch, with the daily maximum as typed.
pub fn compliance_label(max_hours: &str, lang: Lang) -> String {
    let hours =
        parse_hours(max_hours).map_or_else(|| max_hours.trim().to_owned(), |h| hours_text(h, lang));
    tr_args(lang, "settings.compliance_limit", &[("hours", &hours)])
}

/// `Last backup: 30.10.2026`, or `Never`.
pub fn last_backup_text(date: Option<NaiveDate>, lang: Lang) -> String {
    let when = match (date, lang) {
        (None, _) => tr(lang, "settings.backup_never").to_owned(),
        (Some(date), Lang::En) => date.format("%Y-%m-%d").to_string(),
        (Some(date), Lang::De) => date.format("%d.%m.%Y").to_string(),
    };
    format!("{} {when}", tr(lang, "settings.backup_last"))
}

fn folder_text(dir: &Option<PathBuf>) -> SharedString {
    dir.as_ref()
        .map(|d| d.display().to_string())
        .unwrap_or_default()
        .into()
}

fn folder_of(text: &str) -> Option<PathBuf> {
    let text = text.trim();
    (!text.is_empty()).then(|| PathBuf::from(text))
}

/// The dialog's values for `prefs`. `autostart` is whether the OS starts the app at login.
pub fn form_of(prefs: &Preferences, autostart: bool, lang: Lang) -> SettingsForm {
    SettingsForm {
        theme: match prefs.theme {
            Theme::Auto => 0,
            Theme::Light => 1,
            Theme::Dark => 2,
        },
        font_percent: (prefs.font_scale.get() * 100.0).round() as i32,
        language: match prefs.language {
            LanguagePref::Auto => 0,
            LanguagePref::En => 1,
            LanguagePref::De => 2,
        },
        auto_pause: prefs.auto_pause_on_lock,
        ask_unlock: prefs.ask_on_unlock,
        threshold: prefs.auto_pause_threshold_minutes as i32,
        unlock_default: match prefs.unlock_default {
            UnlockDefault::Break => 0,
            UnlockDefault::Work => 1,
        },
        show_seconds: prefs.show_seconds_in_tray,
        minimize_to_tray: prefs.minimize_to_tray,
        autostart,
        state: State::ALL
            .iter()
            .position(|s| *s == prefs.german_state)
            .unwrap_or(0) as i32,
        respect_holidays: prefs.respect_holidays,
        respect_weekends: prefs.respect_weekends,
        work_hours: hours_text(prefs.work_hours_per_day, lang).into(),
        max_hours: hours_text(prefs.max_daily_hours, lang).into(),
        compliance: prefs.enable_german_compliance,
        check_breaks: prefs.check_breaks,
        check_rest: prefs.check_rest_periods,
        reports_directory: folder_text(&prefs.reports_directory),
        backup_enabled: prefs.backup_enabled,
        backup_frequency: frequencies(prefs.backup_frequency_days)
            .iter()
            .position(|d| *d == prefs.backup_frequency_days)
            .unwrap_or(0) as i32,
        backup_hour: prefs.backup_time.hour() as i32,
        backup_minute: prefs.backup_time.minute() as i32,
        backup_retention: prefs.backup_retention_count as i32,
        backup_directory: folder_text(&prefs.backup_directory),
    }
}

/// `base` with the dialog's values. Fields the dialog does not show keep `base`'s values;
/// the frequency list is the one [`form_of`] offered for `base`.
pub fn prefs_of(form: &SettingsForm, base: &Preferences) -> Result<Preferences, Invalid> {
    let work_hours = parse_hours(&form.work_hours).ok_or(Invalid::WorkHours)?;
    let max_hours = parse_hours(&form.max_hours).ok_or(Invalid::MaxHours)?;
    let percent = f64::from(form.font_percent.clamp(50, 200));
    Ok(Preferences {
        theme: match form.theme {
            1 => Theme::Light,
            2 => Theme::Dark,
            _ => Theme::Auto,
        },
        font_scale: FontScale::try_from(percent / 100.0).unwrap_or(base.font_scale),
        language: match form.language {
            1 => LanguagePref::En,
            2 => LanguagePref::De,
            _ => LanguagePref::Auto,
        },
        auto_pause_on_lock: form.auto_pause,
        ask_on_unlock: form.ask_unlock,
        auto_pause_threshold_minutes: form.threshold.max(0) as u32,
        unlock_default: if form.unlock_default == 1 {
            UnlockDefault::Work
        } else {
            UnlockDefault::Break
        },
        show_seconds_in_tray: form.show_seconds,
        minimize_to_tray: form.minimize_to_tray,
        start_with_windows: form.autostart,
        german_state: State::ALL
            .get(form.state as usize)
            .copied()
            .unwrap_or(base.german_state),
        respect_holidays: form.respect_holidays,
        respect_weekends: form.respect_weekends,
        work_hours_per_day: work_hours,
        max_daily_hours: max_hours,
        enable_german_compliance: form.compliance,
        check_breaks: form.check_breaks,
        check_rest_periods: form.check_rest,
        reports_directory: folder_of(&form.reports_directory),
        backup_enabled: form.backup_enabled,
        backup_frequency_days: frequencies(base.backup_frequency_days)
            .get(form.backup_frequency as usize)
            .copied()
            .unwrap_or(base.backup_frequency_days),
        backup_time: NaiveTime::from_hms_opt(
            form.backup_hour.clamp(0, 23) as u32,
            form.backup_minute.clamp(0, 59) as u32,
            0,
        )
        .unwrap_or(base.backup_time),
        backup_retention_count: form.backup_retention.max(1) as u32,
        backup_directory: folder_of(&form.backup_directory),
        ..base.clone()
    })
}

/// The look and language the dialog's values ask for.
fn preview(form: &SettingsForm, base: &Preferences) -> (Look, Lang) {
    let mut prefs = base.clone();
    prefs.theme = match form.theme {
        1 => Theme::Light,
        2 => Theme::Dark,
        _ => Theme::Auto,
    };
    prefs.language = match form.language {
        1 => LanguagePref::En,
        2 => LanguagePref::De,
        _ => LanguagePref::Auto,
    };
    if let Ok(scale) = FontScale::try_from(f64::from(form.font_percent) / 100.0) {
        prefs.font_scale = scale;
    }
    (Look::from_prefs(&prefs), app_language(&prefs))
}

fn app_language(prefs: &Preferences) -> Lang {
    config::language(prefs.language, sys_locale::get_locale().as_deref())
}

/// The window and the autostart entry it switches.
pub struct Settings {
    pub window: SettingsWindow,
    pub(crate) autostart: Option<Autostart>,
    /// The look and language when the dialog opened, which Cancel puts back.
    pub(crate) before: (Look, Lang),
    /// The backups listed on the backup tab, by row.
    pub(crate) backups: Vec<tt_store::backup::BackupInfo>,
}

impl App {
    pub(crate) fn open_settings(&mut self) {
        if self.forms.settings.is_none() {
            let window = match SettingsWindow::new() {
                Ok(window) => window,
                Err(e) => return self.show_error(&e.to_string()),
            };
            wire(&window);
            let autostart = std::env::current_exe()
                .map_err(|e| e.to_string())
                .and_then(|exe| Autostart::current(&exe).map_err(|e| e.to_string()));
            let place = match &autostart {
                Ok(entry) => entry.location(),
                Err(e) => e.clone(),
            };
            window.set_autostart_place(place.into());
            self.forms.settings = Some(Settings {
                window,
                autostart: autostart.ok(),
                before: (self.look, self.lang),
                backups: Vec::new(),
            });
        }
        let before = (self.look, self.lang);
        if let Some(settings) = &mut self.forms.settings
            && !settings.window.window().is_visible()
        {
            settings.before = before;
        }
        self.fill_settings();
        if let Some(settings) = &self.forms.settings {
            let w = &settings.window;
            w.set_tab(0);
            forms::show(w.window(), w.get_natural_width(), w.get_natural_height());
        }
    }

    /// Shows the stored preferences in the dialog, dropping its edits.
    pub(crate) fn fill_settings(&mut self) {
        let (look, lang) = (self.look, self.lang);
        let Some(settings) = &self.forms.settings else {
            return;
        };
        let autostart = settings
            .autostart
            .as_ref()
            .and_then(|entry| entry.is_enabled().ok())
            .unwrap_or(self.prefs.start_with_windows);
        let window = &settings.window;
        apply_look!(window, look);
        apply_lang!(window, lang);
        window.set_form(form_of(&self.prefs, autostart, lang));
        window.set_error(SharedString::new());
        self.relabel_settings();
        self.refresh_backups();
    }

    pub(crate) fn settings_msg(&mut self, msg: Msg) {
        let Some(settings) = &self.forms.settings else {
            return;
        };
        let window = &settings.window;
        match msg {
            Msg::LookChanged => {
                let (look, lang) = preview(&window.get_form(), &self.prefs);
                self.restyle(look, lang);
                self.relabel_settings();
            }
            Msg::HoursChanged => self.relabel_settings(),
            Msg::BrowseReports | Msg::BrowseBackups => {
                let form = window.get_form();
                let (current, title) = if msg == Msg::BrowseReports {
                    (form.reports_directory, "settings.reports_select_dir")
                } else {
                    (form.backup_directory, "settings.backup_select_dir")
                };
                let start = folder_of(&current);
                let dialog =
                    forms::file_dialog(window.window(), tr(self.lang, title), start.as_deref())
                        .pick_folder();
                let reports = msg == Msg::BrowseReports;
                forms::wait_for_dialog(dialog, move |dir| {
                    crate::shell::Msg::Settings(if reports {
                        Msg::ReportsFolder(dir)
                    } else {
                        Msg::BackupsFolder(dir)
                    })
                });
            }
            Msg::ReportsFolder(Some(dir)) => {
                let mut form = window.get_form();
                form.reports_directory = dir.display().to_string().into();
                window.set_form(form);
            }
            Msg::BackupsFolder(Some(dir)) => {
                let mut form = window.get_form();
                form.backup_directory = dir.display().to_string().into();
                window.set_form(form);
                self.refresh_backups();
            }
            Msg::ReportsFolder(None) | Msg::BackupsFolder(None) => {}
            Msg::Save => self.save_settings(),
            Msg::Cancel => {
                let _ = window.hide();
                let (look, lang) = settings.before;
                self.restyle(look, lang);
            }
        }
    }

    /// Writes the dialog's values, switches autostart, and applies them.
    fn save_settings(&mut self) {
        let Some(settings) = &self.forms.settings else {
            return;
        };
        let form = settings.window.get_form();
        let mut prefs = match prefs_of(&form, &self.prefs) {
            Ok(prefs) => prefs,
            Err(invalid) => {
                settings
                    .window
                    .set_error(tr(self.lang, invalid.key()).into());
                return;
            }
        };
        let mut errors = Vec::new();
        if let Some(entry) = &settings.autostart {
            let enabled = entry.is_enabled().unwrap_or(!form.autostart);
            if enabled != form.autostart {
                let switched = if form.autostart {
                    entry.enable()
                } else {
                    entry.disable()
                };
                if let Err(e) = switched {
                    errors.push(format!("{}: {e}", entry.location()));
                    prefs.start_with_windows = enabled;
                }
            }
        }
        if let Err(e) = prefs::save(&self.paths.preferences(), &prefs) {
            errors.push(format!("{}: {e}", self.paths.preferences().display()));
        }
        let _ = settings.window.hide();
        self.apply_prefs(prefs);
        for error in errors {
            self.show_error(&error);
        }
    }

    /// Makes `prefs` the app's preferences: the timer's rules, the look and the language.
    pub(crate) fn apply_prefs(&mut self, prefs: Preferences) {
        self.timer
            .set_rules(TimerRules::from_prefs(&prefs, self.zone));
        let (look, lang) = (Look::from_prefs(&prefs), app_language(&prefs));
        self.prefs = prefs;
        self.restyle(look, lang);
        self.relabel_settings();
        self.refresh_forms();
        self.refresh_history();
    }

    /// The texts of the settings dialog that Rust writes: states, frequencies, the limit
    /// switch, the last backup.
    pub(crate) fn relabel_settings(&mut self) {
        let Some(settings) = &self.forms.settings else {
            return;
        };
        let window = &settings.window;
        let form = window.get_form();
        let lang = Lang::from_code(&window.global::<crate::Tr>().get_lang());
        let states: Vec<SharedString> = State::ALL
            .iter()
            .map(|s| state_label(*s, lang).into())
            .collect();
        window.set_states(ModelRc::new(VecModel::from(states)));
        let frequencies: Vec<SharedString> = frequencies(self.prefs.backup_frequency_days)
            .into_iter()
            .map(|d| frequency_label(d, lang).into())
            .collect();
        window.set_frequencies(ModelRc::new(VecModel::from(frequencies)));
        window.set_compliance_label(compliance_label(&form.max_hours, lang).into());
        window.set_last_backup(last_backup_text(self.prefs.last_backup_date, lang).into());
    }

    /// The backup folder the dialog shows, else the configured one, else the default.
    pub(crate) fn backup_dir(&self) -> PathBuf {
        let typed = self
            .forms
            .settings
            .as_ref()
            .filter(|s| s.window.window().is_visible())
            .and_then(|s| folder_of(&s.window.get_form().backup_directory));
        typed
            .or_else(|| self.prefs.backup_directory.clone())
            .unwrap_or_else(|| self.paths.backups_dir())
    }

    #[cfg(feature = "dev-hooks")]
    pub(crate) fn dev_settings(&mut self, rest: &str) {
        // settings state <CODE> | settings autostart <on|off>
        self.open_settings();
        let Some(settings) = &self.forms.settings else {
            return;
        };
        let mut form = settings.window.get_form();
        match rest.split_once(' ') {
            Some(("state", code)) => match State::from_code(code) {
                Some(state) => {
                    form.state = State::ALL.iter().position(|s| *s == state).unwrap_or(0) as i32
                }
                None => return eprintln!("dev: unknown state {code}"),
            },
            Some(("autostart", on)) => form.autostart = on == "on",
            _ => return eprintln!("dev: settings state <CODE> | settings autostart <on|off>"),
        }
        settings.window.set_form(form);
        self.settings_msg(Msg::Save);
    }
}

fn wire(window: &SettingsWindow) {
    use crate::shell::Msg as AppMsg;
    window.on_look_changed(|| post(AppMsg::Settings(Msg::LookChanged)));
    window.on_hours_changed(|| post(AppMsg::Settings(Msg::HoursChanged)));
    window.on_browse_reports(|| post(AppMsg::Settings(Msg::BrowseReports)));
    window.on_browse_backups(|| post(AppMsg::Settings(Msg::BrowseBackups)));
    window.on_backup_now(|| post(AppMsg::Backup(crate::backup::Msg::Create)));
    window.on_restore(|| post(AppMsg::Backup(crate::backup::Msg::Restore)));
    window.on_delete_backup(|| post(AppMsg::Backup(crate::backup::Msg::Delete)));
    window.on_refresh_backups(|| post(AppMsg::Backup(crate::backup::Msg::Refresh)));
    window.on_save(|| post(AppMsg::Settings(Msg::Save)));
    window.on_cancel(|| post(AppMsg::Settings(Msg::Cancel)));
    window.on_show_timer(|| post(AppMsg::Command(Command::ShowTimer)));
    window.window().on_close_requested(|| {
        post(AppMsg::Settings(Msg::Cancel));
        CloseRequestResponse::HideWindow
    });
}

#[cfg(test)]
mod tests;
