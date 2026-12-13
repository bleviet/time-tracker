//! What the report, settings, task and accounting windows share: their texts, the yes/no
//! question, native file dialogs, and opening a folder.
//!
//! [`Forms`] holds those windows, each created on first use. Their labels come from the `Tr`
//! global in `ui/widgets.slint`, which [`apply_lang!`] points at `tt_core::i18n`.

use std::future::Future;
use std::path::{Path, PathBuf};

use slint::{CloseRequestResponse, ComponentHandle};
use tt_core::i18n::{Lang, tr};

use crate::config::Look;
use crate::shell::{Msg, post};
use crate::ui::{self, Place};
use crate::{MessageDialog, apply_look};

/// Points a window's `Tr` global at the i18n tables in `lang`.
#[macro_export]
macro_rules! apply_lang {
    ($component:expr, $lang:expr) => {{
        use slint::ComponentHandle as _;
        let lang: tt_core::i18n::Lang = $lang;
        let global = $component.global::<$crate::Tr>();
        global.on_lookup(|key, code| {
            tt_core::i18n::tr(tt_core::i18n::Lang::from_code(&code), &key).into()
        });
        global.set_lang(lang.code().into());
    }};
}

/// The windows of this module, each created when first opened.
#[derive(Default)]
pub struct Forms {
    pub reports: Option<crate::reports::Reports>,
    pub settings: Option<crate::settings::Settings>,
    pub tasks: Option<crate::tasks::Tasks>,
    pub accounting: Option<crate::accounting::AccountingPanel>,
    pub confirm: Confirm,
    /// Checks every 30 minutes whether a scheduled backup is due.
    pub backup_timer: slint::Timer,
}

impl Forms {
    /// The windows that exist, by name.
    pub fn windows(&self) -> Vec<(&'static str, &slint::Window)> {
        [
            ("reports", self.reports.as_ref().map(|w| w.window.window())),
            (
                "settings",
                self.settings.as_ref().map(|w| w.window.window()),
            ),
            ("tasks", self.tasks.as_ref().map(|w| w.window.window())),
            (
                "accounting",
                self.accounting.as_ref().map(|w| w.window.window()),
            ),
            ("confirm", self.confirm.dialog.as_ref().map(|d| d.window())),
        ]
        .into_iter()
        .filter_map(|(name, window)| Some((name, window?)))
        .collect()
    }

    /// Puts the look and the language on every window that exists.
    pub fn restyle(&self, look: Look, lang: Lang) {
        if let Some(w) = &self.reports {
            apply_look!(w.window, look);
            apply_lang!(w.window, lang);
        }
        if let Some(w) = &self.settings {
            apply_look!(w.window, look);
            apply_lang!(w.window, lang);
        }
        if let Some(w) = &self.tasks {
            apply_look!(w.window, look);
            apply_lang!(w.window, lang);
        }
        if let Some(w) = &self.accounting {
            apply_look!(w.window, look);
            apply_lang!(w.window, lang);
        }
        if let Some(d) = &self.confirm.dialog {
            apply_look!(d, look);
        }
    }
}

impl crate::shell::App {
    /// Reloads the tables of the task and accounting windows after the data changed.
    pub(crate) fn refresh_forms(&mut self) {
        self.refresh_tasks();
        self.refresh_accounting();
    }
}

/// A question with two answers. The yes answer runs the message given with the question.
#[derive(Default)]
pub struct Confirm {
    dialog: Option<MessageDialog>,
    on_yes: Option<Msg>,
}

/// What [`Confirm::ask`] shows.
pub struct Question {
    pub heading: String,
    pub message: String,
    pub yes: String,
    pub no: String,
    pub on_yes: Msg,
}

impl Question {
    /// A Yes/No question in `lang`.
    pub fn yes_no(lang: Lang, heading: &str, message: String, on_yes: Msg) -> Question {
        Question {
            heading: heading.to_owned(),
            message,
            yes: tr(lang, "dialog.yes").to_owned(),
            no: tr(lang, "dialog.no").to_owned(),
            on_yes,
        }
    }
}

