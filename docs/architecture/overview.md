# Architecture Overview

The Time Tracker is a Cargo workspace (`Cargo.toml` at the top). The domain logic is pure and knows nothing of SQLite, the OS or the UI; the app crate wires the pieces together on one UI thread.

## Crates

| Crate | Responsibility | Depends on |
|---|---|---|
| `crates/tt-core` | Domain logic as pure functions over plain data, no I/O: the model (`Task`, `TimeEntry`, `TaskKind`, `Preferences`), German holidays (`calendar`), the timer state machine and lock policy (`timer`), counting time per day (`days`), working time rules (`regulations`), the history window's rules (`history`), the reports (`reports`), and the UI texts (`i18n`). The reports come back as bytes; the caller writes the file. | no workspace crate |
| `crates/tt-store` | SQLite through `rusqlite`: the schema and its migration from the Python app's database, the repositories, the preferences file (`prefs`), backup and restore (`backup`), and `copy_database` for the first start. Every call is synchronous. | `tt-core` |
| `crates/tt-os` | The OS: the session lock monitor (WTS messages on Windows, logind and ScreenSaver over D-Bus on Linux, distributed notifications and `NSWorkspace` on macOS), `DataPaths` (the one place that names every file), the single-instance guard and autostart. | none of the others |
| `crates/tt-app` | The desktop app: tray icon, timer window and the other windows in Slint 1.18 on its software renderer. `App` in `src/shell.rs` holds all state on the UI thread; every event is a `Msg`. `src/first_run.rs` copies a Python app's data on the first start. | all of the above |
| `crates/tt-cli` | A developer tool over the same crates: holidays, database info and migration, backups, a day's totals, reports, timer scenarios and a lock event log. Not shipped. | `tt-core`, `tt-store`, `tt-os`, `tt-golden` |
| `crates/tt-golden` | Runs the domain and store code against the fixtures recorded from the Python app in `tests/golden` (see [tests/golden/README.md](../../tests/golden/README.md)). | `tt-core`, `tt-store` |

`crates/tt-app/README.md` maps the app's files and the steps to add a window; `crates/tt-os/README.md` has the paths and the lock monitor's platforms.

## Startup

`tt_app::run` (in `crates/tt-app/src/lib.rs`):

1. Resolves `DataPaths` from `%APPDATA%` or `$HOME`, or from `--data-dir`.
2. Takes the single-instance lock; a second start exits at once.
3. On the first start, copies the Python app's data into the app's own folder (`first_run::prepare`).
4. Loads the preferences, creates the tray icon, opens the database and runs the timer's startup (closing what a crash left open), shows the timer window, starts the lock monitor, and enters the event loop.

## Threads and events

- The UI thread owns `App`. Other threads (the lock monitor, the tray's menu events, the one-second tick) only `post` a `Msg`; `App::dispatch` runs it on the UI thread, then `render` brings the tray and the windows up to date.
- The timer is a state machine in `tt_core::timer`: the app feeds it events (start, stop, lock, unlock, tick) and stores what it returns. The running entry is written every 10 seconds (the heartbeat), so a crash loses at most that.
- Each window has a pure view model, tested without a window, and a thin part that fills its Slint component and turns callbacks into a `Msg`.

## Data

- One SQLite database, schema v2 (`PRAGMA user_version = 2`), times in UTC. [tests/golden/DEVIATIONS.md](../../tests/golden/DEVIATIONS.md#schema-v2) describes the tables and the migration.
- One preferences file, `user_prefs.json`, written atomically (temporary file, then rename).
- Backups are JSON files (format v2); format v1 files from the Python app still restore.
- All files live in the app's folder, `rust` inside the data folder. The Python app's files next to it are only read, on the first start and to list its backups.

## Technology

- Rust (version pinned in `rust-toolchain.toml`), Slint 1.18 with the winit backend and the software renderer, `rusqlite` with bundled SQLite, `chrono` and `chrono-tz`, `rust_xlsxwriter` for Excel, `tray-icon` (Windows, macOS) and `ksni` (Linux) for the tray.

The Python app this replaces is described in [concept.md](concept.md) and stays in `app/` until plan PR 15.
