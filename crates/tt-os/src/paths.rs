//! Where the Python app keeps its files, so the Rust app opens the same data in place.
//!
//! Sources: `app/infra/db.py` (database), `app/infra/repository.py` `UserRepository` (prefs next to
//! the database), `app/services/backup_service.py` (backups under the data dir),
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

    pub fn database(&self) -> PathBuf {
        self.data_dir.join("timetracker.db")
    }

    pub fn preferences(&self) -> PathBuf {
        self.data_dir.join("user_prefs.json")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.data_dir.join("backups")
    }

    /// Legacy YAML settings. The Python app first tries `config/settings.yaml` under its working dir.
    pub fn settings_yaml(&self) -> PathBuf {
        self.config_dir.join("settings.yaml")
    }

    pub fn report_settings_yaml(&self) -> PathBuf {
        self.config_dir.join("report_settings.yaml")
    }

    /// Lock file for the single-instance guard. New in the Rust app.
    pub fn instance_lock(&self) -> PathBuf {
        self.data_dir.join("timetracker.lock")
    }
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
    fn windows_uses_appdata_timetracker_for_everything() {
        let p = DataPaths::resolve(
            Os::Windows,
            env(&[("APPDATA", "/fake/Roaming"), ("HOME", "/nope")]),
        )
        .unwrap();
        assert_eq!(
            p.database(),
            PathBuf::from("/fake/Roaming/TimeTracker/timetracker.db")
        );
        assert_eq!(
            p.preferences(),
            PathBuf::from("/fake/Roaming/TimeTracker/user_prefs.json")
        );
        assert_eq!(
            p.backups_dir(),
            PathBuf::from("/fake/Roaming/TimeTracker/backups")
        );
        assert_eq!(
            p.settings_yaml(),
            PathBuf::from("/fake/Roaming/TimeTracker/settings.yaml")
        );
        assert_eq!(
            p.report_settings_yaml(),
            PathBuf::from("/fake/Roaming/TimeTracker/report_settings.yaml")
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
        assert_eq!(
            p.database(),
            PathBuf::from("/home/u/.local/share/timetracker/timetracker.db")
        );
        assert_eq!(
            p.preferences(),
            PathBuf::from("/home/u/.local/share/timetracker/user_prefs.json")
        );
        assert_eq!(
            p.backups_dir(),
            PathBuf::from("/home/u/.local/share/timetracker/backups")
        );
        assert_eq!(
            p.settings_yaml(),
            PathBuf::from("/home/u/.config/timetracker/settings.yaml")
        );
        assert_eq!(
            p.report_settings_yaml(),
            PathBuf::from("/home/u/.config/timetracker/report_settings.yaml")
        );
    }

    #[test]
    fn macos_matches_the_python_app_which_uses_the_linux_layout() {
        let p = DataPaths::resolve(Os::MacOs, env(&[("HOME", "/Users/u")])).unwrap();
        assert_eq!(
            p.database(),
            PathBuf::from("/Users/u/.local/share/timetracker/timetracker.db")
        );
        assert_eq!(
            p.settings_yaml(),
            PathBuf::from("/Users/u/.config/timetracker/settings.yaml")
        );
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
