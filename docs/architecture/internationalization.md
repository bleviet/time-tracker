# Internationalization (i18n)

The app is in English and German. The language comes from the preferences (`language`), else from the OS locale; changing it in Settings relabels every window at once.

## Where the texts live

- `tests/golden/expected/i18n/{en,de}.json`: the Python app's texts, recorded by the former `tests/golden/generate.py` (frozen since PR 15). Never edit them by hand.
- `tests/golden/expected-rust/i18n/{en,de}.json`: the full tables the Rust app uses, the Python texts plus the keys only the Rust app has. Add new keys here, in both files.
- `crates/tt-core/build.rs` picks the files and `tt_core::i18n` embeds them. `tr(lang, key)` returns the text, or the key itself when it is missing, as Python's `tr()` did; `tr_args(lang, key, args)` fills `{name}` placeholders.

The files use sorted keys, a one-space indent, UTF-8 without escapes, and a trailing newline. Keys are grouped by window or feature (`settings.*`, `history.*`, `first_run.*`).

## In the windows

- Slint windows read texts through the `Tr` global in `crates/tt-app/ui/widgets.slint`: `Tr.t("settings.title")`. Rust answers its `lookup` callback from `tt_core::i18n` and sets its `lang` property (`apply_lang!` in `crates/tt-app/src/forms.rs`). Every binding that calls `Tr.t` depends on `lang`, so setting it relabels the window.
- Texts built in Rust (the tray menu, notices, the history window's labels, reports) call `tr` or `tr_args` with the current `Lang` and are rebuilt after a language change.
- Dates and numbers follow the language, for example `dd.mm.yyyy` and a decimal comma in German.

## Checks

- `cargo test -p tt-golden` checks that every key of the tables looks up to its text through `tr`.
- Tests in `crates/tt-app/src/forms.rs`, `crates/tt-app/src/history/tests.rs` and `crates/tt-app/src/first_run/tests.rs` check that the keys the windows use exist in both languages.

## Adding a language

1. Add a variant to `tt_core::i18n::Lang`, with its code in `from_code` and `code`.
2. Add `tests/golden/expected-rust/i18n/<code>.json` with every key, and add the code to the list in `crates/tt-core/build.rs` and the table in `tt_core::i18n`.
3. Add the language to the settings dialog's list and to `config::language` in `crates/tt-app/src/config.rs`, which maps the OS locale.
