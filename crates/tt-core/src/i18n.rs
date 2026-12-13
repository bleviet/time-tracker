//! UI text in English and German.
//!
//! The tables are the Python app's `TRANSLATIONS` from the golden fixtures, plus the keys only
//! the Rust app has, from the overlay in `tests/golden/expected-rust/i18n/`. `build.rs` picks
//! the files. Lookups behave like Python's `tr()`: a missing key returns the key itself.

use std::collections::HashMap;
use std::fmt::{Display, Write};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    En,
    De,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::En, Lang::De];

    /// Unsupported codes fall back to English, as Python's `set_language` does.
    pub fn from_code(code: &str) -> Lang {
        match code {
            "de" => Lang::De,
            _ => Lang::En,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::De => "de",
        }
    }
}

type Table = HashMap<String, String>;

fn table(lang: Lang) -> &'static Table {
    static TABLES: OnceLock<[Table; 2]> = OnceLock::new();
    let [en, de] = TABLES.get_or_init(|| {
        let parse = |json: &str| -> Table {
            serde_json::from_str(json).expect("i18n table is a JSON object of strings")
        };
        [
            parse(include_str!(env!("TT_I18N_EN"))),
            parse(include_str!(env!("TT_I18N_DE"))),
        ]
    });
    match lang {
        Lang::En => en,
        Lang::De => de,
    }
}

/// The text for `key`, or `key` itself when the table lacks it.
pub fn tr(lang: Lang, key: &str) -> &str {
    table(lang).get(key).map_or(key, String::as_str)
}

/// The text for `key` with `{name}` and `{name:.Nf}` placeholders filled from `args`.
///
/// As in Python's `tr(key, **kwargs)`, a placeholder without an argument or with an
/// unsupported format spec leaves the whole text unformatted.
pub fn tr_args(lang: Lang, key: &str, args: &[(&str, &dyn Display)]) -> String {
    let text = tr(lang, key);
    fill(text, args).unwrap_or_else(|| text.to_owned())
}

fn fill(text: &str, args: &[(&str, &dyn Display)]) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let close = open + rest[open..].find('}')?;
        let field = &rest[open + 1..close];
        let (name, spec) = field.split_once(':').unwrap_or((field, ""));
        let (_, value) = args.iter().find(|(arg, _)| *arg == name)?;
        if spec.is_empty() {
            write!(out, "{value}").ok()?;
        } else {
            let digits: usize = spec.strip_prefix('.')?.strip_suffix('f')?.parse().ok()?;
            write!(out, "{value:.digits$}").ok()?;
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_up_both_languages() {
        assert_eq!(tr(Lang::En, "acc_edit.title_new"), "New Accounting Profile");
        assert_eq!(tr(Lang::De, "acc_edit.title_new"), "Neues Profil");
    }

    #[test]
    fn missing_key_returns_the_key() {
        for lang in Lang::ALL {
            assert_eq!(tr(lang, "no.such.key"), "no.such.key");
            assert_eq!(
                tr_args(lang, "no.such.key", &[("name", &"x")]),
                "no.such.key"
            );
        }
    }

    #[test]
    fn unsupported_language_code_is_english() {
        assert_eq!(Lang::from_code("de"), Lang::De);
        assert_eq!(Lang::from_code("fr"), Lang::En);
        assert_eq!(Lang::from_code("auto"), Lang::En);
    }

    #[test]
    fn fills_named_placeholders() {
        assert_eq!(
            tr_args(Lang::De, "acc_mgmt.confirm_del_msg", &[("name", &"Apollo")]),
            "Profil 'Apollo' löschen?"
        );
    }

    #[test]
    fn fixed_precision_matches_python_format() {
        // Expected strings from Python: '{minutes:.1f}'.format(minutes=v).
        for (minutes, shown) in [
            (6.25, "6.2"),
            (6.35, "6.3"),
            (0.05, "0.1"),
            (12.75, "12.8"),
            (2.0, "2.0"),
        ] {
            assert_eq!(
                tr_args(Lang::En, "interruption.message", &[("minutes", &minutes)]),
                format!("You were away for {shown} minutes.")
            );
        }
    }

    #[test]
    fn missing_argument_leaves_text_unformatted() {
        assert_eq!(
            tr_args(Lang::En, "acc_mgmt.confirm_del_msg", &[("other", &1)]),
            "Delete profile '{name}'?"
        );
        assert_eq!(
            tr_args(Lang::En, "acc_mgmt.confirm_del_msg", &[]),
            "Delete profile '{name}'?"
        );
    }
}
