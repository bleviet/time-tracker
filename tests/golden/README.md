# Golden fixtures

> **Frozen.** PR 15 removed the Python app and the Python scripts named below (`generate.py`, `diff_overlay.py`, `derive_*_overlays.py`). The files here no longer change; the Rust harness in `crates/tt-golden` checks them. To rerun a script, check out commit `752d274`, the last one that has them.

These files record what the current Python app produces for a fixed scenario. A rewrite in another language passes when it reproduces them from the same inputs. Every expected value comes from running the app's own services, repositories, and Qt handlers. `generate.py` never computes an expected value itself.

## Regenerate and check

```sh
uv run --no-sync python tests/golden/generate.py          # rewrite inputs/*.sqlite, inputs/user_prefs.json, expected/
uv run --no-sync python tests/golden/generate.py --check  # regenerate into a temp dir, diff, exit 1 on any difference
uv run --no-sync pytest -q tests/test_golden.py           # the same check inside pytest
```

Do not edit files under `expected/` by hand. Change the app or the inputs, then regenerate. A run takes about 10 seconds. Two runs produce byte-identical files.

## Environment the fixtures assume

`generate.py` restarts itself with a fixed environment before it imports the app.

| Setting | Value | Why it matters |
| --- | --- | --- |
| Clock | Frozen. `scenario.json` `now` is `2026-10-30T17:00:00` local time. Timer scenarios set their own start. | The app reads `datetime.now()` and `date.today()` for entry times, backup names, `created_at`, live durations, and future-entry checks. |
| Time zone | `Europe/Berlin` (`TZ`) | The app stores naive local wall-clock time. The fake clock holds a UTC instant and returns Berlin wall time, so a DST switch makes wall time jump as on a real machine. |
| OS locale | `LC_ALL=LANG=en_US.UTF-8` | English holiday names come from the OS locale. See quirk 18. `strftime` gives English day and month names. |
| Qt locale | Set by the app's `set_language`: `en` is `QLocale(English)` (en_US), `de` is `QLocale(German)` (de_DE). | Matrix report dates and decimal separators. |
| Home folder | A fresh temp directory | `Settings` and `BackupService` create folders under `~`. |
| `PYTHONHASHSEED` | `0` | Set iteration order. No output depends on it today. |
| `TIMETRACKER_*` | Removed | `Settings` reads environment variables with this prefix. |

Library versions decide part of the content. The values here come from `uv.lock`: holidays 0.89 (holiday dates and names), PySide6 6.10.1 (QLocale date and number text), Jinja2 3.1.6, xlsxwriter 3.2.9, SQLAlchemy 2.0.46, and SQLite 3.50.4.

## Value conventions

- Times are naive local wall-clock times with no offset. JSON writes them as ISO 8601 (`2026-03-10T09:00:00`).
- SQLite stores times as text in SQLAlchemy's format, `2026-03-10 09:00:00.000000`. It stores booleans as `0` and `1`, and accounting `attributes` as JSON text.
- Durations are whole seconds (`duration_seconds`, `total_seconds`). Hours are floats.
- The app rounds with Python `round()`, which rounds half to even. QLocale and `%.2f` round the binary value correctly.
- JSON fixtures use sorted keys, one-space indent, UTF-8 without escapes, and a final newline.
- CSV and text fixtures hold the exact string the app returns, in UTF-8 with `\n` line endings.

## How to compare

- `.csv` and backup `.json` files: compare bytes. They are app output, not normalized data.
- Other `.json` files: compare as parsed JSON. Compare floats with a relative tolerance of `1e-9`, because the Python float text is not a contract.
- `.sqlite` files: compare rows and schema, not bytes. `--check` compares `iterdump()` output.
- Excel: parse the rewrite's `.xlsx` into the shape in [reports/excel](#reportsexcel) and compare that.

## inputs/

### scenario.json

The seed data, written by hand. `generate.py` reads it and writes `seed.sqlite` from it.

| Key | Content |
| --- | --- |
| `now` | Frozen local time for seeding, reports, history, and backup. |
| `preferences` | Fields of `UserPreferences`. Unlisted fields keep their defaults. |
| `accountings` | Profiles with `id`, `name`, `attributes`, `is_active`. An inactive profile is soft-deleted after creation. |
| `tasks` | `id`, `name`, `description`, `accounting_id`, optional `archived_at`. The task is archived with the clock at `archived_at`. |
| `time_entries` | Rows for `time_entries`. `end_time: null` is an entry still open (the app crashed or is running). |
| `report` | `months` and `languages` to report on, plus the `ReportConfiguration` fields `time_off_configs` and `excluded_tasks`. |
| `legacy_v1` | Rows for a database from before the accounting feature. |

