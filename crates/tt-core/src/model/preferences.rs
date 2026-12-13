use std::path::PathBuf;

use chrono::{NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::calendar::State;
use crate::i18n::{Lang, tr_args};

/// Every user setting, with the keys the Python app's `user_prefs.json` uses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preferences {
    #[serde(with = "state_code")]
    pub german_state: State,
    pub respect_holidays: bool,
    pub respect_weekends: bool,
    pub accounting_columns: Vec<String>,
    pub auto_pause_on_lock: bool,
    pub ask_on_unlock: bool,
    /// Locks up to this long count as work without a prompt.
    pub auto_pause_threshold_minutes: u32,
    /// What a longer lock counts as when `ask_on_unlock` is off (quirk 13).
    pub unlock_default: UnlockDefault,
    pub default_report_template: String,
    pub reports_directory: Option<PathBuf>,
    pub show_seconds_in_tray: bool,
    pub minimize_to_tray: bool,
    pub start_with_windows: bool,
    pub theme: Theme,
    pub font_scale: FontScale,
    pub language: LanguagePref,
    pub work_hours_per_day: f64,
    pub enable_german_compliance: bool,
    pub check_breaks: bool,
    pub check_rest_periods: bool,
    pub max_daily_hours: f64,
    pub backup_enabled: bool,
    pub backup_frequency_days: u32,
    #[serde(with = "hours_minutes")]
    pub backup_time: NaiveTime,
    pub backup_directory: Option<PathBuf>,
    pub backup_retention_count: u32,
    pub last_backup_date: Option<NaiveDate>,
}

impl Default for Preferences {
    fn default() -> Preferences {
        Preferences {
            german_state: State::BY,
            respect_holidays: true,
            respect_weekends: true,
            accounting_columns: Vec::new(),
            auto_pause_on_lock: true,
            ask_on_unlock: true,
            auto_pause_threshold_minutes: 5,
            unlock_default: UnlockDefault::Break,
            default_report_template: "monthly_report.txt".to_owned(),
            reports_directory: None,
            show_seconds_in_tray: true,
            minimize_to_tray: true,
            start_with_windows: false,
            theme: Theme::Auto,
            font_scale: FontScale(1.0),
            language: LanguagePref::Auto,
            work_hours_per_day: 8.0,
            enable_german_compliance: false,
            check_breaks: false,
            check_rest_periods: false,
            max_daily_hours: 10.0,
            backup_enabled: false,
            backup_frequency_days: 7,
            backup_time: NaiveTime::from_hms_opt(9, 0, 0).expect("valid time"),
            backup_directory: None,
            backup_retention_count: 5,
            last_backup_date: None,
        }
    }
}

impl Preferences {
    /// Reads the fields of a parsed settings file one by one (quirk 23).
    ///
    /// Unknown keys are ignored. A known key whose value has the wrong type or lies outside
    /// the field's range keeps the default and adds a [`PrefsNotice::InvalidField`].
    pub fn from_fields(fields: &Map<String, Value>) -> (Preferences, Vec<PrefsNotice>) {
        let defaults = match serde_json::to_value(Preferences::default()) {
            Ok(Value::Object(map)) => map,
            _ => unreachable!("Preferences serializes to an object"),
        };
        // A value is valid when the defaults with only that value replaced still parse. Fields
        // have no rules across each other, so the valid values also parse together.
        let parses =
            |map: Map<String, Value>| serde_json::from_value::<Preferences>(Value::Object(map));
        let mut accepted = defaults.clone();
        let mut notices = Vec::new();
        for (key, value) in fields.iter().filter(|(key, _)| defaults.contains_key(*key)) {
            let mut candidate = defaults.clone();
            candidate.insert(key.clone(), value.clone());
            if parses(candidate).is_ok() {
                accepted.insert(key.clone(), value.clone());
            } else {
                notices.push(PrefsNotice::InvalidField {
                    field: key.clone(),
                    value: value.clone(),
                });
            }
        }
        let prefs = parses(accepted).expect("each accepted value parses on its own");
        (prefs, notices)
    }
}

/// Something the user should hear about after loading the settings.
#[derive(Clone, Debug, PartialEq)]
pub enum PrefsNotice {
    /// A settings file could not be parsed, so none of its values were used.
    Unreadable { file: String },
    /// A field had a value of the wrong type or outside its range, so it uses its default.
    InvalidField { field: String, value: Value },
}

