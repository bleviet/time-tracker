//! `settings/`: the preferences file, the one-time merge of the old YAML, and the file the
//! app writes.

use std::path::Path;

use serde_json::{Value, json};
use tt_core::model::{Preferences, PrefsNotice};
use tt_store::prefs::{self, Loaded};

use crate::Check;
use crate::scratch::Scratch;

/// The YAML `generate.py` puts in the user config folder for `user_config_dir_settings_yaml`.
const USER_YAML: &str = "german_state: NW\nwork_hours_per_day: 7.8\nunknown_key: 1\n";

pub fn check(check: &mut Check) {
    settings_yaml(check);
    user_prefs_json(check);
    written_defaults(check);
}

/// Each case of `generate.py` `gen_settings`, as folders: `cwd/` is the working directory,
/// `config/` the user config folder, `data/` the data folder with `user_prefs.json`.
/// `import_python` takes the user config folder's YAML only, so `cwd/config/settings.yaml` has
/// no way in.
fn settings_yaml(check: &mut Check) {
    let scratch = Scratch::new("settings-yaml");
    let mut cases = serde_json::Map::new();
    for (name, cwd_yaml, user_yaml) in [
        (
            "repo_config_settings_yaml",
            Some(include_str!("../../../config/settings.yaml")),
            None,
        ),
        ("no_settings_yaml", None, None),
        ("user_config_dir_settings_yaml", None, Some(USER_YAML)),
    ] {
        if let Some(text) = cwd_yaml {
            scratch.write(&format!("{name}/cwd/config/settings.yaml"), text);
        }
        if let Some(text) = user_yaml {
            scratch.write(&format!("{name}/config/settings.yaml"), text);
        }
        let loaded = prefs::import_python(
            &scratch.path(&format!("{name}/data/user_prefs.json")),
            &scratch.path(&format!("{name}/config/settings.yaml")),
        )
        .expect("preferences import");
        cases.insert(
            name.to_owned(),
            json!({"preferences": preferences(&loaded.prefs), "notices": notices(&loaded)}),
        );
    }
    check.value("settings/settings_yaml.json", &Value::Object(cases));
}

/// Loads the `user_prefs_json` content of each case of the fixture.
fn user_prefs_json(check: &mut Check) {
    let rel = "settings/user_prefs_json.json";
    let expected = check
        .golden()
        .fixture(rel)
        .map_or(Value::Null, |f| f.json());
    let scratch = Scratch::new("settings-prefs");
    let mut cases = serde_json::Map::new();
    for (name, case) in expected.as_object().into_iter().flatten() {
        let content = &case["user_prefs_json"];
        let path = scratch.path(&format!("{name}/user_prefs.json"));
        if let Some(text) = content.as_str() {
            scratch.write(&format!("{name}/user_prefs.json"), text);
        }
        let loaded = prefs::load(&path).expect("preferences load");
        cases.insert(
            name.clone(),
            json!({
                "user_prefs_json": content,
                "loaded": preferences(&loaded.prefs),
                "notices": notices(&loaded),
            }),
        );
    }
    check.value(rel, &Value::Object(cases));
}

fn written_defaults(check: &mut Check) {
    let scratch = Scratch::new("settings-write");
    let path = scratch.path("user_prefs.json");
    prefs::save(&path, &Preferences::default()).expect("preferences save");
    let bytes = std::fs::read(&path).expect("the file was written");
    check.output("settings/user_prefs_written_defaults.json", &bytes);
}

fn preferences(prefs: &Preferences) -> Value {
    serde_json::to_value(prefs).expect("preferences serialize")
}

fn notices(loaded: &Loaded) -> Value {
    let file_name = |file: &str| {
        Path::new(file)
            .file_name()
            .map_or(file.to_owned(), |name| name.to_string_lossy().into_owned())
    };
    loaded
        .notices
        .iter()
        .map(|notice| match notice {
            PrefsNotice::Unreadable { file } => json!({"unreadable": file_name(file)}),
            PrefsNotice::InvalidField { field, value } => {
                json!({"invalid_field": field, "value": value})
            }
        })
        .collect()
}