Notable seed days, all in `BY` (Bavaria):

| Date | What happens |
| --- | --- |
| 2026-03-02 and most weekdays | Regular day. 4 h development, 30 min Pause, 1 h Meetings, 3 h Code Review. |
| 2026-03-03 | 11.5 h day. Over the 10 h ArbZG limit and `max_daily_hours` (9.5). Non-ASCII notes. |
| 2026-03-04 | 9.75 h day, of which 9.25 h on tasks with accounting. |
| 2026-03-05 | Entry from 22:00 to 01:30 the next day. |
| 2026-03-07, 2026-03-08 | Saturday and Sunday worked. |
| 2026-03-09 to 2026-03-11 | Vacation, Vacation, Sickness entries, shaped like the history window creates them. |
| 2026-03-18 | Task whose accounting profile is inactive. |
| 2026-03-19 | Entry on a task archived on 2026-03-20. |
| 2026-03-25 | Interrupted entry, handled (time counted as work). |
| 2026-03-26 | Two entries with a break gap. |
| 2026-03-27 | Duration shorter than end minus start (short lock dropped). Notes with a quote and a comma. |
| 2026-03-29, 2026-10-25 | Night entries across the DST switches. |
| 2026-03-30 | `Bildungsurlaub` (educational leave), a task name that contains "urlaub". |
| 2026-04-03 | Good Friday worked. |
| 2026-10-27 | Interrupted entry, not handled. |
| 2026-10-30 | Today. An entry open since 13:00 with 3540 s saved. |

Accounting profiles 1 and 3 have the same name and attributes, so the matrix report merges them. Time-off configuration adds Vacation on 2026-03-31, 2026-04-06 (Easter Monday), 2026-04-08, and 2026-04-09, and Sickness at 7.5 h on 2026-04-10.

### timer_scenarios.json

Event sequences for `expected/timer/`. Each scenario starts with an empty database that holds its `tasks` (default `default_tasks`), `time_entries`, and `preferences`. `start` is local wall-clock time. An ambiguous time resolves to its first occurrence, which is summer time.

The run always begins with the app's startup steps. The log records them as an `app_start` event. Startup loads preferences from `user_prefs.json`, loads active tasks, and creates the three default tasks if there are none. Then it shows the holiday or weekend notice and closes entries left open by a crash.

| Event | App code that runs |
| --- | --- |
| `start` `task_id` | `TimerService.start_task`. It stops the running task first. |
| `start_by_name` `name`, `restore_answer` | `MainWindow._start_task_by_name`, as when the user types a name and presses Enter. `restore_answer` (`yes` or `no`, default `yes`) answers the "restore archived task" question. |
| `stop` | `TimerService.stop_task` |
| `advance` `seconds` | The clock moves one second at a time. After each second, if the timer's `QTimer` is active, one tick runs (`TimerService._on_tick`), as the 1-second `QTimer` would. |
| `lock` | `SystemTrayApp._on_system_locked` |
| `unlock` `dialog_choice` | `SystemTrayApp._on_system_unlocked`. If the app shows the interruption dialog, the answer is `dialog_choice`: `track` (the time was work) or `ignore` (a break). |
| `restart` | The process dies without stopping the timer. A new process runs the startup steps. |

### Generated inputs

- `seed.sqlite` is `scenario.json` written through `init_db` and the app's repositories. A rewrite must open it as an existing user database.
- `user_prefs.json` is the preferences file the app keeps next to the database, written by `UserRepository.update_preferences`.
- `legacy_v1.sqlite` has the pre-accounting schema: no `accounting` table and no `tasks.accounting_id`. It holds the `legacy_v1` rows.

## expected/

### calendar/

One file per German state code, for 2020-01-01 to 2035-12-31, from `CalendarService`.

- `holidays` lists each date where `is_holiday` is true, with `get_holiday_name` in German (`name_de`) and English (`name_en`).
- `months` maps `YYYY-MM` to `get_working_days_in_range` over the month. `working_days` uses the defaults. The other two counts set `respect_holidays` or `respect_weekends` to false.

### reports/matrix

