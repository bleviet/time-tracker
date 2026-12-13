//! Where the app keeps its files, and where the Python app keeps its own.
//!
//! The app keeps every file it writes in one folder, [`DataPaths::app_dir`], inside the Python
//! app's data folder. It reads the Python app's files ([`DataPaths::python`]) at its first
//! start and never writes them, so the Python app keeps working on its own data.
//!
//! Python sources: `app/infra/db.py` (database), `app/infra/repository.py` `UserRepository`
//! (prefs next to the database), `app/services/backup_service.py` (backups under the data dir),
//! `app/infra/config.py` (`settings.yaml`) and `app/ui/report_window.py` (`report_settings.yaml`).
//! macOS uses the Linux paths because the Python app only checks `os.name == 'nt'`. Like the
//! Python app, Linux ignores `XDG_DATA_HOME` and `XDG_CONFIG_HOME`.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    Linux,
    MacOs,
}

impl Os {
    #[cfg(windows)]
    pub const CURRENT: Os = Os::Windows;
    #[cfg(target_os = "macos")]
    pub const CURRENT: Os = Os::MacOs;
    #[cfg(not(any(windows, target_os = "macos")))]
    pub const CURRENT: Os = Os::Linux;
}

/// An environment variable the OS's paths need is unset or empty.
#[derive(Debug, PartialEq, Eq)]
pub struct MissingEnv(pub &'static str);

impl fmt::Display for MissingEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "environment variable {} is not set", self.0)
    }
}

impl std::error::Error for MissingEnv {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataPaths {
    /// `%APPDATA%\TimeTracker` or `~/.local/share/timetracker`.
    pub data_dir: PathBuf,
    /// `%APPDATA%\TimeTracker` (Python writes `timetracker`; NTFS ignores case) or `~/.config/timetracker`.
    pub config_dir: PathBuf,
}

/// Reads one variable through `env`, treating empty as unset.
pub(crate) fn require(
    env: &impl Fn(&str) -> Option<OsString>,
    key: &'static str,
) -> Result<PathBuf, MissingEnv> {
    env(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or(MissingEnv(key))
}

impl DataPaths {
    /// Resolves the paths for `os` from environment lookups, so tests can pass a fake environment.
    pub fn resolve(os: Os, env: impl Fn(&str) -> Option<OsString>) -> Result<Self, MissingEnv> {
        Ok(match os {
            Os::Windows => {
                let dir = require(&env, "APPDATA")?.join("TimeTracker");
                DataPaths {
                    data_dir: dir.clone(),
                    config_dir: dir,
                }
            }
            Os::Linux | Os::MacOs => {
                let home = require(&env, "HOME")?;
                DataPaths {
                    data_dir: home.join(".local").join("share").join("timetracker"),
                    config_dir: home.join(".config").join("timetracker"),
                }
            }
        })
    }

    /// The paths for this process's OS and environment.
    pub fn current() -> Result<Self, MissingEnv> {
        Self::resolve(Os::CURRENT, |k| std::env::var_os(k))
    }

    /// The folder of the app's own files: `rust` in the data folder.
    pub fn app_dir(&self) -> PathBuf {
        self.data_dir.join("rust")
    }

    pub fn database(&self) -> PathBuf {
        self.app_dir().join("timetracker.db")
    }

    pub fn preferences(&self) -> PathBuf {
        self.app_dir().join(PREFERENCES_FILE)
    }

    /// What the report window remembers.
    pub fn report_settings(&self) -> PathBuf {
        self.app_dir().join("report_settings.yaml")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.app_dir().join("backups")
    }

    /// Lock file for [`crate::InstanceGuard`].
    pub fn instance_lock(&self) -> PathBuf {
        self.app_dir().join("timetracker.lock")
    }

    /// The Python app's files, for reading only.
    pub fn python(&self) -> PythonFiles {
        PythonFiles {
            database: self.data_dir.join("timetracker.db"),
            preferences: self.data_dir.join(PREFERENCES_FILE),
            settings_yaml: self.config_dir.join("settings.yaml"),
            report_settings_yaml: self.config_dir.join("report_settings.yaml"),
            backups_dir: self.data_dir.join("backups"),
        }
    }
}

/// The preferences file's name, in the app's folder as in the Python app's, so tools that
/// look for it beside a database find it in both.
pub const PREFERENCES_FILE: &str = "user_prefs.json";

/// Where the Python app keeps its files. The app reads them and never writes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PythonFiles {
    pub database: PathBuf,
    pub preferences: PathBuf,
    /// Legacy YAML settings. The Python app first tried `config/settings.yaml` under its
    /// working dir; only the user config folder's file counts (quirk 9).
    pub settings_yaml: PathBuf,
    pub report_settings_yaml: PathBuf,
    /// The default backup folder. A `backup_directory` in the Python preferences overrides it.
    pub backups_dir: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
        move |k| {
            pairs
                .iter()
                .find(|(name, _)| *name == k)
                .map(|(_, v)| OsString::from(v))
        }
    }

