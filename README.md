# Time Tracker

A tray app that tracks working time per task, with German holidays, the German working time rules (ArbZG), and a question about the time you were away when you unlock your screen. Written in Rust with a Slint UI on its software renderer: the tray icon shows about 40 ms after a cold start on Windows.

## Features

- **Tray icon and timer window**: type a task name and press Enter; the window shows the task's time and the day's total. The tray menu starts your recent tasks.
- **Screen lock**: locking the screen pauses the timer. On unlock the app asks whether the time away was work or a break. Short locks (under 5 minutes by default) count as work.
- **History**: a month calendar with day colors and holidays, the day's entries to add, edit and delete, vacation and sickness days, undo, and ArbZG warnings (daily limit, breaks, rest time).
- **Reports**: monthly matrix CSV, detailed CSV and Excel workbook, in English or German, with marked time off and excluded tasks.
- **Task kinds**: each task counts as work, vacation, sickness, pause or other time off.
- **Accounting profiles**: book tasks to cost centers or projects with your own attribute columns.
- **Backups**: scheduled and manual JSON backups, and restore.
- **Settings**: language (English, German), light, dark or system theme, font size, German state, daily target and limit, autostart at login.
- **Windows, Linux and macOS** (macOS builds are type-checked only so far).

## Install

The release workflow (`.github/workflows/release.yml`) builds these from a `v*` tag; [docs/deployment.md](docs/deployment.md) says how to build them locally. Nothing is signed yet, so Windows SmartScreen and macOS Gatekeeper warn on first start.

| OS | File | How |
|---|---|---|
| Windows 10, 11 | `TimeTracker-<version>-windows-x86_64.msi` | Double-click. Installs for your user only to `%LOCALAPPDATA%\Programs\TimeTracker`, no admin rights, Start menu entry "Time Tracker". Remove it in Settings > Apps. |
| Windows | `TimeTracker-<version>-windows-x86_64.zip` | Unzip anywhere and run `tt-app.exe`. |
| Debian, Ubuntu | `timetracker_<version>-1_amd64.deb` | `sudo apt install ./timetracker_<version>-1_amd64.deb`, then start "Time Tracker" from the app menu or run `tt-app`. |
| Other Linux | `TimeTracker-<version>-x86_64.AppImage` | `chmod +x` it and run it. |
| macOS 12+ | `TimeTracker-<version>-macos-universal.dmg` | Drag "Time Tracker" to Applications. The app lives in the menu bar, not the Dock. |

On Linux the tray icon needs a StatusNotifierItem host: KDE has one; GNOME needs the AppIndicator extension.

### Run from source

```sh
cargo run -p tt-app
```

This debug build optimizes the dependencies, so it runs about as fast as the shipped one and rebuilds in seconds after a change. `--release` builds what the packages ship, with link-time optimization: a change costs minutes to rebuild.

Rust 1.93 (pinned in `rust-toolchain.toml`). Linux also needs the development packages for X11 or Wayland, xkbcommon, fontconfig and D-Bus.

## Your data

The app keeps all its files in one folder:

| OS | Folder |
|---|---|
| Windows | `%APPDATA%\TimeTracker\rust` |
| Linux, macOS | `~/.local/share/timetracker/rust` |

It holds `timetracker.db` (SQLite), `user_prefs.json` (every setting), `report_settings.yaml` (what the report window remembers), `backups/` (unless you pick another backup folder) and a lock file that keeps a second copy of the app from starting.

### Moving from the Python app

The folder above lives inside the Python app's data folder (`%APPDATA%\TimeTracker`, or `~/.local/share/timetracker` with settings in `~/.config/timetracker`). On its first start the app:

1. copies the Python app's `timetracker.db` into its own folder and converts the copy (times to UTC, a kind per task),
2. copies the settings from `user_prefs.json`, with the old `settings.yaml` merged in, and the report window's `report_settings.yaml`,
3. tells you once where the copy went, and asks about each task whose name suggests another kind, such as "Bildungsurlaub" (vacation), which the Python reports guessed from the name.