`<YYYY-MM>.<lang>.csv` is `AccountingMatrixService.generate_report` for one month, with `scenario.json` `report.time_off_configs` and `report.excluded_tasks`. The language sets `tr()` and the Qt locale. The CSV uses `;` as separator and `\n` line endings, with no BOM. The report window saves the same text with a UTF-8 BOM and passes no time-off days. `matrix_report_example.en.csv` comes from `config/matrix_report_example.yaml`, the path `scripts/generate_report.py` takes.

Rows: header, day info, one row per merged accounting profile, an empty line, Total Work, Daily Target, Overtime, the optional Compliance Notes, then the section of tasks without accounting.

### reports/excel

`<YYYY-MM>.<lang>.json` is the workbook from `ExcelReportService.generate_report` for the same configuration, reduced to this shape:

```json
{"sheets": [{
	"name": "Data", "state": "visible|hidden", "show_gridlines": true,
	"columns": [{"min": 1, "max": 1, "width": 30.7109375}],
	"merged": ["B2:H2"],
	"cells": {"A1": {"value": "Task name", "bold": true, "fill": "FF4472C4", "font_color": "FFFFFFFF",
		"num_format": "0.0", "font_size": 9.0, "align": "center", "formula": "..."}},
	"charts": [{"anchor": {"col": 1, "row": 7}, "title": "Work Distribution",
		"plots": [{"type": "doughnutChart", "grouping": null,
			"series": [{"name": "...", "categories": "Hidden_Chart_Data!$A$2:$A$6",
				"values": "Hidden_Chart_Data!$B$2:$B$6", "fill": "4472C4", "point_fills": {"3": "4CAF50"}}]}]}]
}]}
```

A cell `value` is a string, a float, a boolean, or `null` for a styled empty cell. Style keys appear only when they differ from the defaults (General format, not bold, base font). Cell colors are ARGB, chart colors RGB. Chart anchors are zero-based. `generate.py` `xlsx_to_data` is the reference parser. Values, formulas, number formats, merges, sheet order and visibility, and chart series must match. Fills, fonts, widths, and anchors describe the look. Compare them as layout, not as numbers.

### reports/detailed

`<YYYY-MM>.csv` is `ReportService.generate_report("detailed_csv_report.txt", first day 00:00:00, last day 23:59:59)`. The template is `app/resources/templates/detailed_csv_report.txt`. The output has no final newline. No UI calls this report today.

### regulations/

`daily_<YYYY-MM>.json` is what the history window shows for each day of the month. The generator selects each date in a headless `HistoryWindow` and reads its widgets.

| Key | Meaning |
| --- | --- |
| `status` | Calendar coloring: `work`, `vacation`, `sickness`, or `holiday`. |
| `holiday` | Holiday name for the calendar tooltip, or `null`. |
| `entries` | Table rows: task, start `HH:MM`, end `HH:MM` or `Active`, duration `HH:MM` rounded to the minute, notes. |
| `summary` | Per-task totals `[task, HH:MM]`, longest first. |
| `total` | The day's total, `HH:MM`. Open entries count up to now. |
| `overtime` | `+HH:MM` above `work_hours_per_day`, or `null`. |
| `limit_exceeded` | True when the Total row turns red: compliance on and more than 10 h. |
| `violations` | Warning lines under the work regulations box. |

Target and limit notifications while tracking live in `timer/target_and_limit.json`. Monthly overtime is in the matrix report footer.

### history/

- `manual_entry.json` runs `HistoryWindow._open_manual_entry` with the real `ManualEntryDialog` filled from a case: date, task text, start, end, notes, and the answer to "create new task?". Each result lists the message boxes shown and the database rows added or removed.
- `day_status.json` runs the right-click day status cycle (`_cycle_day_status`: work, vacation, sickness, work) and Ctrl+Z (`_undo_last_change`). Each step lists the confirmations, the status after the step, and the rows added or removed. `answer` sets the reply to confirmations, default yes.

### timer/

`<scenario>.json` per scenario in `inputs/timer_scenarios.json`.

- `log` has one item per event, `app_start` first. `at` is the wall-clock time when the event began. `observed` lists what the app emitted or showed, each with its own `at`. `last_tick` is the text of the last tick signal in the event: task name and that task's total today, `HH:MM:SS`.
- `observed` kinds: `task_started`, `task_stopped` (with `total_seconds` for the task today), `task_paused`, `task_resumed`, `target_reached` and `limit_reached` (with `hours`), `tray_message`, `interruption_dialog` (with `elapsed_minutes`), `message_box`, `task_created`.
- `tasks` and `time_entries` are the database rows after the last event.