impl Confirm {
    pub fn ask(&mut self, look: Look, question: Question) {
        if self.dialog.is_none() {
            let dialog = match MessageDialog::new() {
                Ok(dialog) => dialog,
                Err(e) => {
                    eprintln!("question: {e}");
                    return;
                }
            };
            apply_look!(dialog, look);
            dialog.set_question(true);
            dialog.on_answer(|yes| post(Msg::Confirm(yes)));
            dialog.on_show_timer(|| post(Msg::Command(crate::commands::Command::ShowTimer)));
            dialog.window().on_close_requested(|| {
                post(Msg::Confirm(false));
                CloseRequestResponse::HideWindow
            });
            self.dialog = Some(dialog);
        }
        let Some(dialog) = &self.dialog else {
            return;
        };
        dialog.set_heading(question.heading.into());
        dialog.set_message(question.message.into());
        dialog.set_yes_label(question.yes.into());
        dialog.set_no_label(question.no.into());
        let window = dialog.window();
        let (width, height) = (dialog.get_natural_width(), dialog.get_natural_height());
        // The dialog is reused, so it takes the height of each new message.
        window.set_size(slint::LogicalSize::new(width, height));
        if !window.is_visible() {
            ui::place(window, width, height, Place::Center);
        }
        let _ = dialog.show();
        ui::raise(window);
        self.on_yes = Some(question.on_yes);
    }

    /// Closes the question. Returns its message when the answer was yes.
    pub fn answer(&mut self, yes: bool) -> Option<Msg> {
        if let Some(dialog) = &self.dialog {
            let _ = dialog.hide();
        }
        let on_yes = self.on_yes.take();
        if yes { on_yes } else { None }
    }

    pub fn is_open(&self) -> bool {
        self.dialog
            .as_ref()
            .is_some_and(|d| d.window().is_visible())
    }
}

/// Shows a window of a form, centered the first time.
pub fn show(window: &slint::Window, width: f32, height: f32) {
    if !window.is_visible() {
        ui::place(window, width, height, Place::Center);
    }
    let _ = window.show();
    ui::raise(window);
}

/// Waits for a native file dialog on a helper thread and posts `reply` with its answer, so
/// the UI keeps running. The dialog starts on the calling thread, the UI thread, which macOS
/// requires.
pub fn wait_for_dialog<F>(dialog: F, reply: impl FnOnce(Option<PathBuf>) -> Msg + Send + 'static)
where
    F: Future<Output = Option<rfd::FileHandle>> + Send + 'static,
{
    std::thread::spawn(move || {
        let path = pollster::block_on(dialog).map(|file| file.path().to_path_buf());
        post(reply(path));
    });
}

/// A file dialog over `window`, starting in `dir` when it exists.
pub fn file_dialog(
    window: &slint::Window,
    title: &str,
    dir: Option<&Path>,
) -> rfd::AsyncFileDialog {
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title(title)
        .set_parent(&window.window_handle());
    if let Some(dir) = dir.filter(|dir| dir.is_dir()) {
        dialog = dialog.set_directory(dir);
    }
    dialog
}

/// Opens `dir` in the system's file manager.
pub fn open_folder(dir: &Path) -> std::io::Result<()> {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(dir)
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use tt_core::i18n::{Lang, tr};

    /// The keys in `Tr.t("...")` of the window files and in `tr(.., "...")` and
    /// `tr_args(.., "...")` of their modules.
    fn keys_used() -> Vec<(String, String)> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let files = [
            "ui/widgets.slint",
            "ui/reports.slint",
            "ui/settings.slint",
            "ui/tasks.slint",
            "ui/accounting.slint",
            "src/forms.rs",
            "src/reports.rs",
            "src/settings.rs",
            "src/tasks.rs",
            "src/accounting.rs",
            "src/backup.rs",
        ];
        let mut keys = Vec::new();
        for file in files {
            let text = std::fs::read_to_string(root.join(file)).unwrap();
            for start in [
                "Tr.t(\"",
                "\"weekday.",
                "\"month.",
                "tr(lang, \"",
                "tr(self.lang, \"",
                "tr_args(lang, \"",
                "tr_args(self.lang, \"",
            ] {
                for (at, _) in text.match_indices(start) {
                    let skip = if start.starts_with('"') {
                        1
                    } else {
                        start.len()
                    };
                    let rest = &text[at + skip..];
                    if let Some(end) = rest.find('"') {
                        keys.push((file.to_owned(), rest[..end].to_owned()));
                    }
                }
            }
        }
        keys
    }

    #[test]
    fn every_text_key_of_the_forms_exists_in_both_languages() {
        let keys = keys_used();
        assert!(keys.len() > 150, "found only {} keys", keys.len());
        let missing: Vec<String> = keys
            .iter()
            .filter(|(_, key)| !key.contains('{') && !key.ends_with('.'))
            .flat_map(|(file, key)| {
                Lang::ALL
                    .into_iter()
                    .filter(move |lang| tr(*lang, key) == key)
                    .map(move |lang| format!("{file}: {key} ({lang:?})"))
            })
            .collect();
        assert!(missing.is_empty(), "missing texts:\n{}", missing.join("\n"));
    }
}
