//! The preferences file, `user_prefs.json`, read in place where the Python app keeps it.
//!
//! The Python app also read `settings.yaml` for some settings (quirk 8). The first load of a
//! file the Python app wrote merges that YAML in and writes the result with `"version": 2`,
//! so later loads read the JSON file alone. The Python app ignores the extra keys.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::Path;

use serde::Serialize;
use serde_json::{Map, Value};
use tt_core::model::{Preferences, PrefsNotice};

/// The `version` this module writes. Files from the Python app have no `version`.
pub const FORMAT_VERSION: i64 = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    pub prefs: Preferences,
    /// What to tell the user: unreadable files and fields that fell back to their default.
    pub notices: Vec<PrefsNotice>,
}

enum Source {
    Missing,
    Unreadable,
    Fields(Map<String, Value>),
}

fn read(path: &Path, parse: fn(&str) -> Option<Value>) -> io::Result<Source> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Source::Missing),
        Err(e) if e.kind() == ErrorKind::InvalidData => return Ok(Source::Unreadable),
        Err(e) => return Err(e),
    };
    Ok(match parse(&text) {
        Some(Value::Object(fields)) => Source::Fields(fields),
        _ => Source::Unreadable,
    })
}

fn parse_json(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}

/// An empty YAML file holds no settings, as in the Python app.
fn parse_yaml(text: &str) -> Option<Value> {
    match serde_yaml::from_str(text).ok()? {
        Value::Null => Some(Value::Object(Map::new())),
        value => Some(value),
    }
}

/// Loads the preferences from `json` (normally `user_prefs.json`).
///
/// While `json` has no `"version": 2`, the settings in `legacy_yaml` (the old
/// `settings.yaml` in the user config folder, never one in the working directory, quirk 9)
/// fill the keys `json` lacks. When that YAML file exists, the merged result is saved to
/// `json`, unless `json` itself is unreadable: an unreadable file stays for the user to see.
///
/// Missing files are not errors. Only failing to read or write a file that exists is.
pub fn load(json: &Path, legacy_yaml: Option<&Path>) -> io::Result<Loaded> {
    let unreadable = |path: &Path| PrefsNotice::Unreadable {
        file: path.display().to_string(),
    };
    let json_source = read(json, parse_json)?;
    let already_merged = matches!(&json_source, Source::Fields(fields)
        if fields.get("version").and_then(Value::as_i64) >= Some(FORMAT_VERSION));
    let yaml_source = match legacy_yaml {
        Some(path) if !already_merged => read(path, parse_yaml)?,
        _ => Source::Missing,
    };

    let mut fields = Map::new();
    let mut notices = Vec::new();
    match &yaml_source {
        Source::Fields(yaml) => fields.extend(yaml.clone()),
        Source::Unreadable => notices.extend(legacy_yaml.map(unreadable)),
        Source::Missing => {}
    }
    match &json_source {
        Source::Fields(json_fields) => fields.extend(json_fields.clone()),
        Source::Unreadable => notices.push(unreadable(json)),
        Source::Missing => {}
    }
    let (prefs, invalid) = Preferences::from_fields(&fields);
    notices.extend(invalid);

    let yaml_found = !matches!(yaml_source, Source::Missing);
    if yaml_found && !matches!(json_source, Source::Unreadable) {
        save(json, &prefs)?;
    }
    Ok(Loaded { prefs, notices })
}

#[derive(Serialize)]
struct FileContent<'a> {
    version: i64,
    #[serde(flatten)]
    prefs: &'a Preferences,
}

/// Writes `prefs` to `path` through a temporary file, so a crash leaves the old file or the
/// new one, never half of one.
pub fn save(path: &Path, prefs: &Preferences) -> io::Result<()> {
    let mut text = serde_json::to_string_pretty(&FileContent {
        version: FORMAT_VERSION,
        prefs,
    })?;
    text.push('\n');
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    let mut temp_name = path.as_os_str().to_owned();
    temp_name.push(".tmp");
    let temp = Path::new(&temp_name);
    let mut file = File::create(temp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(temp, path)
}