impl PrefsNotice {
    pub fn text(&self, lang: Lang) -> String {
        match self {
            PrefsNotice::Unreadable { file } => {
                tr_args(lang, "prefs.unreadable", &[("file", file)])
            }
            PrefsNotice::InvalidField { field, .. } => {
                tr_args(lang, "prefs.invalid_field", &[("field", field)])
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UnlockDefault {
    Work,
    Break,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Light,
    Dark,
    /// Follow the system.
    Auto,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LanguagePref {
    /// Follow the system language.
    Auto,
    En,
    De,
}

impl LanguagePref {
    /// The chosen language, or `None` to follow the system.
    pub fn lang(self) -> Option<Lang> {
        match self {
            LanguagePref::Auto => None,
            LanguagePref::En => Some(Lang::En),
            LanguagePref::De => Some(Lang::De),
        }
    }
}

/// A font scale factor from 0.5 to 2.0, the range of the settings dialog.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct FontScale(f64);

impl FontScale {
    pub const MIN: f64 = 0.5;
    pub const MAX: f64 = 2.0;

    pub fn get(self) -> f64 {
        self.0
    }
}

impl TryFrom<f64> for FontScale {
    type Error = String;

    fn try_from(value: f64) -> Result<FontScale, String> {
        if (FontScale::MIN..=FontScale::MAX).contains(&value) {
            Ok(FontScale(value))
        } else {
            Err(format!(
                "font scale {value} is outside {} to {}",
                FontScale::MIN,
                FontScale::MAX
            ))
        }
    }
}

impl From<FontScale> for f64 {
    fn from(scale: FontScale) -> f64 {
        scale.0
    }
}

/// The two-letter code, such as `BY`.
mod state_code {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    use crate::calendar::State;

    pub fn serialize<S: Serializer>(state: &State, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(state.code())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<State, D::Error> {
        let code = String::deserialize(deserializer)?;
        State::from_code(&code).ok_or_else(|| D::Error::custom(format!("unknown state {code:?}")))
    }
}

/// `HH:MM`, as the Python app writes `backup_time`.
mod hours_minutes {
    use chrono::NaiveTime;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    const FORMAT: &str = "%H:%M";

    pub fn serialize<S: Serializer>(time: &NaiveTime, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&time.format(FORMAT))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<NaiveTime, D::Error> {
        let text = String::deserialize(deserializer)?;
        NaiveTime::parse_from_str(&text, FORMAT).map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fields(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(map) => map,
            _ => panic!("not an object"),
        }
    }

    #[test]
    fn invalid_field_falls_back_alone_with_a_notice() {
        let (prefs, notices) = Preferences::from_fields(&fields(json!({
            "language": "de",
            "font_scale": 5.0,
            "work_hours_per_day": 7.5,
        })));
        assert_eq!(prefs.language, LanguagePref::De);
        assert_eq!(prefs.work_hours_per_day, 7.5);
        assert_eq!(prefs.font_scale, Preferences::default().font_scale);
        assert_eq!(
            notices,
            [PrefsNotice::InvalidField {
                field: "font_scale".to_owned(),
                value: json!(5.0)
            }]
        );
    }

    #[test]
    fn values_outside_each_domain_are_invalid() {
        let bad = json!({
            "german_state": "XX",
            "theme": "blue",
            "language": "fr",
            "unlock_default": "maybe",
            "auto_pause_threshold_minutes": -1,
            "backup_time": "9am",
            "last_backup_date": "yesterday",
            "font_scale": 0.4,
            "respect_holidays": "yes",
            "accounting_columns": "Cost Center",
        });
        let (prefs, notices) = Preferences::from_fields(&fields(bad.clone()));
        assert_eq!(prefs, Preferences::default());
        let invalid: Vec<&str> = notices
            .iter()
            .map(|notice| match notice {
                PrefsNotice::InvalidField { field, .. } => field.as_str(),
                PrefsNotice::Unreadable { .. } => panic!("{notice:?}"),
            })
            .collect();
        let mut expected: Vec<&str> = bad
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        expected.sort();
        assert_eq!(invalid, expected);
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let (prefs, notices) =
            Preferences::from_fields(&fields(json!({"theme": "dark", "removed_setting": true})));
        assert_eq!(prefs.theme, Theme::Dark);
        assert!(notices.is_empty());
    }

    #[test]
    fn every_field_reads_back_what_it_wrote() {
        let prefs = Preferences {
            german_state: State::NW,
            respect_holidays: false,
            respect_weekends: false,
            accounting_columns: vec!["Cost Center".to_owned()],
            auto_pause_on_lock: false,
            ask_on_unlock: false,
            auto_pause_threshold_minutes: 12,
            unlock_default: UnlockDefault::Work,
            default_report_template: "x.txt".to_owned(),
            reports_directory: Some(PathBuf::from("/r")),
            show_seconds_in_tray: false,
            minimize_to_tray: false,
            start_with_windows: true,
            theme: Theme::Light,
            font_scale: FontScale(1.5),
            language: LanguagePref::De,
            work_hours_per_day: 7.8,
            enable_german_compliance: true,
            check_breaks: true,
            check_rest_periods: true,
            max_daily_hours: 9.5,
            backup_enabled: true,
            backup_frequency_days: 2,
            backup_time: NaiveTime::from_hms_opt(17, 45, 0).unwrap(),
            backup_directory: Some(PathBuf::from("/b")),
            backup_retention_count: 3,
            last_backup_date: NaiveDate::from_ymd_opt(2026, 10, 30),
        };
        let written = serde_json::to_value(&prefs).unwrap();
        assert_eq!(written["backup_time"], json!("17:45"));
        assert_eq!(written["last_backup_date"], json!("2026-10-30"));
        let (read, notices) = Preferences::from_fields(&fields(written));
        assert_eq!(read, prefs);
        assert!(notices.is_empty());
    }

    #[test]
    fn defaults_follow_the_decisions() {
        let prefs = Preferences::default();
        assert_eq!(prefs.auto_pause_threshold_minutes, 5, "quirk 14");
        assert_eq!(prefs.unlock_default, UnlockDefault::Break, "quirk 13");
    }

    #[test]
    fn notices_read_in_both_languages() {
        let invalid = PrefsNotice::InvalidField {
            field: "font_scale".to_owned(),
            value: json!(5.0),
        };
        let unreadable = PrefsNotice::Unreadable {
            file: "user_prefs.json".to_owned(),
        };
        for lang in Lang::ALL {
            assert!(invalid.text(lang).contains("font_scale"));
            assert!(unreadable.text(lang).contains("user_prefs.json"));
            assert!(!invalid.text(lang).contains('{'));
        }
        assert_ne!(invalid.text(Lang::En), invalid.text(Lang::De));
    }
}