    #[test]
    fn windows_keeps_both_apps_under_appdata_timetracker() {
        let p = DataPaths::resolve(
            Os::Windows,
            env(&[("APPDATA", "/fake/Roaming"), ("HOME", "/nope")]),
        )
        .unwrap();
        let own = PathBuf::from("/fake/Roaming/TimeTracker/rust");
        assert_eq!(p.app_dir(), own);
        assert_eq!(p.database(), own.join("timetracker.db"));
        assert_eq!(p.preferences(), own.join("user_prefs.json"));
        assert_eq!(p.report_settings(), own.join("report_settings.yaml"));
        assert_eq!(p.backups_dir(), own.join("backups"));
        assert_eq!(p.instance_lock(), own.join("timetracker.lock"));
        let python = PathBuf::from("/fake/Roaming/TimeTracker");
        assert_eq!(
            p.python(),
            PythonFiles {
                database: python.join("timetracker.db"),
                preferences: python.join("user_prefs.json"),
                settings_yaml: python.join("settings.yaml"),
                report_settings_yaml: python.join("report_settings.yaml"),
                backups_dir: python.join("backups"),
            }
        );
    }

    #[test]
    fn linux_uses_home_not_xdg() {
        let e = env(&[
            ("HOME", "/home/u"),
            ("XDG_DATA_HOME", "/xdg/data"),
            ("XDG_CONFIG_HOME", "/xdg/cfg"),
        ]);
        let p = DataPaths::resolve(Os::Linux, e).unwrap();
        let data = PathBuf::from("/home/u/.local/share/timetracker");
        let config = PathBuf::from("/home/u/.config/timetracker");
        assert_eq!(p.database(), data.join("rust/timetracker.db"));
        assert_eq!(p.preferences(), data.join("rust/user_prefs.json"));
        assert_eq!(p.report_settings(), data.join("rust/report_settings.yaml"));
        assert_eq!(p.backups_dir(), data.join("rust/backups"));
        assert_eq!(
            p.python(),
            PythonFiles {
                database: data.join("timetracker.db"),
                preferences: data.join("user_prefs.json"),
                settings_yaml: config.join("settings.yaml"),
                report_settings_yaml: config.join("report_settings.yaml"),
                backups_dir: data.join("backups"),
            }
        );
    }

    #[test]
    fn macos_matches_the_python_app_which_uses_the_linux_layout() {
        let p = DataPaths::resolve(Os::MacOs, env(&[("HOME", "/Users/u")])).unwrap();
        assert_eq!(
            p.database(),
            PathBuf::from("/Users/u/.local/share/timetracker/rust/timetracker.db")
        );
        assert_eq!(
            p.python().database,
            PathBuf::from("/Users/u/.local/share/timetracker/timetracker.db")
        );
        assert_eq!(
            p.python().settings_yaml,
            PathBuf::from("/Users/u/.config/timetracker/settings.yaml")
        );
    }

    #[test]
    fn no_file_of_the_app_is_a_file_of_the_python_app() {
        for os in [Os::Windows, Os::Linux, Os::MacOs] {
            let p = DataPaths::resolve(os, env(&[("APPDATA", "/r"), ("HOME", "/h")])).unwrap();
            let own = [
                p.database(),
                p.preferences(),
                p.report_settings(),
                p.backups_dir(),
                p.instance_lock(),
            ];
            let python = p.python();
            for path in own {
                assert!(path.starts_with(p.app_dir()), "{path:?}");
                for theirs in [
                    &python.database,
                    &python.preferences,
                    &python.settings_yaml,
                    &python.report_settings_yaml,
                ] {
                    assert!(!path.starts_with(theirs), "{path:?} inside {theirs:?}");
                }
                assert!(!path.starts_with(&python.backups_dir), "{path:?}");
            }
        }
    }

    #[test]
    fn missing_or_empty_variable_is_an_error() {
        assert_eq!(
            DataPaths::resolve(Os::Windows, env(&[("HOME", "/h")])),
            Err(MissingEnv("APPDATA"))
        );
        assert_eq!(
            DataPaths::resolve(Os::Linux, env(&[("HOME", "")])),
            Err(MissingEnv("HOME"))
        );
        assert_eq!(
            DataPaths::resolve(Os::MacOs, env(&[])),
            Err(MissingEnv("HOME"))
        );
    }
}
