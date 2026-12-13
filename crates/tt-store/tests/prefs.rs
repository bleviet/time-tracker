mod common;

use std::fs;

use common::Scratch;
use serde_json::{Value, json};
use tt_core::calendar::State;
use tt_core::model::{LanguagePref, Preferences, PrefsNotice};
use tt_store::prefs::{self, Loaded};

const PYTHON_FILE: &str =
    r#"{"german_state": "BY", "language": "de", "auto_pause_threshold_minutes": 0}"#;

fn written(path: &std::path::Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn missing_files_give_defaults_and_write_nothing() {
    let scratch = Scratch::new("prefs-missing");
    let json = scratch.path("user_prefs.json");
    let yaml = scratch.path("settings.yaml");
    let loaded = prefs::load(&json, Some(&yaml)).unwrap();
    assert_eq!(
        loaded,
        Loaded {
            prefs: Preferences::default(),
            notices: vec![]
        }
    );
    assert!(!json.exists());
}

#[test]
fn python_file_without_yaml_is_read_in_place_unchanged() {
    let scratch = Scratch::new("prefs-python");
    let json = scratch.path("user_prefs.json");
    fs::write(&json, PYTHON_FILE).unwrap();
    let loaded = prefs::load(&json, Some(&scratch.path("settings.yaml"))).unwrap();
    assert_eq!(loaded.prefs.language, LanguagePref::De);
    assert_eq!(
        loaded.prefs.auto_pause_threshold_minutes, 0,
        "a stored value is kept"
    );
    assert_eq!(fs::read_to_string(&json).unwrap(), PYTHON_FILE);
}

#[test]
fn yaml_fills_missing_keys_once_and_json_wins() {
    // Quirk 8: the settings dialog wrote JSON while the tray read YAML.
    let scratch = Scratch::new("prefs-merge");
    let json = scratch.path("user_prefs.json");
    let yaml = scratch.path("settings.yaml");
    fs::write(&json, PYTHON_FILE).unwrap();
    fs::write(
        &yaml,
        "german_state: NW\nwork_hours_per_day: 7.8\nunknown_key: 1\n",
    )
    .unwrap();

    let first = prefs::load(&json, Some(&yaml)).unwrap();
    assert_eq!(first.prefs.german_state, State::BY, "the JSON value wins");
    assert_eq!(
        first.prefs.work_hours_per_day, 7.8,
        "YAML fills a missing key"
    );
    assert!(first.notices.is_empty());
    let file = written(&json);
    assert_eq!(file["version"], json!(2));
    assert_eq!(file["work_hours_per_day"], json!(7.8));
    assert!(!scratch.path("user_prefs.json.tmp").exists());

    fs::write(&yaml, "work_hours_per_day: 6.0\n").unwrap();
    let second = prefs::load(&json, Some(&yaml)).unwrap();
    assert_eq!(second, first, "the YAML is read once");
}

#[test]
fn yaml_alone_creates_the_json_file() {
    let scratch = Scratch::new("prefs-yaml-only");
    let json = scratch.path("data/user_prefs.json");
    let yaml = scratch.path("settings.yaml");
    fs::write(
        &yaml,
        "german_state: SN\nauto_pause_threshold_minutes: 10\n",
    )
    .unwrap();
    let loaded = prefs::load(&json, Some(&yaml)).unwrap();
    assert_eq!(loaded.prefs.german_state, State::SN);
    assert_eq!(loaded.prefs.auto_pause_threshold_minutes, 10);
    assert_eq!(written(&json)["german_state"], json!("SN"));
}

#[test]
fn unreadable_json_is_reported_and_left_for_the_user() {
    let scratch = Scratch::new("prefs-corrupt");
    let json = scratch.path("user_prefs.json");
    let yaml = scratch.path("settings.yaml");
    fs::write(&json, r#"{"language": "de","#).unwrap();
    fs::write(&yaml, "german_state: NW\n").unwrap();
    let loaded = prefs::load(&json, Some(&yaml)).unwrap();
    assert_eq!(loaded.prefs.german_state, State::NW);
    assert_eq!(loaded.prefs.language, LanguagePref::Auto);
    assert_eq!(
        loaded.notices,
        [PrefsNotice::Unreadable {
            file: json.display().to_string()
        }]
    );
    assert_eq!(fs::read_to_string(&json).unwrap(), r#"{"language": "de","#);
}

#[test]
fn unreadable_yaml_is_reported_once() {
    let scratch = Scratch::new("prefs-bad-yaml");
    let json = scratch.path("user_prefs.json");
    let yaml = scratch.path("settings.yaml");
    fs::write(&yaml, "german_state: [unclosed\n").unwrap();
    let first = prefs::load(&json, Some(&yaml)).unwrap();
    assert_eq!(
        first.notices,
        [PrefsNotice::Unreadable {
            file: yaml.display().to_string()
        }]
    );
    assert_eq!(first.prefs, Preferences::default());
    assert!(prefs::load(&json, Some(&yaml)).unwrap().notices.is_empty());
}

#[test]
fn invalid_field_keeps_the_others() {
    // Quirk 23: Python reset every field when one was invalid.
    let scratch = Scratch::new("prefs-invalid");
    let json = scratch.path("user_prefs.json");
    fs::write(&json, r#"{"language": "de", "font_scale": 5.0}"#).unwrap();
    let loaded = prefs::load(&json, None).unwrap();
    assert_eq!(loaded.prefs.language, LanguagePref::De);
    assert_eq!(loaded.prefs.font_scale, Preferences::default().font_scale);
    assert_eq!(
        loaded.notices,
        [PrefsNotice::InvalidField {
            field: "font_scale".to_owned(),
            value: json!(5.0)
        }]
    );
}

#[test]
fn saved_preferences_load_back() {
    let scratch = Scratch::new("prefs-save");
    let json = scratch.path("user_prefs.json");
    let changed = Preferences {
        german_state: State::HH,
        accounting_columns: vec!["Kostenstelle".to_owned()],
        ..Preferences::default()
    };
    prefs::save(&json, &changed).unwrap();
    prefs::save(&json, &changed).unwrap();
    let loaded = prefs::load(&json, Some(&scratch.path("settings.yaml"))).unwrap();
    assert_eq!(loaded.prefs, changed);
    assert!(loaded.notices.is_empty());
    assert_eq!(written(&json)["version"], json!(2));
}