The Python app's files stay exactly as they were, and the app never writes them. You can go back to the Python app at any time; it sees nothing you tracked in the new app, and the new app sees nothing you track in the Python app after the copy. Do not run both: quit the Python app before the first start, and if a task is still running there, the notice says so.

The copy is made once. If it fails, the app says why, leaves nothing behind and tries again at the next start. To copy again later (for example after using the Python app for a while), quit the app and delete its `rust` folder; the next start copies the Python data again and the new app's own entries are gone.

The restore list in Settings > Backup also shows the Python app's backups, marked "previous Time Tracker". You can restore them; the app does not delete them.

## Using the app

- **Start a task**: type its name in the timer window and press Enter, or pick a suggestion, or choose a recent task in the tray menu. A new name creates the task; an archived one asks to restore it. Starting another task stops the current one.
- **Stop**: the stop button, the tray menu, or the timer window's context menu (right-click, on Windows and macOS).
- **Show or hide the window**: click the tray icon, or use Show/Hide in the tray menu. Escape and the Hide button hide it; Ctrl+Shift+T brings the timer window up from any window of the app.
- **History**: tray menu > History. Click a day, then Vacation, Sickness, Time Off or Work day under its date (a right-click on the day offers the same). Select an entry, then Edit or Delete below the table (or right-click it). Undo, or Ctrl+Z, takes back the last change. Manage Tasks, Manage Accounting and Generate Report open from there too.
- **Reports**: tray menu > Generate Report. Choose vacation, sickness or time off, then click the days to mark. Tick tasks to exclude them, pick the report type and language, and save.
- **Settings**: tray menu > Settings, with tabs General, Working Time and Backup. Changes to language, theme and font size show at once; Cancel undoes them.

## What changed compared with the Python app

The Rust app reproduces the Python app's results except where the operator decided to fix a known problem. [tests/golden/DEVIATIONS.md](tests/golden/DEVIATIONS.md) lists every difference with its reason. The main ones:

- Starts in tens of milliseconds instead of about two seconds, with no splash screen.
- Archived tasks keep counting in reports, history and backups.
- Vacation and sickness count toward the daily target, so a vacation day has no negative overtime; work on tasks without an accounting profile counts in the totals.
- A task's kind, not a guess from its name, decides how its time counts.
- An entry across midnight counts on each day for its part of it.
- Reports use the German state from the settings; German Excel reports have German day names.
- Daylight saving switches count the real hours; a crash loses at most 10 seconds.
- One preferences file; an invalid setting falls back alone, with a notice.
- Backups keep every table, archived tasks included; old backups still restore.

## Building and developing

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The workspace has six crates: `tt-core` (domain logic, no I/O), `tt-store` (SQLite, preferences, backups), `tt-os` (lock monitor, paths, single instance, autostart), `tt-app` (the app), `tt-cli` (a developer tool) and `tt-golden` (the golden fixture tests). [docs/architecture/overview.md](docs/architecture/overview.md) describes them. `tests/golden/` holds the fixtures recorded from the Python app; [tests/golden/README.md](tests/golden/README.md) says how they are compared.

Packaging: [docs/deployment.md](docs/deployment.md). The rewrite plan and its evidence: [docs/rewrite/PLAN.md](docs/rewrite/PLAN.md).

## Troubleshooting

- **No tray icon on Linux**: install a StatusNotifierItem host (GNOME: the AppIndicator extension). The timer window's context menu has every tray command.
- **The app does not start a second time**: one copy already runs; use its tray icon.
- **Start over from the Python data**: quit the app and delete its `rust` folder (see [Your data](#your-data)).

## Python app (legacy)

The Python/PySide6 app was removed from the repository (plan PR 15). Its last version is commit `752d274`: `git checkout 752d274`, then `uv sync` and `uv run main.py`. It uses its own files in `%APPDATA%\TimeTracker` or `~/.local/share/timetracker`, which the Rust app never changes.

## License

MIT. See [LICENSE](LICENSE).
