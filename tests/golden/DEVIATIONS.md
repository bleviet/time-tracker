# Deviations from the Python fixtures

> **Frozen.** PR 15 removed the Python app and the Python scripts named below (`generate.py`, `diff_overlay.py`, `derive_*_overlays.py`). The files here no longer change; the Rust harness in `crates/tt-golden` checks them. To rerun a script, check out commit `752d274`, the last one that has them.

This table lists every behavior where the Rust app differs from the Python app on purpose. Each row is one quirk from [README.md](README.md#known-quirks-captured-as-is). The operator accepted these decisions on 2026-12-13.

- **Keep** means the Rust app reproduces the Python output in `expected/`.
- **Fix** means the Rust app follows the decision. Where a fixture changes, the corrected file lives under `expected-rust/`.

The PR numbers refer to [docs/rewrite/PLAN.md](../../docs/rewrite/PLAN.md). The PR that lands a fix adds its overlay files to the last column, as paths relative to `tests/golden/`.

## Overlay rule

1. `expected/` holds what the Python app produces. Only `generate.py` writes it. Never edit it by hand.
2. A fix that changes a fixture puts a full replacement file at the same relative path under `expected-rust/`. For example, `expected-rust/timer/dst_fall_back.json` replaces `expected/timer/dst_fall_back.json`.
3. The Rust harness, `crates/tt-golden`, compares against the `expected-rust/` file when it exists, and against the `expected/` file otherwise. A file that exists only under `expected-rust/` is a fixture that only the Rust app has.
4. Derive overlay values from the decision below, by hand or with a separate script. Never copy them from the output of the Rust code under test.
5. List every overlay file in the row of its quirk. The harness fails when an overlay file is missing from this table.
6. Overlay files follow the README conventions: sorted JSON keys, one-space indent, UTF-8, and `\n` line endings.

To read every intended change against the Python output, run:

```sh
python3 tests/golden/diff_overlay.py
```

The script prints a unified diff for each overlay file and prints nothing when `expected-rust/` is empty.

## Schema v2

PR 4 moves every database to the Rust schema the first time `tt_store::Store::open` opens it. Since PR 14 the app opens only its own copy of the Python database (see [Cutover](#cutover)); the Python app's file is never opened for writing. `PRAGMA user_version` numbers the schema: 0 is a database the Python app wrote, 2 is the Rust schema. The migration runs in one transaction. If any row fails to convert, the database keeps version 0 and every row it had. Opening a version 2 database changes nothing.

The migration rebuilds the three tables and copies each row with these rules:

| Python column | Schema v2 column | Rule |
|---|---|---|
| `start_time`, `end_time`, `created_at`, `archived_at` | `start_utc`, `end_utc`, `created_utc`, `archived_utc` | The Python app stored naive wall-clock time from `datetime.now()`. It is read as `Europe/Berlin` time with Python's `fold=0` (PEP 495): a time that happens twice when summer time ends is its first occurrence, and a time skipped when summer time starts uses the offset from before the switch. The result is fixed-width UTC text, `2026-03-10T08:00:00.000000Z`. The new names make the Python app fail loudly instead of showing shifted times. |
| `tasks.is_active`, `tasks.archived_at` | `tasks.archived_utc` | Archived means `is_active = 0`, as every Python query treats it. An archived task without `archived_at` gets its `created_at`. |
| none | `tasks.kind` | `vacation`, `sickness`, or `pause` for the names `Vacation`, `Sickness`, `Pause` in any case (quirk 19), `work` otherwise. |
| `tasks.accounting_id` | `tasks.accounting_id` | A link to a profile that does not exist becomes `NULL`. The Python app never enforced foreign keys. The Rust app does. |
| `was_interrupted`, `interruption_handled` | `interruption` | `none`, `pending` (interrupted, not handled), or `handled`. The Python app never wrote handled without interrupted. |
| none | `time_entries.heartbeat_utc` | `NULL`. PR 5 writes it while an entry runs (quirk 16). |
| `id` | `id` | Kept. `AUTOINCREMENT` stops SQLite from handing out a deleted id again (quirk 25). |

`duration_seconds`, names, descriptions, notes, and accounting `attributes` are copied unchanged. A stored duration is what the Python app recorded, so a DST night keeps its 7200 s or 0 s.

`python3 tests/golden/derive_store_overlays.py` computes the `db/` and `settings/` overlay files from these rules with Python's `sqlite3` and `zoneinfo`. `--check` reports a committed file that differs.

## Backup format v2

PR 8 writes backups in format v2 and restores both v2 and the Python app's v1 (quirk 24, and the backup part of quirk 1). File names stay `timetracker_backup_YYYY-MM-DD_HHMMSS.json` in local time, so the Rust app lists the Python app's backups too.

A v2 file is one JSON object with its keys sorted at every level, two-space indent, UTF-8 without escapes for non-ASCII text, and a final newline:

| Key | Content |
|---|---|
| `app_name` | `TimeTracker` |
| `version` | `2`, a number. The Python app wrote the string `"1.0"`. |
| `created_utc` | The clock's instant when the backup was taken, as schema v2 writes instants. |
| `data.accounting` | Every profile, deleted ones included, in id order: every schema v2 column, with `attributes` as an object and `is_active` as a boolean. |
| `data.tasks` | Every task, archived ones included, in id order: every schema v2 column. |
| `data.time_entries` | Every entry in id order: every schema v2 column, the running entry included. |
| `data.preferences` | The preferences as `user_prefs.json` holds them, without its `version`. |

A restore first copies the database file to `timetracker_db_before_restore_YYYY-MM-DD_HHMMSS.db` beside it and returns that path. A copy that already exists is never overwritten: the restore fails instead. Then one transaction deletes every row and inserts the rows of the file with their ids. Any row that breaks a constraint, such as an entry whose task is not in the file, rolls back the whole restore. The Python app skipped such rows one by one. The file's preferences are saved to `user_prefs.json`. Accounting `attributes` are written back as compact JSON, so their text in the database can differ from the Python app's spacing while the values stay the same.

A v1 file holds only what the Python export wrote, so a v1 restore cannot bring back what the file lacks:

- Archived tasks, their entries, and deleted profiles are missing from the file. A task linked to a deleted profile loses the link.
- Every row gets the file's `created_at`. Entries are uninterrupted and have no heartbeat.
- Times are naive Berlin wall-clock time, read as the schema v2 migration reads them. Task kinds come from the names, as the migration sets them.
- Ids are kept from the file. The Python restore numbered rows anew.
- Preference fields are read one by one (quirk 23). `unlock_default` gets its default.

`should_backup` keeps the Python rules. `"9am"` and `"yesterday"` fall back to 09:00 and no date, as Python's own fallbacks did, so every decision in `backup/schedule.json` stays. Retention keeps the newest `backup_retention_count` files and always the newest one. The list of backups drops `size_human`, which is display text for PR 12.

`python3 tests/golden/derive_backup_overlays.py` computes the `backup/` overlay files from these rules with Python's `json`, `sqlite3`, and `zoneinfo`. `--check` reports a committed file that differs. `restore_into_seed.json` records two restores into the seed database: the Python v1 file, and the v2 file of the seed itself, which brings back every row.

## Counting time per day

PR 6 adds `tt_core::days`, the one function that decides which local calendar day each tracked second belongs to. The history window, the timer's daily total (PR 5), and the reports (PR 7) all count through it.

| Rule | Why |
|---|---|
| An entry counts on every local day it touches, cut at local midnight in the user's zone. | Quirk 10. ArbZG counts per calendar day. |
| A running entry counts from its start up to now. Its stored `duration_seconds` is a stale save and is not read. | Quirk 12. |
| Entries of archived tasks count like any other. | Quirk 1. |
| Day boundaries and each part's share come from UTC instants, so a DST day has 23 or 25 hours. | Quirk 15. |
| A closed entry counts its recorded `duration_seconds`, even when that differs from end minus start: a lock the Python app dropped (quirk 13, 2026-03-27 in the seed) or a Python DST night (7200 s for one real hour on 2026-03-29). Across midnight, the recorded seconds are spread over the days in proportion to the real time spent on each. Part *i* gets `floor(recorded × elapsed_i / span) − floor(recorded × elapsed_(i−1) / span)`, where `elapsed_i` is the real time from the entry's start to the end of part *i*. The parts are whole seconds and add up to the recorded duration exactly. | A day total never invents or loses recorded time, and nothing is known about when within the entry a dropped lock happened. Schema v2 keeps stored durations as recorded. |
| An entry whose end is not after its start puts its recorded seconds on its start day. A negative recorded duration counts as 0. | Bad rows must not break a day view. |

## History window

PR 6 ports the history window's logic to `tt_core::history` (the view of a day, manual entries, the day status cycle, undo) and `tt_core::regulations` (target, limit, ArbZG). `python3 tests/golden/derive_history_overlays.py` computes the `regulations/` and `history/` overlay files from these rules with Python's `sqlite3` and `zoneinfo`; `--check` reports a committed file that differs.

The day view:

| Rule | Python | Why |
|---|---|---|
| Hours per day come from `tt_core::days` (above). 2026-03-05 ends its night entry at 00:00 and 2026-03-06 starts with 00:00 to 01:30. 2026-03-19 shows the archived task's three hours. | Counted a night entry in full on both days and skipped archived tasks. | Quirks 10 and 1. |
| Working time is time on tasks of kind `work`. Pause is a break: the summary lists it, but the Total, the limit, and the overtime leave it out. Time off (kinds `vacation`, `sickness`, `time_off`) counts in the Total. | Counted every entry, Pause included, in the Total, the 10 h check, and the overtime. | ArbZG §2 excludes breaks from working time, and the §4 check needs Pause as a break (quirk 11). The kind decides, not the name (quirk 19). |
| Overtime is work plus time off, with time off credited up to the target, minus the target. The target is `work_hours_per_day` on a working day and 0 on a weekend or holiday (per `respect_weekends` and `respect_holidays`). The Overtime row shows when this is above zero. | Total minus `work_hours_per_day`, on every day. | One day balance with the matrix report (quirks 2, 4, and 20). A vacation day ends at 0, which also removes the +00:30 that quirk 8 put on 8-hour vacation entries, and weekend or holiday work is all overtime. |
| The limit warning, and the red Total, come when `enable_german_compliance` is on and working time exceeds `max_daily_hours`. | A fixed 10 h on the Total. | Quirk 11. |
| With `check_breaks` on, ArbZG §4: more than 6 h of work needs 30 min of breaks, more than 9 h needs 45 min. Breaks are the gaps between work entries on the day, whether empty or tracked as Pause or time off, and count when 15 min or longer (§4 sentence 2). A run of work longer than 6 h, start to end, with no such break warns too (§4 sentence 3). Working time is the recorded seconds; gaps come from start and end times. | Saved the setting and checked nothing. | Quirk 11. |
| With `check_rest_periods` on, ArbZG §5: less than 11 h between the end of the previous work and the first work that starts on the day warns. Work that runs on across midnight is not a new start, so the rest counts from where it ends. The view reads entries from the day before for this. | Saved the setting and checked nothing. | Quirk 11. The seed keeps this switch off, so the fixtures show no rest warning; `regulations::tests` cover it. |
| The information line above 2 h of overtime stays, with the overtime and target above. Warnings come first, then this line. | The same line, from its own total. | |
| Day status by kind: sickness, then vacation, then other time off (a new status, `time_off`), then holiday, else work. | Exact names `Vacation` and `Sickness` of active tasks. | Quirk 19. `Bildungsurlaub` stays work until the user confirms its kind. |
| The window's texts are i18n keys. English keeps the Python wording where the Python app had one. New keys: `history.active`, `history.overtime`, `history.auto_note`, `history.cannot_change_status_title`, `history.status_weekend_msg`, `history.status_holiday_msg`, `history.confirm_overwrite_title`, `history.confirm_overwrite_msg`, `history.confirm_clear_title`, `history.confirm_clear_msg`, `manual_entry.day_off_title`, `manual_entry.sunday_msg`, `manual_entry.holiday_msg`, `manual_entry.overlap_msg`, `regulations.limit_exceeded`, `regulations.break_too_short`, `regulations.no_break`, `regulations.rest_too_short`, `regulations.over_target`, `status.work`, `status.time_off`. German texts use a decimal comma, and dates in questions read `12.03.2026`. | Hard-coded English in the window. | German users get German text. |

The commands:

| Rule | Python | Why |
|---|---|---|
| Rows in `history/` overlays are schema v2 rows (see Schema v2). Ids continue after a delete. | Python columns; SQLite reused the highest id. | Quirk 25. |
| A manual entry checks, in order: holiday or Sunday, end after start, not in the future, a task name, no overlap with another entry (a running entry lasts until further notice), then asks about the task. Its duration comes from UTC instants. Notes are stored as typed. | Asked about a new task before it checked overlap, and created the task even when the overlap check then failed. | No question before a refusal, and no task without an entry. |
| A name that belongs to an archived task asks "Restore Task" (`task.restore_title`, `task.restore_message`), as the main window does. Yes restores the task and books the entry to it. | Created a second task with the same name. | Quirk 21. |
| The day status cycle replaces the closed entries that lie wholly on the day. An entry across midnight, or one still running, stays. | Deleted every entry that overlapped the day, including the night entry from the day before. | Part of such an entry belongs to another day. |
| The cycle asks before work entries give way to sickness too, with `history.confirm_overwrite_msg`. | Asked only for vacation. | Deleting work without a question loses data. The fixtures never cycle a day with work to sickness. |
| The vacation or sickness entry starts at 09:00 and lasts `work_hours_per_day` from `user_prefs.json`: 7.5 h in the seed. Its task is the first active task of that kind, else an archived one, restored, else a new task named by the status in the user's language. The note is `history.auto_note` in the user's language. | 8 h from `settings.yaml`, and a task found by name. | Quirks 8 and 19. |
| An edit checks the new values as a manual entry does, in the same order, with the entry itself left out of the overlap check, and changes the row in place: its id, `created_at`, and interruption flag stay. The name of an archived task asks to restore it. | Asked about a new task before it checked the day and the overlap, and created a second task for an archived task's name. | No question before a refusal (as for manual entries), and quirk 21. |
| Every change in the window can be undone with Ctrl+Z: a manual entry, an edit, a delete, and a day status change. Undo deletes the entries the change created and puts back the ones it deleted or edited, with their ids and every column. Entries the timer or a later change wrote stay. Running it twice gives the same rows. | Undid deletes and status changes only. It deleted every entry that overlapped the day and re-created the old ones under new ids, losing `created_at`, the interruption flags, and the timer's later entries of that day. | An undo restores what was there and touches nothing else (quirk 25). |
| Editing or deleting the running entry asks first, then stops the timer, then applies the change to the entry as the stop closed it. Undo puts back that closed entry; the timer stays stopped. | Changed the row under the running timer, whose stop then wrote its own start, end, and notes over the edit; a deleted running entry made the stop fail. | The timer owns its running entry (quirk 16), so the window lets it close the entry before changing it. |

The window (PR 11, `crates/tt-app/src/history.rs` and `ui/history.slint`): everything above, shown and run as the Python window did. Nothing here changes a fixture; these are the visible differences.

| Rule | Python | Why |
|---|---|---|
| The calendar starts the week on Monday in both languages. | Qt's locale default: Sunday under `en_US`. | ISO 8601 weeks, as German working weeks and the reports count them. |
| Every day of the month with a warning shows the mark. | Marked only the days the user had selected since the window opened. | A warning is worth seeing before its day is opened. |
| The month arrows and Page Up/Down keep the selected day of the month, or its last day, and show that day. Clicking a day of the next or previous month opens that month. | Kept the old selection while showing another month. | The table always shows a day of the month on screen. |
| Time-off days have their own color and legend chip (`status.time_off`). | No time-off status (see the day view). | The status exists now, so the calendar shows it. |
| The hint under the legend mentions Ctrl+Z (`history.legend_hint` reworded). | "(Right-click date to cycle)". Ctrl+Z was not mentioned. | Undo covers every change now. |
| The compliance switch names the configured limit (`regulations.enable_limit`, "Enable German Compliance (9.5h limit)"). | "(10h limit)", fixed. | The limit is `max_daily_hours` (quirk 11). |
| The manual entry dialog has text fields for the date (`YYYY-MM-DD`, or `TT.MM.JJJJ` in German; both are read) and the times (`HH:MM`). A malformed field shows `manual_entry.invalid_date_*` or `manual_entry.invalid_time_*` and keeps the dialog open. The task field suggests names as the timer window does, and a button lists all active tasks (`manual_entry.show_tasks`). | Date and time spin boxes and an editable combo box of all tasks. | Slint's date picker opens as a popup that a small dialog clips. |
| A refusal or a No keeps the dialog open with what was typed. Edit on a running entry fills the end with the current time. | Closed the dialog, then refused, so the input was lost. | Nothing typed is lost. |
| Undo shows the day it changed. | Stayed on the selected day. | The user sees what the undo did. |
| New keys: `history.date_long`, `history.next_month`, `history.previous_month`, `manual_entry.invalid_date_msg`, `manual_entry.invalid_date_title`, `manual_entry.invalid_time_msg_format`, `manual_entry.show_tasks`, `month.long.*`, `regulations.enable_limit`, `weekday.long.*`. The date above the table reads "Tuesday, March 3, 2026" or "Dienstag, 3. März 2026", as Qt's long date format wrote it. | Qt's locale for dates, and the English month names. | German users get German text. |

## Reports

PR 7 ports the three monthly reports to `tt_core::reports`: one `ReportData` built from the month's day parts, the calendar, the accounting profiles, and the report configuration, then the matrix CSV, the detailed CSV, and the Excel workbook written from it. `python3 tests/golden/derive_report_overlays.py` computes every file under `expected-rust/reports/` from these rules with Python's `sqlite3`, `zoneinfo`, and `decimal`; `--check` reports a committed file that differs. Everything these rules do not change stays as the Python app wrote it.

What counts:

| Rule | Python | Why |
|---|---|---|
| Hours come from `tt_core::days` (see Counting time per day): archived tasks count, an entry across midnight counts on each day, a running entry counts up to now. A cell is its whole seconds divided by 3600. | Skipped archived tasks, put an entry on its start day, used the last saved duration of a running entry, and added float hours. | Quirks 1, 10, and 12. |
| The task kind decides: `work` is working time, `pause` is a break, `vacation`, `sickness`, and `time_off` are time off. A configured time-off day (`time_off_configs`) is time off of the kind of the task with that name (Unicode case folding) when that task is time off, else of kind `time_off`. | Matched "vacation", "urlaub", "sickness", and "krank" in the name. | Quirk 19. `Bildungsurlaub` is work until the user confirms its kind. |
| `excluded_tasks` names tasks. Every task whose name matches, archived ones too, is excluded by its id. Its time never counts. The matrix and the Excel data sheet list it with the breaks; the detailed CSV leaves out its entries. | The matrix ignored the list. The Excel service compared task ids with the names, so nothing matched. | Quirk 3. The setting's own text says "list but exclude from totals". The detailed CSV has no place for time that does not count, and its Total stays the sum of its rows. |
| Time off is credited up to the day's target. The target is `work_hours_per_day` on a working day and 0 on a weekend or holiday (per `respect_weekends` and `respect_holidays`). The credit goes to sickness first, then vacation, then other time off. | Counted no time off in the totals, so a vacation day showed the full target as negative overtime. Counted configured time off on a holiday in full in the Excel totals. | Quirks 2 and 20. The same day balance as the history window. |

The matrix CSV and the Excel data sheet:

| Rule | Python | Why |
|---|---|---|
| The counted rows come first: one row per accounting profile with the work booked to it, merged by name and attributes and sorted by name; then one row, with an empty profile, for work on tasks without an active profile; then one row per kind of time off, sickness, vacation, then other time off, each with that kind's credited hours. Time off goes to the row of its kind whatever profile its task has. | Profile rows only. Every task without an active profile, time off and Pause included, went to the section below. | Quirk 2: every hour that counts is in Total Work. One row per kind (2026-12-14) lets the Excel formulas credit sickness first, and shows the recipient vacation and sickness apart. |
| Total Work is work plus credited time off. Overtime is Total Work minus Daily Target, on every day, so a vacation day ends at 0.0 and weekend or holiday work is all overtime. Daily Target follows `respect_weekends` and `respect_holidays`. | Total Work held only tasks with a profile. The target ignored the two settings. | Quirks 2 and 20, and one balance with the history window. |
| Compliance Notes flag a day whose working time, not time off, exceeds `max_daily_hours`. | Flagged the profile hours. | Quirk 11: working time is what the limit is about. |
| Day Info shows the holiday first. Otherwise a day with credited time off shows the kind with the most weight: sickness, vacation, then other time off (`status.time_off`). Time off on a day without a target is not credited and says so: `Holiday: Easter Monday (Vacation not counted)`, or `Vacation not counted` on a weekend (`report.time_off_not_counted`). | Holiday, sickness, or vacation by name. Time off on a holiday showed only the holiday. | Quirks 19 and 20. |
| The last section lists what does not count: Pause tasks and excluded tasks, one row per profile as above, with their hours. Its title is `report.not_counted_title`. It appears only when one of its rows has hours. | "Tasks without Accounting (not included in totals above)", shown whenever a task without a profile existed, even with no row under it. | The section holds what its title says. |
| A row names every active task it covers and every archived task with time in the month, sorted. Configured time-off names join the row of their kind. A row without hours is left out. | The same for active tasks; archived tasks never. | Quirk 1 without listing every task ever archived. |
| The Excel data sheet has the matrix rows and values. Its date headers keep `%a, %d. %b` with day names from `weekday.short.*` and month names from the new `month.short.*` keys. Day Info cells with credited other time off use the vacation color. | English day and month names in German reports. | Quirk 6. |
| Every number in the workbook that comes from hours is a formula over the data sheet's hour cells, with its value cached for readers that do not calculate. A counted row's Total hours is `SUM` of its days. A day's Total Work is `SUM` of the work rows plus `MIN(SUM(time-off rows), Daily Target)`; Overtime is Total Work minus Daily Target; each footer's Total hours is `SUM` of its days; Daily Target stays a value. Total Work's number format `0.0;-0.0;;@` hides a zero, as the blank cell did. On the dashboard, Total Hours refers to the month's Total Work and Avg Hours/Day divides it by `COUNTIF(days, ">0")`. The chart data refers to the data sheet: a slice is `ROUND` of its rows' totals, and its label computes its share with `FIXED`; a day's work is `ROUND(SUM(work rows))`, and its credited time off per kind is what the kinds up to it fill of the target less what the kinds before it fill, with `SUM` inside `MIN` because `MIN` skips an empty cell. The breaks and excluded tasks stay values: they feed no total. The report window says, for the Excel type, that a correction in the file does not reach the app (`report.excel_note`). The overlays were derived from the previous ones by a separate script that splits the time-off row with the chart data's credited hours per kind and adds the formulas. | Values only. | Hours corrected in the file before it goes out update the totals, the overtime, the cards, and the charts (2026-12-14). |

The Excel dashboard:

| Rule | Python | Why |
|---|---|---|
| Total Hours is the matrix's Total Work for the month. Avg Hours/Day divides it by the days whose Total Work is above zero. | Counted every hour, Pause and time off on a holiday included. | Quirk 4. |
| The doughnut has one slice per profile name with the work booked to it, `No Accounting` for work without a profile, and Vacation, Sickness, and Time Off with their credited hours. Slices follow the lowest task id with time in the month; configured time off comes after, vacation before sickness before other time off. A slice of zero hours is left out, and a month without counted time has no doughnut, because an Excel chart needs a series. Only the Vacation and Sickness slices list a point color. | Pause in `No Accounting`; time off uncredited. Every slice listed a point, with no color for the default ones. | Quirk 4. A default slice looks the same with or without a point entry. |
| The daily bars stack the day's work and its credited vacation and sickness. A Time Off series (`report.dashboard.legend.time_off`) follows only in a month with credited other time off. | Put the whole day on the Vacation or Sickness bar when the day had any. | Quirk 4: the bars add up to Total Work. |
| The period is a `YearMonth`: `YYYY-MM` or `MM.YYYY`, anything else is an error. The title shows `MM.YYYY`. | Parsed only `MM.YYYY` and fell back to the current month. | Quirk 5. |

The detailed CSV:

| Rule | Python | Why |
|---|---|---|
| One row per day part: an entry across midnight is a row on each day, with that part's start and seconds. Rows of a task go by start, latest first; tasks by id, archived ones included. Tasks without time in the month have no rows. | One row per entry that started in the range; archived tasks left out. | Quirks 1, 10, and 12. |
| RFC 4180 quoting with the `csv` crate. Data rows quote every field, as before, and double a quote inside one. The header and the Total row quote a field only when it needs it. The Total row has one field per column, with the hours under Hours. The file still ends without a newline. | Wrote notes unescaped and a Total row of seven fields. | Quirk 17. |

## Timer

PR 5 ports the timer to `tt_core::timer`, a state machine (idle, running, paused) that returns database writes and effects to show, and `tt_store`, which runs it on the database: one transaction per event. `python3 tests/golden/derive_timer_overlays.py` replays every scenario of `inputs/timer_scenarios.json` under these rules with Python's `zoneinfo`, writes the `timer/` overlay for each scenario whose result changes, and fails when its replay of an unchanged scenario differs from the Python fixture. `--check` reports a committed file that differs. Six of the fifteen scenarios equal the Python fixtures.

| Rule | Python | Why |
|---|---|---|
| An entry records its end minus its start in whole seconds of UTC time. Locked time never leaves a gap inside an entry: it counts in full, or the entry ends where the lock began and a new entry starts at the unlock. | Wall-clock seconds, minus locked time it dropped. One real hour across the March switch recorded 7200 s, across the October switch 0 s, and the tick showed `-1:45:00`. | Quirks 15 and 13. `timer/dst_spring_forward.json`, `timer/dst_fall_back.json`. |
| A lock shorter than `auto_pause_threshold_minutes` counts as work: the entry goes on, with no question and no message. | Dropped the locked time. | Quirk 13. `timer/lock_below_threshold.json`. |
| A longer lock asks when `ask_on_unlock` is on, as before. When it is off, `unlock_default` applies without a question, exactly as that answer does: `work` adds the time and marks the interruption handled, `break` ends the entry at the lock and starts a new one at the unlock. The default is `break`. | Resumed and dropped the locked time. | Quirk 13. `timer/ask_on_unlock_off.json`. |
| The threshold defaults to 5 minutes, so a 10 s lock under default preferences counts as work without a question. | 0 minutes: every lock asked. | Quirk 14. `timer/default_threshold_zero.json`. |
| Stopping or switching tasks while the screen is locked or the question is open ends the entry where the lock began. An unanswered lock never counts as work. | Kept the locked time out of the duration, but set the end to the stop time. | No gap inside an entry. The fixtures always answer. |
| While an entry runs, its row gets a heartbeat (`heartbeat_utc`, with `duration_seconds` brought up to it) every 10 seconds, at a lock, and at a resume. Startup closes every entry left open at its heartbeat, or at its start plus its saved duration when it has none (an entry the Python app left open). The note does not change. Closing an entry clears its heartbeat. | Saved the duration every 60 ticks and closed at start plus that duration, losing up to 59 s, and appended ` [Recovered: Auto-closed after unclean shutdown]` with a leading space. | Quirk 16. `timer/crash_recovery.json`. |
| The tick text and the `total_seconds` of a stop are the task's time on the local day of the event, from `tt_core::days`. After midnight a running entry counts only its part on the new day. | The task's entries that started today when the timer started, plus the running entry in full. | Quirk 10. `timer/midnight_crossing.json`. |
| The target and limit notices come when today's time crosses them while the timer runs. Today's time comes from `tt_core::days`, archived tasks included. The target counts work and time off and is 0 on a weekend or holiday, as in the history window, so no target notice comes there. The limit counts work. A day already at either one when tracking starts gets no notice for it. | The daily total left out archived tasks, and the target was `work_hours_per_day` on every day. | Quirk 1, and one day balance with the history window. In `timer/target_and_limit.json` the archived hour puts the day at the 8 h target when tracking starts, so only the 10 h limit notice comes, at 18:00 instead of 19:00. |
| A typed name matches a task under Unicode case folding, an active task first. The name of an archived task asks to restore it. | SQL `lower()`, ASCII only: `übergabe` created a second task. | Quirk 22. `timer/start_by_name.json`. |
| Tray messages are i18n keys: `tray.paused_title`, `tray.paused_msg`, `tray.time_added_title`, `tray.time_added_msg`, `tray.recovered_title`, `tray.recovered_msg`, `tray.day_off_title`, `tray.holiday_msg`, `tray.weekend_msg`. English keeps the Python wording. Minutes and hours in messages use the language's decimal separator. | Hard-coded English. | German users get German text. |
| `timer/` fixtures compare rows in the Python columns: each schema v2 row as the Python app would store it (Berlin wall-clock text, `is_active`, and the two interruption flags). `heartbeat_utc` and `kind` have no Python column; `tt-store` tests check the heartbeat. | | The schema conversion is the `db/` category's subject. |

## App shell

PR 10 replaces the Qt tray and main window with `crates/tt-app`: a tray icon, a floating timer window, and the interruption dialog, on Slint's software renderer. Nothing here changes a fixture; these are the visible differences.

| Rule | Python | Why |
|---|---|---|
| When the timer window is shown, and once a second while it shows, the app checks that at least 60 × 20 px of it lie on a connected monitor; if not, it moves the window to the bottom right of the primary screen. A window on a connected monitor stays where the user put it. | The window kept its last position. After a USB-C dock with an external monitor was unplugged, it showed on the missing monitor, and having no frame and no taskbar button it could not be found until the dock was plugged in again. | Bug fix. `ui::reachable` has unit tests; `crates/tt-app/scripts/offscreen.ps1` checks it live on Windows. |
| The tray menu has Show Window (Hide while the window shows), Stop with the task's name while one runs (`tray.stop_task`), the five most recent active tasks of the last 30 days with a check on the tracked one, and Quit. A task's entry starts it, or stops it when checked. History and the report, task, accounting, and settings windows follow. The timer window's context menu has the same entries. | The tray menu had Show Window and Quit. The main window's context menu had Stop, History, Hide, and Quit. | Switching tasks is the most common action, and the context menu is the only menu on a desktop without a tray. |
| The tray tooltip says `(Paused)` (`tray.paused_title`) after the tick text while the screen is locked. With `show_seconds_in_tray` off it shows hours and minutes. | The last tick text stayed while paused. The setting was saved and read by nothing. | The tooltip says whether the timer counts, and the setting does what its label says. |
| The timer window shows the day's total (`main.today`) from `tt_core::days` next to the task's time, and a Hide button (`main.hide`). Escape and closing hide it, as before. | The task's time only. | The day's total is what the target and limit notices count. |
| The timer window's History, Settings and video tutorial buttons are drawn icons (bar chart, gear, question mark) with the same tooltips' texts as accessible labels, and Hide is a down triangle as the Python ▼ was. The bar keeps the Python window's look: rounded corners (by the window manager on Windows 11, drawn by the app elsewhere), a borderless task input, a green play or orange pause button, and the timer in a capsule. The tutorial plays in the system's video player: the packages put `TimeTracker_VideoTutorial.mp4` next to the program (Windows), in `share/timetracker` (deb, AppImage) or in the bundle's `Resources` (macOS). A missing file shows `main.video_missing`, a failed start `main.video_unavailable`. | 📊, ⚙ and ? buttons; the video played in a player dialog inside the app. | Slint has no video widget, and the software renderer has no color emoji font. The buttons were missing from the first Rust builds. |
| The interruption dialog writes the away minutes with the language's decimal separator. Closing it still counts as a break. | `6.2` in German too. | As for the tray messages. |
| Notices go to the tray icon's balloon on Windows (a toast on Windows 10 and 11), as Qt's `showMessage` did. On Linux they go to an `org.freedesktop.Notifications` service only when one already runs, else to stderr. macOS shows none yet. Preference notices (quirk 23) show once at start, titled `settings.title`. | Qt's `showMessage` on every platform. | Starting a notification service for one message can fail on screen: WSLg's Xfce notifyd did. |
| A second start exits at once with status 0 and leaves the running app alone (`tt_os::InstanceGuard`). | No guard: two instances ran and both wrote the database. | One timer per database. |

## Report, settings, task and accounting windows

PR 12 adds the report window, the settings dialog, the task and accounting windows, and backup and restore to `crates/tt-app`. Their logic stays in `tt_core` and `tt_store`; the windows only call it. No fixture changes except the i18n tables. These are the visible differences.

The report window:

| Rule | Python | Why |
|---|---|---|
| Holidays and the daily target come from `german_state`, `respect_holidays`, and `respect_weekends` in the preferences. The window names the state under its calendar (`report.holidays_of`). | `BY`, whatever the settings said. | Quirk 7. Under `NW`, 6 January 2027 has a target of `work_hours_per_day`; under `BY` it is Heilige Drei Könige (`reports::tests`). |
| The window writes all three reports: the matrix CSV, the detailed CSV, and the Excel workbook, in English or German. Generate opens the system's save dialog (`rfd`) in `reports_directory`, which then remembers the folder of the last report. The default file name is `report_MM_YYYY` with the kind's extension, `report_detailed_MM_YYYY.csv` for the detailed list. | The matrix CSV and Excel, in the app's language, and a separate file field. | The CLI already writes all three. `reports_directory` was saved and read by nothing. |
| Both CSV files from the window start with a UTF-8 BOM and end lines with `\n`. The CLI and the fixtures write no BOM, as before. | A BOM through `utf-8-sig`, with `\r\n` on Windows through text mode. | Excel reads a CSV without a BOM as ANSI and garbles umlauts. |
| A click on a working day marks it as vacation, then sickness, then other time off, then nothing. Each kind's days go to the report as `time_off_configs` with `work_hours_per_day`, named by the first active task of that kind, else by the status text. Weekends and holidays take no click. Excluded tasks are picked from the active tasks and the archived ones with time in the month. Those with time in the month come first and show it; one box above the list excludes or includes them all. | The window sent no time off and no excluded tasks. | The report configuration had both and no way to set them. Quirks 3 and 20 hold. |
| `report_settings.yaml` remembers the kind, the language, the excluded task names, and the marked days per month under `history` (`YYYY-MM` to vacation, sickness, and time-off dates). A file the Python app wrote, `history: {}`, or one that does not parse, gives the defaults: the current month, Excel, the app's language. | Saved `history: {}` and read nothing back. | What the user picked stays for next month. |
| After the report is written, the window closes and a question offers Open Folder or OK, as before. | | |

The settings dialog:

| Rule | Python | Why |
|---|---|---|
| One dialog over `user_prefs.json`, in three tabs: General, Working Time, Backup. It shows every field the app reads: also `unlock_default`, `work_hours_per_day`, `max_daily_hours`, `enable_german_compliance`, `check_breaks`, `check_rest_periods`, and `reports_directory`. The compliance switch reads `settings.compliance_limit` with the typed maximum. `default_report_template` stays hidden: nothing reads it. | No field for these seven; `work_hours_per_day` came from `settings.yaml`. | One preferences file (quirk 8) and the ArbZG checks of quirk 11 need their switches. |
| Hours accept a decimal point or comma, above 0 and up to 24, else the dialog says which field is wrong (`settings.invalid_work_hours`, `settings.invalid_max_hours`) and keeps itself open. | No such fields. | |
| Theme, font size, and language apply to every window while the dialog is open. Cancel puts them back. | Applied on Save; some labels changed only after a restart. | |
| "Start when I log in" shows whether the autostart entry exists and adds or removes it on Save (`tt_os::Autostart`: the value `TimeTracker` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` on Windows, a `.desktop` file on Linux, a LaunchAgent on macOS). The entry's place shows under the switch. | `start_with_windows` was saved and nothing read it. | The label does what it says. |
| "Minimize to tray instead of closing" decides what closing the timer window does: hide it, or quit. Escape always hides it. | Saved and read by nothing; closing always hid the window. | As above. |
| A backup frequency outside 1, 3, 7, 14, and 30 days stays in the list as "Every n days" (`backup.every_n_days`). | Fell back to the first entry and saved 1 day. | Opening and saving the dialog changes nothing. |

The task and accounting windows:

| Rule | Python | Why |
|---|---|---|
| The task window is a table with an edit pane: name, kind (`task_kind.*`), and accounting profile. A task linked to a deleted profile keeps it in the list as `task_edit.deleted_profile`. Archive asks first; Restore does not. | A table edited in place, with no kind. | Quirk 19: the kind decides how time counts, so the user sets it. |
| A task name is trimmed, must not be empty (`task_mgmt.name_required`), and must not match another task's name, archived ones included, under Unicode case folding. Renaming the tracked task renames it in the timer window. | Compared ASCII lowercase with the tasks in the table only, so an archived task's name could repeat while the archived ones were hidden. | Quirk 22, and a typed name must find one task. |
| The accounting window lists the profiles that are not deleted and edits the name and one field per attribute column. An empty value removes the attribute; attributes outside the columns stay. Delete asks first and deactivates the profile (soft delete), as before. The attribute columns are added and removed in the same window; removing one asks first (`acc_mgmt.confirm_remove_column`). | The same, with columns in a context menu. | |

Backup and restore:

| Rule | Python | Why |
|---|---|---|
| Restore asks first, then stops the timer, restores, applies and saves the preferences in the file, and runs the timer's startup again. The message counts profiles, tasks, and entries (`backup.count_*`) and names the copy of the database taken before the restore (`backup.safety_copy`). | Restored while the timer ran on, and kept the old preferences in memory. | The running entry belongs to the data being replaced (backup format v2). |
| Backup Now writes to the folder typed in the dialog, else `backup_directory`, else `backups` in the app's folder (`rust/backups` in the data folder since PR 14), and sets `last_backup_date`. A check every 30 minutes, and once at start, runs the scheduled backup and reports it in a tray message (`backup.auto_done_*`, `backup.auto_failed_*`). | The same check, with hard-coded English messages. | German users get German text. |
| The button and question texts `settings.backup_delete`, `settings.backup_refresh`, and `settings.restore_confirm_msg` lose their emoji. | 🗑️, 🔄, and ⚠️ in front. | The software renderer has no color emoji font and drew a box or nothing. |

All new window texts are i18n keys in `expected-rust/i18n/en.json` and `expected-rust/i18n/de.json`: `report.kind_*`, `report.previous_month`, `report.next_month`, `report.time_off_*`, `report.excluded_*`, `report.holidays_of`, `report.filter_*`, `month.long.*`, `settings.*` (the new fields), `task_kind.*`, `task_mgmt.header_kind`, `task_mgmt.new_task`, `task_mgmt.choose_hint`, `task_mgmt.name_required`, `task_edit.kind`, `task_edit.kind_hint`, `task_edit.deleted_profile`, `action.restore`, `acc_mgmt.columns`, `acc_mgmt.choose_hint`, `acc_mgmt.confirm_remove_column`, and `backup.*`. A test in `crates/tt-app/src/forms.rs` fails when a window uses a key that either table lacks.

## Cutover

PR 14 makes the Rust app the one users run, while the Python app stays usable as a way back. Schema v2 rebuilds the tables and the preferences gained fields, so the Python app could not open what the Rust app writes: the two apps keep separate files. `crates/tt-app/src/first_run.rs` holds the import; no fixture changes except the i18n tables.

| Rule | Python | Why |
|---|---|---|
| The app keeps every file it writes in one folder, `rust` in the data folder (`%APPDATA%\TimeTracker\rust`, `~/.local/share/timetracker/rust`): `timetracker.db`, `user_prefs.json`, `report_settings.yaml`, `backups/`, and the lock file. `tt_os::DataPaths` names them; `DataPaths::python` names the Python app's files, which the app only reads. | One set of files in the data and config folders. | The Python app keeps working on its own data, untouched, until the operator retires it. |
| The first start (no app database, a Python database) copies the Python database with `VACUUM INTO` from a read-only connection, migrates the copy, imports the preferences (quirk 8), copies `report_settings.yaml`, and renames the database into place last. A start that stops earlier leaves no database, and the next start imports again; a failed import shows `first_run.failed` and quits. A start that finds the app's database imports nothing. To import again, quit the app and delete the `rust` folder. | | The copy is one committed state even while the Python app writes, and the database's presence is the only "done" mark, so a crash anywhere converges. |
| The import leaves out `backup_directory` and `last_backup_date`. | | The app's backups go to its own folder, so its retention never deletes a Python backup; the app has made no backup yet, so the next scheduled check makes one. |
| After an import the app shows one notice (`first_run.title`, `first_run.copied`): where the copy went, that the Python files are unchanged, and that only one app should track (`first_run.quit_python`). When the Python data has an open entry, the notice names its start instead (`first_run.python_running`); the app's timer startup closes that entry in its copy at its last saved duration. | | Two apps tracking at once would count the same hours twice once the user goes back. The app does not look for the Python process: an open entry is the case that matters, and it reads the same on every OS. |
| Then, one by one, a yes/no question (`first_run.kind_title`, `first_run.kind_question`) for each task whose name suggests another kind (`TaskKind::suggested_by_name`) than the migration gave it; yes sets the kind. A question left unanswered is not asked again; the task window sets kinds. | Reports matched names by substring. | Quirk 19. |
| The backup list shows the Python app's backups (its `backup_directory`, else `backups` in its data folder) after the app's own, marked `backup.previous_app`. They restore like any v1 file; Delete is off for them. | | The Python app's files stay as they are. |
| The message dialog and the restore question take the height of each new message. | | A longer message was cut at the height of the first one. |
| `--data-dir <dir>` stands for both the data and the config folder: the app's files go to `<dir>/rust`, and a Python app's files in `<dir>` are imported at the first start. | | Tests and scripts run the same paths as a real start. |

New texts: `first_run.*` and `backup.previous_app` in `expected-rust/i18n/en.json` and `expected-rust/i18n/de.json`. The German texts and the notice call the Python app "the previous Time Tracker" ("der bisherige Time Tracker").

## Decisions

| # | Quirk | Decision | Lands in PR | Overlay files |
|---|---|---|---|---|
| 1 | Archived tasks vanish from reports, history, backups, and the daily total. | Fix. Archiving hides a task from pickers, not its past hours. PR 6: `tt_core::days` counts every entry, and the history window shows archived tasks' hours (2026-03-19). PR 7: the reports count them too, and a row names an archived task when it has time in the month (`Old Migration` in March). PR 5: the timer's daily total counts archived tasks (see Timer). | 5, 6, 7, 8 | `expected-rust/regulations/daily_2026-03.json`, `expected-rust/reports/matrix/2026-03.de.csv`, `expected-rust/reports/matrix/2026-03.en.csv`, `expected-rust/reports/detailed/2026-03.csv`, `expected-rust/reports/excel/2026-03.de.json`, `expected-rust/reports/excel/2026-03.en.json`, `expected-rust/timer/target_and_limit.json` |
| 2 | Matrix totals leave out tasks without accounting, including vacation and sickness. A vacation day shows the full target as negative overtime. | Fix. Time off credits the day's target, so a vacation day has 0 overtime. Pause stays out of Total Work. PR 7: work without a profile counts, time off counts up to the target, and Pause and excluded tasks move to their own section (see Reports). | 7 | `expected-rust/reports/matrix/2026-03.de.csv`, `expected-rust/reports/matrix/2026-03.en.csv`, `expected-rust/reports/matrix/2026-04.de.csv`, `expected-rust/reports/matrix/2026-04.en.csv`, `expected-rust/reports/matrix/2026-10.de.csv`, `expected-rust/reports/matrix/2026-10.en.csv`, `expected-rust/reports/matrix/matrix_report_example.en.csv`, `expected-rust/reports/excel/2026-03.de.json`, `expected-rust/reports/excel/2026-03.en.json`, `expected-rust/reports/excel/2026-04.de.json`, `expected-rust/reports/excel/2026-04.en.json`, `expected-rust/reports/excel/2026-10.de.json`, `expected-rust/reports/excel/2026-10.en.json`, `expected-rust/i18n/en.json`, `expected-rust/i18n/de.json` |
| 3 | `excluded_tasks` has no effect. | Fix. Every report excludes tasks by task id. PR 7: names in the configuration match task ids with Unicode case folding; excluded time never counts (see Reports). | 7 | none: Pause is out by its kind already; `reports::tests` exclude a work task |
| 4 | Excel dashboard totals differ from the data sheet totals. | Fix. Both use the matrix totals from #2. PR 7: Total Hours, the doughnut, and the bars all add up to Total Work. | 7 | `expected-rust/reports/excel/2026-03.de.json`, `expected-rust/reports/excel/2026-03.en.json`, `expected-rust/reports/excel/2026-04.de.json`, `expected-rust/reports/excel/2026-04.en.json`, `expected-rust/reports/excel/2026-10.de.json`, `expected-rust/reports/excel/2026-10.en.json` |
| 5 | Excel parses only `MM.YYYY` and falls back to the current month. | Fix. The period is a typed `YearMonth`. Bad input is an error. PR 7: `YYYY-MM` or `MM.YYYY`. | 7 | none: `reports::period` tests |
| 6 | German Excel shows English day names. | Fix. Day names come from the i18n tables. PR 7: month names too, from the new `month.short.*` keys. | 7 | `expected-rust/reports/excel/2026-03.de.json`, `expected-rust/reports/excel/2026-04.de.json`, `expected-rust/reports/excel/2026-10.de.json`, `expected-rust/i18n/en.json`, `expected-rust/i18n/de.json` |
| 7 | The report window always uses `BY`. | Fix. Reports use the configured state. PR 12: the report window builds its `WorkRules` from the preferences, so `german_state` sets the holidays (see Report, settings, task and accounting windows). | 12 | none: no fixture runs the window; `reports::tests` in `tt-app` compare `BY` and `NW` on 6 January 2027 |
| 8 | Preferences are split between `user_prefs.json` and `settings.yaml`. | Fix. One preferences file: `user_prefs.json`. PR 14: the app keeps its own file in its folder. The first start reads the Python app's `user_prefs.json` and the YAML from the user config folder once: a key the JSON file holds wins, the YAML fills the rest, and the result is saved with `"version": 2` as the app's file. Both Python files stay as they were. The files also carry the new `unlock_default` (quirk 13). PR 6: the day status cycle takes `work_hours_per_day` from this file, so a new vacation entry lasts 7.5 h in the seed, not the YAML's 8 h. | 4, 6 | `expected-rust/settings/settings_yaml.json`, `expected-rust/settings/user_prefs_written_defaults.json`, `expected-rust/history/day_status.json` |
| 9 | `settings.yaml` is read from the working directory first. | Fix. Only the user config folder. `TIMETRACKER_*` environment variables and a `.env` file in the working directory are not read either. The fixture's `db_url`, `config_dir`, and `data_dir` keys leave this file, because `tt-os` (PR 9) owns paths and tests them; `env_database_url` leaves with them. | 4 | `expected-rust/settings/settings_yaml.json` |
| 10 | An entry that crosses midnight counts in full on both days in history. Reports use the start day. | Fix. Split entries at midnight everywhere, because ArbZG counts per calendar day. PR 6: `tt_core::days` (see Counting time per day); 2026-03-05 and 2026-03-06 in the history window. PR 7: the reports count through it; the detailed CSV has a row per day part. PR 5: the timer shows the task's time on the local day (see Timer). | 5, 6, 7 | `expected-rust/regulations/daily_2026-03.json`, `expected-rust/reports/matrix/2026-03.de.csv`, `expected-rust/reports/matrix/2026-03.en.csv`, `expected-rust/reports/detailed/2026-03.csv`, `expected-rust/reports/excel/2026-03.de.json`, `expected-rust/reports/excel/2026-03.en.json`, `expected-rust/timer/midnight_crossing.json` |
| 11 | History uses a fixed 10 h limit. `check_breaks` and `check_rest_periods` do nothing. | Fix. Use `max_daily_hours` everywhere. Warn on ArbZG §4 breaks (30 min after 6 h, 45 min after 9 h) and §5 rest (11 h). PR 6: `tt_core::regulations`, rules in History window. | 6 | `expected-rust/regulations/daily_2026-03.json`, `expected-rust/regulations/daily_2026-04.json`, `expected-rust/regulations/daily_2026-10.json`, `expected-rust/i18n/en.json`, `expected-rust/i18n/de.json` |
| 12 | History counts open entries to now. Reports use the last saved duration. | Fix. Both count to now. PR 7: the entry open since 13:00 on 2026-10-30 counts 4 h at the frozen 17:00. | 7 | `expected-rust/reports/matrix/2026-10.de.csv`, `expected-rust/reports/matrix/2026-10.en.csv`, `expected-rust/reports/detailed/2026-10.csv`, `expected-rust/reports/excel/2026-10.de.json`, `expected-rust/reports/excel/2026-10.en.json` |
| 13 | Short locks, and any lock with `ask_on_unlock` off, drop the locked time silently. | Fix. Below the threshold the time counts as work. With `ask_on_unlock` off, the preference `unlock_default` (`work` or `break`, default `break`) applies without a prompt. PR 5: `tt_core::timer` (see Timer). | 5 | `expected-rust/timer/lock_below_threshold.json`, `expected-rust/timer/ask_on_unlock_off.json` |
| 14 | The default threshold is 0, so every lock asks. | Fix. The default is 5 minutes, as `settings.yaml` intended. A value already stored in `user_prefs.json` is kept, because a stored 0 may be the user's choice. | 4, 5 | `expected-rust/settings/settings_yaml.json`, `expected-rust/settings/user_prefs_json.json`, `expected-rust/settings/user_prefs_written_defaults.json`, `expected-rust/timer/default_threshold_zero.json` |
| 15 | The wall-clock timer counts a DST hour as 0 s or 7200 s. | Fix. Durations come from UTC instants. PR 5: `tt_core::timer` (see Timer). | 5 | `expected-rust/timer/dst_spring_forward.json`, `expected-rust/timer/dst_fall_back.json` |
| 16 | Crash recovery loses up to 59 s and adds a leading space to an empty note. | Fix. Persist a heartbeat every 10 s and close the entry at the last heartbeat. The note does not change. PR 5: `tt_core::timer` and `tt_store` (see Timer). | 5 | `expected-rust/timer/crash_recovery.json` |
| 17 | The detailed CSV does not escape quotes. Its Total row has six fixed commas. | Fix. RFC 4180 quoting with the `csv` crate. The Total row has one field per column. | 7 | `expected-rust/reports/detailed/2026-03.csv`, `expected-rust/reports/detailed/2026-04.csv`, `expected-rust/reports/detailed/2026-10.csv` |
| 18 | English holiday names depend on the OS locale. | Fix. Names come from a table in `tt-core`, per language. | 3 | none needed: the fixtures were generated under `en_US.UTF-8`, so every `name_en` in `calendar/` already equals the table (2784 of 2784) |
| 19 | Reports detect vacation by name substring, history by exact name. | Fix. A task kind column. Migration sets the kind from the exact names `Vacation`, `Sickness`, and `Pause`. Substring matches such as `Bildungsurlaub` are listed for the user to confirm on first start; PR 14 asks about each one after the first start's notice (see Cutover). PR 4 adds the column (see Schema v2) and `TaskKind::suggested_by_name` for that list. PR 6: day status and working time come from the kind; Pause is a break, not work. PR 7: the reports count by kind; `Bildungsurlaub` on 2026-03-30 is work, and configured time off takes its task's kind. | 4, 6, 7 | `expected-rust/db/legacy_v1_after_init_db.json`, `expected-rust/db/seed_after_migration.json`, `expected-rust/regulations/daily_2026-03.json`, `expected-rust/regulations/daily_2026-04.json`, `expected-rust/regulations/daily_2026-10.json`, `expected-rust/reports/matrix/2026-03.de.csv`, `expected-rust/reports/matrix/2026-03.en.csv`, `expected-rust/reports/excel/2026-03.de.json`, `expected-rust/reports/excel/2026-03.en.json` |
| 20 | Time off on a holiday adds hours. | Fix. A holiday already meets the target. Time off on a holiday adds nothing and is flagged. PR 7: Day Info says `Holiday: Easter Monday (Vacation not counted)`; the same holds for time off on a weekend. | 7 | `expected-rust/reports/matrix/2026-04.de.csv`, `expected-rust/reports/matrix/2026-04.en.csv`, `expected-rust/reports/matrix/matrix_report_example.en.csv`, `expected-rust/reports/excel/2026-04.de.json`, `expected-rust/reports/excel/2026-04.en.json`, `expected-rust/i18n/en.json`, `expected-rust/i18n/de.json` |
| 21 | A manual entry for an archived task's name creates a duplicate task. | Fix. Offer to restore the archived task, as the main window does. PR 6: `ManualEntry::decide` asks `Question::RestoreTask`. | 6 | `expected-rust/history/manual_entry.json`, `expected-rust/i18n/en.json`, `expected-rust/i18n/de.json` |
| 22 | Name lookup lowercases ASCII only. | Fix. Unicode case folding in Rust, not SQL `lower()`. `Tasks::find_by_name` prefers an active task, then the lowest id, where Python raised on two matches. PR 5: the timer window's name lookup asks to restore an archived `Übergabe` (see Timer). | 4, 5 | `expected-rust/timer/start_by_name.json`. PR 4: unit tests in `tt-core` and `tt-store`. |
| 23 | One invalid field resets all preferences silently. | Fix. Each invalid field falls back to its default on its own, with a notice. Invalid means the wrong JSON type or a value outside the field's domain: an unknown state, theme, language, or `unlock_default`, a font scale outside 0.5 to 2.0, a negative count, a `backup_time` that is not `HH:MM`. A file that does not parse gives defaults and a notice, and stays on disk unchanged. The notice texts are new i18n keys `prefs.invalid_field` and `prefs.unreadable`. | 4 | `expected-rust/settings/user_prefs_json.json`, `expected-rust/i18n/en.json`, `expected-rust/i18n/de.json` |
| 24 | Backups lose archived tasks, inactive profiles, flags, and timestamps. | Fix. Backup format v2 holds every table and column. Restore reads v1 and v2 in one transaction after a safety copy of the database file (see Backup format v2). | 8 | `expected-rust/backup/timetracker_backup_2026-10-30_170000.json`, `expected-rust/backup/restore_into_seed.json`, `expected-rust/backup/schedule.json` |
| 25 | IDs are reused after a delete. | Fix. The new schema uses `AUTOINCREMENT` (see Schema v2). PR 6: the history fixtures show ids that continue after a delete, and undo puts rows back under their old ids. | 4, 6 | `expected-rust/db/schema.json`, `expected-rust/db/legacy_v1_after_init_db.json`, `expected-rust/db/seed_after_migration.json`, `expected-rust/history/day_status.json` |
| 26 | Legacy migration puts `accounting_id` last. | Keep. Code reads columns by name. Schema v2 rebuilds every table, so a legacy database ends with the same columns in the same order as any other; `db/schema.json` lists the same statements for both. | 4 | none, keep |
