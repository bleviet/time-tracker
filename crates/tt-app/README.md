# tt-app

The desktop app: tray icon, floating timer window, interruption dialog. Slint 1.18 on the winit backend with the software renderer only, selected in code (`tt_app::select_backend`), so no `SLINT_BACKEND` value changes it.

## Layout

| Path | What |
|---|---|
| `src/main.rs` | Parses the options and calls `tt_app::run`. |
| `src/lib.rs` | Startup: instance guard, first-start import, preferences, tray icon, store and timer startup, timer window, lock monitor, event loop. |
| `src/first_run.rs` | The first start: copies a Python app's database, preferences and report settings into the app's folder (`prepare`), then the notice and the task kind questions (`App::welcome`). Tests in `src/first_run/tests.rs`. |
| `src/shell.rs` | `App`: all state on the UI thread. `Msg` is everything that can happen; `post` sends one from any thread, `dispatch` runs one on the UI thread. After each message `render` brings the tray and the timer window up to date. |
| `src/view.rs` | Pure view model: `Snapshot` to tray icon, tooltip, timer texts; `react` maps each timer `Effect` to what the shell shows. Tests in `src/view/tests.rs`. |
| `src/commands.rs` | `Command`, the registry behind the tray menu and the timer window's context menu. |
| `src/day.rs` | The tasks, today's entries and the recent tasks the views read, reloaded after each change. |
| `src/suggest.rs` | Task suggestions for the task input. |
| `src/history.rs`, `src/history/` | The history window. `history.rs`: the month grid, day panel and form as pure functions over `tt_core::history`, and `Model`, which runs the window's changes (asking, stopping the timer, undo) on the store. `window.rs`: fills `ui/history.slint` and turns its callbacks into `history::Msg`. Tests in `history/tests.rs`. |
| `src/config.rs` | Command-line options, language, time zone, and the look (`apply_look!`). |
| `src/tray/` | `Tray`: `tray-icon` on Windows and macOS (`menu_tray.rs`), `ksni` on Linux (`sni.rs`), and notifications. |
| `src/ui.rs` | Window placement, dragging, raising; the winit hook that keeps tool windows out of the taskbar. |
| `src/platform.rs` | The work area and the process start time (for `--measure`). |
| `src/forms.rs` | `Forms`: the report, settings, task and accounting windows and the shared question; `apply_lang!`, the native file dialogs (`rfd`). |
| `src/reports.rs`, `src/settings.rs`, `src/tasks.rs`, `src/accounting.rs`, `src/backup.rs` | One window or feature each: a pure view model tested in `src/<name>/tests.rs`, then the `App` methods that fill the window and handle its `Msg`. |
| `src/dev.rs` | Scripted live tests, only with `--features dev-hooks`. |
| `ui/app.slint` | Exports every window. `style.slint` has the shared `Style` global, `AppKeys` (Ctrl+Shift+T) and `IconButton`. `widgets.slint` has the `Tr` global, `SectionTitle` and `Hint`. |

## Adding a window (PRs 11 and 12)

1. Write `ui/<window>.slint` with an `export component <Name> inherits Window`. Wrap its content in `AppKeys { show-timer => { root.show-timer(); } ... }` so Ctrl+Shift+T works from it, and set `default-font-size: Style.font-size; background: Palette.background;`. Add one `export { <Name> } from "<window>.slint";` line to `ui/app.slint`.
2. Write `src/<window>.rs` (or `src/<window>/`) with the window's view model as pure functions over store data, tested without a window, and a small part that fills and wires the Slint component.
3. Handle its command in `App::run_command` in `src/shell.rs`: create the component once, `apply_look!(window, self.look)`, place it with `ui::place(..., Place::Center)`, show it. Callbacks that change data `post` a `Msg`; after a change call `reload_day` so the tray, the timer window, the menus and the history window see it.
4. Store errors go to `App::show_error`; questions use the `MessageDialog` the shell already has, or `Forms::confirm` with a `Question` whose `on_yes` is the `Msg` to run.
5. Texts: `Tr.t("key")` in Slint follows a language change at once after `apply_lang!(window, lang)`. Add new keys to `tests/golden/expected-rust/i18n/{en,de}.json`; `forms::tests` checks the keys of the PR 12 windows.

The tray menu and the context menu pick the command up with no other change: both come from `commands::tray_menu`.

## Options

`tt-app [--data-dir <dir>] [--measure]`