### backup/

- `timetracker_backup_2026-10-30_170000.json` is the file `BackupService.create_backup` writes for the seed database at the frozen time. The file name and `created_at` come from the clock. It holds no paths.
- `restore_into_seed.json` restores that file into a copy of the seed database with `restore_backup`. It records the returned counts, every table afterwards, and the preferences file.
- `schedule.json` holds `should_backup` decisions for chosen preferences and times, ten daily `perform_scheduled_backup` runs at 09:30 (every 2 days, keep 3), and `list_backups` afterwards without the absolute path.

### db/

- `schema.json` holds `sqlite_master` of `seed.sqlite`, and of `legacy_v1.sqlite` after `init_db` ran on it twice.
- `legacy_v1_after_init_db.json` holds the legacy database's rows after migration, and its tasks as `TaskRepository.get_all` returns them.

### settings/

- `settings_yaml.json` holds `Settings()` results. `repo_config_settings_yaml` has `config/settings.yaml` in the working directory. `no_settings_yaml` has no YAML file anywhere. `user_config_dir_settings_yaml` has only `~/.config/timetracker/settings.yaml`. `env_database_url` sets `TIMETRACKER_DATABASE_URL`. Paths show the home folder as `~`.
- `user_prefs_json.json` holds `UserRepository.get_preferences` for several `user_prefs.json` contents.
- `user_prefs_written_defaults.json` is the exact file `UserRepository.update_preferences` writes for default preferences.

### i18n/

`en.json` and `de.json` are the `TRANSLATIONS` tables. `tr(key)` returns the key itself when a table lacks it. Placeholders use Python `str.format` syntax, such as `{minutes}`.

## expected-rust/

The Rust rewrite fixes some quirks on purpose. A fix that changes a fixture puts a full replacement file at the same relative path under `expected-rust/`. The Rust harness, `crates/tt-golden`, compares against the `expected-rust/` file when it exists and against `expected/` otherwise. `generate.py` never reads or writes `expected-rust/`.

[DEVIATIONS.md](DEVIATIONS.md) holds the keep or fix decision for each quirk below, the PR that lands it, and its overlay files. `python3 tests/golden/diff_overlay.py` prints the diff between each overlay file and the Python fixture it replaces.

## Known quirks captured as-is

The fixtures record current behavior, including the following. Some are likely bugs. [DEVIATIONS.md](DEVIATIONS.md) records whether the Rust app keeps or fixes each one.

