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
    let defaults = Loaded {
        prefs: Preferences::default(),
        notices: vec![],
    };
    assert_eq!(prefs::import_python(&json, &yaml).unwrap(), defaults);
    assert_eq!(prefs::load(&json).unwrap(), defaults);
    assert!(!json.exists());
}

#[test]
fn python_file_without_yaml_is_read_unchanged() {
    let scratch = Scratch::new("prefs-python");
    let json = scratch.path("user_prefs.json");
    fs::write(&json, PYTHON_FILE).unwrap();
    let loaded = prefs::import_python(&json, &scratch.path("settings.yaml")).unwrap();
    assert_eq!(loaded.prefs.language, LanguagePref::De);
    assert_eq!(
        loaded.prefs.auto_pause_threshold_minutes, 0,
        "a stored value is kept"
    );
    assert_eq!(fs::read_to_string(&json).unwrap(), PYTHON_FILE);
}

#[test]
fn yaml_fills_missing_keys_and_json_wins_without_writing_either() {
    // Quirk 8: the settings dialog wrote JSON while the tray read YAML.
    let scratch = Scratch::new("prefs-merge");
    let json = scratch.path("user_prefs.json");
    let yaml = scratch.path("settings.yaml");
    let yaml_text = "german_state: NW\nwork_hours_per_day: 7.8\nunknown_key: 1\n";
    fs::write(&json, PYTHON_FILE).unwrap();
    fs::write(&yaml, yaml_text).unwrap();

    let imported = prefs::import_python(&json, &yaml).unwrap();
    assert_eq!(
        imported.prefs.german_state,
        State::BY,
        "the JSON value wins"
    );
    assert_eq!(
        imported.prefs.work_hours_per_day, 7.8,
        "YAML fills a missing key"
    );
    assert!(imported.notices.is_empty());
    assert_eq!(fs::read_to_string(&json).unwrap(), PYTHON_FILE);
    assert_eq!(fs::read_to_string(&yaml).unwrap(), yaml_text);
    assert_eq!(fs::read_dir(scratch.path("")).unwrap().count(), 2);
}

#[test]
fn yaml_alone_gives_its_settings() {
    let scratch = Scratch::new("prefs-yaml-only");
    let json = scratch.path("data/user_prefs.json");
    let yaml = scratch.path("settings.yaml");
    fs::write(
        &yaml,
        "german_state: SN\nauto_pause_threshold_minutes: 10\n",
    )
    .unwrap();
    let loaded = prefs::import_python(&json, &yaml).unwrap();
    assert_eq!(loaded.prefs.german_state, State::SN);
    assert_eq!(loaded.prefs.auto_pause_threshold_minutes, 10);
    assert!(!json.exists());
}

#[test]
fn unreadable_json_is_reported_and_left_for_the_user() {
    let scratch = Scratch::new("prefs-corrupt");
    let json = scratch.path("user_prefs.json");
    let yaml = scratch.path("settings.yaml");
    fs::write(&json, r#"{"language": "de","#).unwrap();
    fs::write(&yaml, "german_state: NW\n").unwrap();
    let loaded = prefs::import_python(&json, &yaml).unwrap();
    assert_eq!(loaded.prefs.german_state, State::NW);
    assert_eq!(loaded.prefs.language, LanguagePref::Auto);
    assert_eq!(
        loaded.notices,
        [PrefsNotice::Unreadable {
            file: json.display().to_string()
        }]
    );
    assert_eq!(fs::read_to_string(&json).unwrap(), r#"{"language": "de","#);
    assert_eq!(prefs::load(&json).unwrap().notices, loaded.notices);
}

#[test]
fn unreadable_yaml_is_reported() {
    let scratch = Scratch::new("prefs-bad-yaml");
    let json = scratch.path("user_prefs.json");
    let yaml = scratch.path("settings.yaml");
    fs::write(&yaml, "german_state: [unclosed\n").unwrap();
    let loaded = prefs::import_python(&json, &yaml).unwrap();
    assert_eq!(
        loaded.notices,
        [PrefsNotice::Unreadable {
            file: yaml.display().to_string()
        }]
    );
    assert_eq!(loaded.prefs, Preferences::default());
}

#[test]
fn invalid_field_keeps_the_others() {
    // Quirk 23: Python reset every field when one was invalid.
    let scratch = Scratch::new("prefs-invalid");
    let json = scratch.path("user_prefs.json");
    fs::write(&json, r#"{"language": "de", "font_scale": 5.0}"#).unwrap();
    let loaded = prefs::load(&json).unwrap();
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
    let loaded = prefs::load(&json).unwrap();
    assert_eq!(loaded.prefs, changed);
    assert!(loaded.notices.is_empty());
    assert_eq!(written(&json)["version"], json!(2));
}
