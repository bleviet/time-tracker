# tt-os

OS integration for the time tracker. No async runtime.

## API

| Item | What it does |
|---|---|
| `lock::start(on_event) -> io::Result<Monitor>` | Starts the lock monitor on background threads for the life of the process. `on_event: Fn(LockEvent) + Send + Sync` runs on a monitor thread. For a channel, pass `move \|e\| { let _ = tx.send(e); }`. Repeats are dropped, so `Locked`/`Unlocked` alternate, and so do `Sleep`/`Wake`. |
| `lock::LockEvent { kind, at, source }` | `kind: LockKind` (`Locked`, `Unlocked`, `Sleep`, `Wake`), `at: SystemTime` (UTC instant the notification reached the process), `source: &'static str` (OS mechanism). |
| `lock::Monitor { hooks }` | One line per OS hook that was attached. |
| `lock::park(duration)` | Blocks. On macOS it runs the run loop, so call it from the main thread of a program that has no other event loop (`tt-cli lockwatch`). |
| `DataPaths::current()` / `DataPaths::resolve(os, env)` | `data_dir` and `config_dir` (the Python app's folders), and the app's own files in `app_dir()`: `database()`, `preferences()`, `report_settings()`, `backups_dir()`, `instance_lock()`. `python()` gives `PythonFiles`, the Python app's `database`, `preferences`, `settings_yaml`, `report_settings_yaml`, and `backups_dir`, which the app only reads. No other code names a file of either app. |
| `InstanceGuard::acquire(path)` | Exclusive lock on a file. `Err(InstanceError::AlreadyRunning)` when another process holds it. Dropping the guard releases it. |
| `Autostart::current(exe)` / `Autostart::resolve(os, env, exe)` | `enable()`, `disable()` (succeeds when absent), `is_enabled()`, `location()`. |
| `Os` | `Windows`, `Linux`, `MacOs`; `Os::CURRENT`. |

## Where things live

| | Windows | Linux | macOS |
|---|---|---|---|
| the app (`timetracker.db`, `user_prefs.json`, `report_settings.yaml`, `backups/`, `timetracker.lock`) | `%APPDATA%\TimeTracker\rust` | `~/.local/share/timetracker/rust` | `~/.local/share/timetracker/rust` |
| Python app data (`timetracker.db`, `user_prefs.json`, `backups/`), read only | `%APPDATA%\TimeTracker` | `~/.local/share/timetracker` | `~/.local/share/timetracker` (the Python app uses the Linux layout) |
| Python app config (`settings.yaml`, `report_settings.yaml`), read only | `%APPDATA%\TimeTracker` | `~/.config/timetracker` | `~/.config/timetracker` |
| autostart | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `TimeTracker` | `$XDG_CONFIG_HOME/autostart/timetracker.desktop` | `~/Library/LaunchAgents/io.github.bleviet.timetracker.plist` |
| lock events | hidden window, `WM_WTSSESSION_CHANGE`, `WM_POWERBROADCAST` | logind `Lock`/`Unlock`/`LockedHint`/`PrepareForSleep`, ScreenSaver `ActiveChanged` | `com.apple.screenIsLocked`/`screenIsUnlocked`, NSWorkspace sleep/wake/session switch |

## Live checks

Synthetic, no screen lock:

- Windows: `powershell -NoProfile -ExecutionPolicy Bypass -File crates\tt-os\scripts\fake-lock.ps1 -Cli target\release\tt-cli.exe`
- Linux: `crates/tt-os/scripts/fake-lock.sh target/release/tt-cli`
- In-process latency: `cargo test -p tt-os --release -- --ignored --nocapture live_` (Windows: `live_window`, Linux: `live_dbus`).
- Real HKCU Run key create-then-delete, checked with `reg.exe`: `cargo test -p tt-os -- --ignored --nocapture real_run_key`.

Real lock, a person at the machine: run `tt-cli lockwatch 60`, lock the screen (Win+L, Super+L, Ctrl+Cmd+Q), wait 10 s, unlock. Expect a `Locked` line and an `Unlocked` line about `+10 s` later.

## Measured (2026-12-13, release builds)

| Path | Runs × events | median | p90 | max |
|---|---|---|---|---|
| Windows, `fake-lock.ps1` posts to `tt-cli lockwatch` in another process | 4 × 100 | 0.033 to 0.041 ms | 0.050 to 0.078 ms | 6.6 to 7.0 ms, always event #1 (cold first callback) |
| Windows, in-process `PostMessageW` to callback | 1 × 100 | 0.007 ms | 0.011 ms | 0.021 ms |
| Linux WSL, in-process zbus emit to callback, both buses | 3 × 100 | 0.136 to 0.141 ms | 0.163 to 0.174 ms | 0.25 ms |
| Linux WSL, `fake-lock.sh` gdbus to `tt-cli lockwatch` | 4 × 100 | 3.5 to 3.6 ms | 3.8 to 3.9 ms | 4.4 ms |

The gdbus row is bounded by gdbus itself: one `gdbus emit` call costs 3.3 ms (mean of 50), since the send stamp is taken before gdbus starts. Every run delivered every event, in order, with the expected kind. These numbers measure from the moment a message is posted or a signal emitted. When Windows or logind decides to send a real lock notification is not observable from outside, so a real lock's OS-side delay is not part of them.