- `--data-dir <dir>` uses `<dir>` as the data and the config folder instead of the user's: the app's files go to `<dir>/rust`, and a Python app's `timetracker.db`, `user_prefs.json`, `settings.yaml` and `report_settings.yaml` in `<dir>` are imported on the first start. Use it for every test run; a `<dir>` with only `rust/` in it starts with the app's own data.
- `--measure` prints `MEASURE main_ms=... prefs_ms=... tray_ms=... backend_ms=... store_ms=... window_ms=... paint_ms=...` (milliseconds since the process was created) and quits after the first presented frame of the timer window.

## Checks

- `cargo test -p tt-app`: view model, menus, suggestions, day totals, options.
- `cargo run -p tt-app --example shots -- <out-dir> tests/golden/inputs/seed.sqlite [font-scale]`: every window and dialog as PNG, English and German, light and dark, plus the tray icons.
- `cargo run -p tt-app --example history_shots -- <out-dir> tests/golden/inputs/seed.sqlite tests/golden/inputs/user_prefs.json [font-scale]`: the history window on March 2026, a day with warnings, the manual entry dialog, the question before a status replaces work, and the report window Generate Report opens, English and German, light and dark.
- `cargo run -p tt-app --example history_month -- <db copy> <user_prefs.json> <YYYY-MM> <now>`: what the history window shows for each day of a month, as JSON in the shape of the `regulations/` fixtures, to compare a real database with the Python window or `derive_history_overlays.py`.
- `history ...` lines of a dev-hooks control file drive the history window (`src/history/window.rs`, `dev::run`); `history open` and `history month` print `MEASURE history_open_ms` and `MEASURE history_month_ms` at their frame. Budget: open the window and show a month under 50 ms.
- `scripts/live-lock.ps1` (Windows, a `--features dev-hooks` build): start a task, post the session lock, move the clock 6 minutes, unlock, answer the interruption dialog; then check the database rows.
- `scripts/measure-startup.ps1` (Windows, release build): cold and warm launches to the tray icon and the first frame. Budget: p90 under 100 ms to the tray and under 150 ms to the first frame.
- `scripts/first-run.ps1 -Source <Python data folder copy> -Scratch <dir> [-App <exe>] [-Cli <exe>]` (Windows, release build): copies the folder to `<dir>\Roaming\TimeTracker`, starts the app with `APPDATA` pointing there, and checks that the first start imports (row counts and kinds equal the Python copy's by `tt-cli db info`), leaves every Python file byte-identical, and that the second start imports nothing. Never point `-Source` at the real `%APPDATA%\TimeTracker`: the script copies it, but a copy of private data stays in `<dir>`.
- `message ok` in a dev-hooks control file closes the message dialog, as the first start's notice; then `state` shows `forms=confirm` while a task kind question is open, and `confirm yes` answers it.

## Packaging

Scripts in `packaging/` write the release artifacts to `target/dist`; `.github/workflows/release.yml` runs all three on a `v<version>` tag and attaches the files to a GitHub release. Icons come from `packaging/icons` (copied from `app/assets`).

| OS | Command | Artifacts | Tools |
|---|---|---|---|
| Windows | `packaging\windows\build.ps1 -WixBin <dir>` | per-user `.msi`, portable `.zip` | `cargo-wix`, WiX 3 binaries zip (no install) |
| Linux | `packaging/linux/build.sh` | `.deb`, `.AppImage` | `cargo-deb`, `appimagetool` |
| macOS | `packaging/macos/build.sh` | `.dmg` with a universal `Time Tracker.app` | Xcode command line tools |

- The MSI installs to `%LOCALAPPDATA%\Programs\TimeTracker` without elevation, with a Start menu shortcut and a Settings > Apps entry. `packaging\windows\test-install.ps1 -Msi <msi> -Seed <db> -Scratch <dir>` installs it, runs the installed exe with `--data-dir`, uninstalls and checks nothing is left; `-Keep` leaves it installed for `scripts/measure-startup.ps1 -Exe <installed exe>`.
- `build.rs` embeds the exe icon and version info (`winresource`, needs `rc.exe` from the Windows SDK) next to the manifest.
- The macOS app sets `LSUIElement`, so it has a menu bar icon and no Dock icon.
- Nothing is signed: the release workflow's signing steps wait for the repository variable `SIGN_RELEASES` and the secrets listed at the top of the workflow.
