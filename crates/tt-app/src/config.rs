//! Command line, language, time zone and look: what the shell decides once at startup.

use std::ffi::OsString;
use std::path::PathBuf;

use chrono_tz::Tz;
use slint::language::ColorScheme;
use tt_core::i18n::Lang;
use tt_core::model::{LanguagePref, Preferences, Theme};
use tt_os::{DataPaths, MissingEnv};

pub const USAGE: &str = "usage: tt-app [--data-dir <dir>] [--measure]
  --data-dir <dir>  use <dir> as the data and config folder (for tests): the app keeps its
                    files in <dir>/rust and imports a Python app's files found in <dir>
  --measure         print startup times and quit after the first frame";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub data_dir: Option<PathBuf>,
    pub measure: bool,
}

impl Options {
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Options, String> {
        let mut options = Options::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--measure") => options.measure = true,
                Some("--data-dir") => {
                    let dir = args.next().ok_or("--data-dir needs a folder")?;
                    options.data_dir = Some(dir.into());
                }
                _ => return Err(format!("unknown argument {arg:?}")),
            }
        }
        Ok(options)
    }

    /// The folders the Python app uses, or `--data-dir` for both data and config. The app's
    /// own folder is inside the data folder.
    pub fn paths(&self) -> Result<DataPaths, MissingEnv> {
        match &self.data_dir {
            Some(dir) => Ok(DataPaths {
                data_dir: dir.clone(),
                config_dir: dir.clone(),
            }),
            None => DataPaths::current(),
        }
    }
}

/// The preference, or the OS language when it is `auto`: German for any `de` locale, as the
/// Python app decided.
pub fn language(pref: LanguagePref, os_locale: Option<&str>) -> Lang {
    pref.lang().unwrap_or(match os_locale {
        Some(locale) if locale.to_ascii_lowercase().starts_with("de") => Lang::De,
        _ => Lang::En,
    })
}

/// The OS time zone. The Python app's data is in Berlin time, so that is the fallback.
pub fn zone() -> Tz {
    iana_time_zone::get_timezone()
        .ok()
        .and_then(|name| name.parse().ok())
        .unwrap_or(tt_store::LEGACY_ZONE)
}

/// Theme and font scale for every window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// `None` follows the system.
    pub scheme: Option<ColorScheme>,
    pub font_scale: f32,
}

impl Look {
    pub fn from_prefs(prefs: &Preferences) -> Look {
        Look {
            scheme: match prefs.theme {
                Theme::Light => Some(ColorScheme::Light),
                Theme::Dark => Some(ColorScheme::Dark),
                Theme::Auto => None,
            },
            font_scale: prefs.font_scale.get() as f32,
        }
    }
}

/// Applies a [`Look`] to a window component.
#[macro_export]
macro_rules! apply_look {
    ($component:expr, $look:expr) => {{
        use slint::ComponentHandle as _;
        let look: $crate::config::Look = $look;
        $component
            .global::<$crate::Style>()
            .set_font_scale(look.font_scale);
        if let Some(scheme) = look.scheme {
            $component
                .global::<$crate::Palette>()
                .set_color_scheme(scheme);
        }
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_follows_a_german_os_locale_and_falls_back_to_english() {
        assert_eq!(language(LanguagePref::Auto, Some("de-DE")), Lang::De);
        assert_eq!(language(LanguagePref::Auto, Some("de_AT.UTF-8")), Lang::De);
        assert_eq!(language(LanguagePref::Auto, Some("en-US")), Lang::En);
        assert_eq!(language(LanguagePref::Auto, Some("fr-FR")), Lang::En);
        assert_eq!(language(LanguagePref::Auto, None), Lang::En);
    }

    #[test]
    fn a_chosen_language_wins_over_the_os() {
        assert_eq!(language(LanguagePref::En, Some("de-DE")), Lang::En);
        assert_eq!(language(LanguagePref::De, Some("en-US")), Lang::De);
    }

    #[test]
    fn parses_the_data_dir_and_measure_flags() {
        let args = ["--data-dir", "scratch", "--measure"].map(OsString::from);
        let options = Options::parse(args).unwrap();
        assert_eq!(options.data_dir, Some(PathBuf::from("scratch")));
        assert!(options.measure);
        let paths = options.paths().unwrap();
        assert_eq!(
            paths.database(),
            PathBuf::from("scratch/rust/timetracker.db")
        );
        assert_eq!(
            paths.python().database,
            PathBuf::from("scratch/timetracker.db")
        );
        assert_eq!(
            paths.python().settings_yaml,
            PathBuf::from("scratch/settings.yaml")
        );
        assert!(Options::parse([OsString::from("--data-dir")]).is_err());
        assert!(Options::parse([OsString::from("--bogus")]).is_err());
    }

    #[test]
    fn look_maps_the_theme_and_font_scale() {
        let prefs = Preferences {
            theme: Theme::Dark,
            font_scale: 1.3.try_into().unwrap(),
            ..Default::default()
        };
        let look = Look::from_prefs(&prefs);
        assert_eq!(look.scheme, Some(ColorScheme::Dark));
        assert!((look.font_scale - 1.3).abs() < 1e-6);
        let auto = Look::from_prefs(&Preferences::default());
        assert_eq!(auto.scheme, None);
    }
}
