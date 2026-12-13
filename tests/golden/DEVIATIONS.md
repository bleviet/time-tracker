# Deviations from the Python fixtures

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

PR 4 moves every database to the Rust schema the first time `tt_store::Store::open` opens it. `PRAGMA user_version` numbers the schema: 0 is a database the Python app wrote, 2 is the Rust schema. The migration runs in one transaction. If any row fails to convert, the database keeps version 0 and every row it had. Opening a version 2 database changes nothing.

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

## Decisions

| # | Quirk | Decision | Lands in PR | Overlay files |
|---|---|---|---|---|
| 1 | Archived tasks vanish from reports, history, backups, and the daily total. | Fix. Archiving hides a task from pickers, not its past hours. | 6, 7, 8 | none yet |
| 2 | Matrix totals leave out tasks without accounting, including vacation and sickness. A vacation day shows the full target as negative overtime. | Fix. Time off credits the day's target, so a vacation day has 0 overtime. Pause stays out of Total Work. | 7 | none yet |
| 3 | `excluded_tasks` has no effect. | Fix. Every report excludes tasks by task id. | 7 | none yet |
| 4 | Excel dashboard totals differ from the data sheet totals. | Fix. Both use the matrix totals from #2. | 7 | none yet |
| 5 | Excel parses only `MM.YYYY` and falls back to the current month. | Fix. The period is a typed `YearMonth`. Bad input is an error. | 7 | none yet |
| 6 | German Excel shows English day names. | Fix. Day names come from the i18n tables. | 7 | none yet |
| 7 | The report window always uses `BY`. | Fix. Reports use the configured state. | 12 | none yet |
| 8 | Preferences are split between `user_prefs.json` and `settings.yaml`. | Fix. One preferences file: `user_prefs.json`, read in place. The first load of a file the Python app wrote merges the YAML from the user config folder: a key the JSON file holds wins, the YAML fills the rest, and the result is saved with `"version": 2`, so later loads skip the YAML. The files also carry the new `unlock_default` (quirk 13). | 4 | `expected-rust/settings/settings_yaml.json`, `expected-rust/settings/user_prefs_written_defaults.json` |
| 9 | `settings.yaml` is read from the working directory first. | Fix. Only the user config folder. `TIMETRACKER_*` environment variables and a `.env` file in the working directory are not read either. The fixture's `db_url`, `config_dir`, and `data_dir` keys leave this file, because `tt-os` (PR 9) owns paths and tests them; `env_database_url` leaves with them. | 4 | `expected-rust/settings/settings_yaml.json` |
| 10 | An entry that crosses midnight counts in full on both days in history. Reports use the start day. | Fix. Split entries at midnight everywhere, because ArbZG counts per calendar day. | 6, 7 | none yet |
| 11 | History uses a fixed 10 h limit. `check_breaks` and `check_rest_periods` do nothing. | Fix. Use `max_daily_hours` everywhere. Warn on ArbZG §4 breaks (30 min after 6 h, 45 min after 9 h) and §5 rest (11 h). | 6 | none yet |
| 12 | History counts open entries to now. Reports use the last saved duration. | Fix. Both count to now. | 7 | none yet |
| 13 | Short locks, and any lock with `ask_on_unlock` off, drop the locked time silently. | Fix. Below the threshold the time counts as work. With `ask_on_unlock` off, the preference `unlock_default` (`work` or `break`, default `break`) applies without a prompt. | 5 | none yet |
| 14 | The default threshold is 0, so every lock asks. | Fix. The default is 5 minutes, as `settings.yaml` intended. A value already stored in `user_prefs.json` is kept, because a stored 0 may be the user's choice. | 4, 5 | `expected-rust/settings/settings_yaml.json`, `expected-rust/settings/user_prefs_json.json`, `expected-rust/settings/user_prefs_written_defaults.json` |
| 15 | The wall-clock timer counts a DST hour as 0 s or 7200 s. | Fix. Durations come from UTC instants. | 5 | none yet |
| 16 | Crash recovery loses up to 59 s and adds a leading space to an empty note. | Fix. Persist a heartbeat every 10 s and close the entry at the last heartbeat. The note does not change. | 5 | none yet |
| 17 | The detailed CSV does not escape quotes. Its Total row has six fixed commas. | Fix. RFC 4180 quoting with the `csv` crate. The Total row has one field per column. | 7 | none yet |
| 18 | English holiday names depend on the OS locale. | Fix. Names come from a table in `tt-core`, per language. | 3 | none needed: the fixtures were generated under `en_US.UTF-8`, so every `name_en` in `calendar/` already equals the table (2784 of 2784) |
| 19 | Reports detect vacation by name substring, history by exact name. | Fix. A task kind column. Migration sets the kind from the exact names `Vacation`, `Sickness`, and `Pause`. Substring matches such as `Bildungsurlaub` are listed for the user to confirm on first start. PR 4 adds the column (see Schema v2) and `TaskKind::suggested_by_name` for that list. | 4, 6, 7 | `expected-rust/db/legacy_v1_after_init_db.json`, `expected-rust/db/seed_after_migration.json` |
| 20 | Time off on a holiday adds hours. | Fix. A holiday already meets the target. Time off on a holiday adds nothing and is flagged. | 7 | none yet |
| 21 | A manual entry for an archived task's name creates a duplicate task. | Fix. Offer to restore the archived task, as the main window does. | 6 | none yet |
| 22 | Name lookup lowercases ASCII only. | Fix. Unicode case folding in Rust, not SQL `lower()`. `Tasks::find_by_name` prefers an active task, then the lowest id, where Python raised on two matches. | 4 | none in PR 4: unit tests in `tt-core` and `tt-store`. PR 5 changes `timer/start_by_name.json`. |
| 23 | One invalid field resets all preferences silently. | Fix. Each invalid field falls back to its default on its own, with a notice. Invalid means the wrong JSON type or a value outside the field's domain: an unknown state, theme, language, or `unlock_default`, a font scale outside 0.5 to 2.0, a negative count, a `backup_time` that is not `HH:MM`. A file that does not parse gives defaults and a notice, and stays on disk unchanged. The notice texts are new i18n keys `prefs.invalid_field` and `prefs.unreadable`. | 4 | `expected-rust/settings/user_prefs_json.json`, `expected-rust/i18n/en.json`, `expected-rust/i18n/de.json` |
| 24 | Backups lose archived tasks, inactive profiles, flags, and timestamps. | Fix. Backup format v2 holds every table and column. Restore reads v1 and v2 in one transaction after a safety copy of the database file (see Backup format v2). | 8 | `expected-rust/backup/timetracker_backup_2026-10-30_170000.json`, `expected-rust/backup/restore_into_seed.json`, `expected-rust/backup/schedule.json` |
| 25 | IDs are reused after a delete. | Fix. The new schema uses `AUTOINCREMENT` (see Schema v2). | 4 | `expected-rust/db/schema.json`, `expected-rust/db/legacy_v1_after_init_db.json`, `expected-rust/db/seed_after_migration.json` |
| 26 | Legacy migration puts `accounting_id` last. | Keep. Code reads columns by name. Schema v2 rebuilds every table, so a legacy database ends with the same columns in the same order as any other; `db/schema.json` lists the same statements for both. | 4 | none, keep |