1. Reports skip archived tasks. Their hours vanish from the matrix, Excel, and detailed reports, the history window, backups, and the timer's daily total (`reports/`, `regulations/daily_2026-03.json` 2026-03-19, `timer/target_and_limit.json`).
2. The matrix report leaves tasks without an active accounting profile out of Total Work and Overtime, including Pause, Vacation, Sickness, and the configured time-off days. A vacation day shows the full target as negative overtime (`reports/matrix/2026-03.en.csv`).
3. `excluded_tasks` has no effect. The matrix service never reads it. The Excel service compares task IDs with task names (`reports/`).
4. The Excel dashboard totals count everything, including time off and tasks without accounting. The data sheet totals do not (`reports/excel/`).
5. The Excel service parses only the `MM.YYYY` period format. For `YYYY-MM` it silently reports the current month, while time-off filtering uses the requested month. Not exercised. The report window always passes `MM.YYYY`.
6. The Excel data sheet formats dates with `strftime`, so a German report has English day names. The matrix CSV uses QLocale (`reports/excel/*.de.json`).
7. The report window passes `getattr(settings, 'german_state', 'BY')`, which is always `BY`. Reports use Bavarian holidays for every state. Not exercised, because the fixtures use the default `BY`.
8. Preferences live in two places. `german_state`, `respect_holidays`, and `respect_weekends` from the settings dialog go to `user_prefs.json`, but the tray and history window read them from `config/settings.yaml`. The vacation and sickness entries take `work_hours_per_day` from the YAML (8 h), while targets use `user_prefs.json` (7.5 h here). Vacation days show +00:30 overtime (`history/day_status.json`, `regulations/daily_2026-03.json`).
9. `Settings` reads `config/settings.yaml` relative to the working directory before the user config folder (`settings/settings_yaml.json`).
10. The history window counts an entry that crosses midnight in full on both days (`regulations/daily_2026-03.json` 2026-03-05 and 2026-03-06). The reports put it on the start day.
11. The history window uses a fixed 10 h limit. The matrix compliance row and the timer use `max_daily_hours` (9.5 h here). The `check_breaks` and `check_rest_periods` settings are saved but nothing checks them.
12. The history window counts open entries up to now. The reports use the last saved `duration_seconds` (`regulations/daily_2026-10.json` and `reports/*/2026-10*` on 2026-10-30).
13. A lock shorter than the threshold, or any lock with `ask_on_unlock` off, drops the locked time without a prompt. The entry's end minus start then exceeds `duration_seconds` (`timer/lock_below_threshold.json`, `timer/ask_on_unlock_off.json`).
14. The default threshold is 0 minutes, so every lock opens the dialog. `config/settings.yaml` says 5, but the unlock handler reads `user_prefs.json` (`timer/default_threshold_zero.json`).
15. The timer measures naive wall-clock time. Across the March switch one real hour records 7200 s. Across the October switch one real hour records 0 s, and the tooltip shows `-1:45:00` in between (`timer/dst_*.json`).
16. Crash recovery closes an open entry at start plus the last auto-save, which runs every 60 ticks. Up to 59 s are lost, and an entry younger than 60 s keeps 0 s. The note gets a leading space when it was empty (`timer/crash_recovery.json`).
17. The detailed CSV does not escape quotes in notes, so a note with `"` breaks the row. Its Total row has six fixed commas, which line up with Hours only with exactly two accounting columns (`reports/detailed/2026-03.csv`).
18. For English the app passes `language='en'` to holidays, which supports only `en_US`. The library then picks the language from `LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, or `LANG`. With a C or German OS locale, English mode shows German holiday names.
19. The reports mark vacation and sickness by substring ("urlaub", "krank", "vacation", "sickness"). The history window matches the exact names `Vacation` and `Sickness`. `Bildungsurlaub` is vacation in the reports and work in the history window (2026-03-30).
20. Time off configured on a holiday adds hours, while the day info shows the holiday (2026-04-06 in `reports/*/2026-04*`).
21. A manual entry for an archived task's name creates a second active task with that name (`history/manual_entry.json` `archived_task_name`).
22. Task lookup by name in SQLite lowercases only ASCII. Typing `übergabe` does not find the archived `Übergabe` and creates a new task (`timer/start_by_name.json`).
23. One invalid field in `user_prefs.json` resets every preference to its default, without a message to the user (`settings/user_prefs_json.json` `one_invalid_value`).
24. Backups skip archived tasks, their entries, inactive accounting profiles, interruption flags, `created_at`, and `archived_at`. Restore deletes everything first, so it loses the archived data. Tasks linked to an inactive profile lose the link (`backup/restore_into_seed.json`).
25. IDs have no `AUTOINCREMENT`. SQLite reuses the highest ID after a delete (`history/day_status.json`).
26. `init_db` adds `tasks.accounting_id` as the last column of a legacy database. A fresh database has it fifth (`db/schema.json`).

## Not covered

- OS lock detection: D-Bus `login1` on Linux, WTS session notifications on Windows, and macOS workspace notifications. These need a real session. The fixtures start at the tray's lock and unlock handlers.
- Real `QTimer` scheduling. Ticks are simulated once per second. `_on_tick` computes durations from the clock, so only the moment of auto-save and notifications could shift.
- Tray icon, menus, tooltips, theme, font scale, splash screen, and the video tutorial. These are visual only.
- Main window widget state and autocompletion. Only `_start_task_by_name` runs.
- Report window: file picker, `report_settings.yaml` history, writing the file with a BOM, and the success dialog.
- Settings dialog widgets. Only the files that the dialog's repository writes are covered.
- Task and accounting dialogs. The repositories they call run during seeding and restore.
- `BackupService.copy_database`. It copies a fixed path under `~/.local/share`.
- The 30-minute scheduled backup timer and its tray messages. `backup/schedule.json` covers the decision logic.
- Language `auto` detection and live language switching.
- Windows and macOS paths (`APPDATA`).
- Rendered Excel charts and workbook metadata (`docProps`), which hold timestamps.
- Default times in `ManualEntryDialog`. Qt's `QTime.currentTime` reads the real clock, and every case sets explicit times.
