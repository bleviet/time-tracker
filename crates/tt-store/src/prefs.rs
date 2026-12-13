//! The preferences file, and the one-time import of the Python app's preferences.
//!
//! The app keeps its own `user_prefs.json`, written with `"version": 2`. The Python app kept
//! some settings in `settings.yaml` too (quirk 8): [`import_python`] merges both into one
//! [`Preferences`] at the first start and writes nothing, so the Python files stay as they are.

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

/// Loads the app's preferences file. A missing file gives the defaults. Only failing to read
/// a file that exists is an error.
pub fn load(json: &Path) -> io::Result<Loaded> {
    merge(json, None)
}

/// Reads the Python app's `user_prefs.json` with its `settings.yaml` (from the user config
/// folder, never the working directory, quirk 9) filling the keys the JSON lacks. Writes
/// nothing: the caller saves the result as the app's own file.
pub fn import_python(json: &Path, settings_yaml: &Path) -> io::Result<Loaded> {
    merge(json, Some(settings_yaml))
}

fn merge(json: &Path, yaml: Option<&Path>) -> io::Result<Loaded> {
    let unreadable = |path: &Path| PrefsNotice::Unreadable {
        file: path.display().to_string(),
    };
    let mut fields = Map::new();
    let mut notices = Vec::new();
    let sources = yaml
        .map(|path| (path, parse_yaml as fn(&str) -> Option<Value>))
        .into_iter()
        .chain([(json, parse_json as fn(&str) -> Option<Value>)]);
    for (path, parse) in sources {
        match read(path, parse)? {
            Source::Fields(found) => fields.extend(found),
            Source::Unreadable => notices.push(unreadable(path)),
            Source::Missing => {}
        }
    }
    let (prefs, invalid) = Preferences::from_fields(&fields);
    notices.extend(invalid);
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
