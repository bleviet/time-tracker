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
| 8 | Preferences are split between `user_prefs.json` and `settings.yaml`. | Fix. One preferences file. The YAML is read once at migration and merged in. | 4 | none yet |
| 9 | `settings.yaml` is read from the working directory first. | Fix. Only the user config folder. | 4 | none yet |
| 10 | An entry that crosses midnight counts in full on both days in history. Reports use the start day. | Fix. Split entries at midnight everywhere, because ArbZG counts per calendar day. | 6, 7 | none yet |
| 11 | History uses a fixed 10 h limit. `check_breaks` and `check_rest_periods` do nothing. | Fix. Use `max_daily_hours` everywhere. Warn on ArbZG §4 breaks (30 min after 6 h, 45 min after 9 h) and §5 rest (11 h). | 6 | none yet |
| 12 | History counts open entries to now. Reports use the last saved duration. | Fix. Both count to now. | 7 | none yet |
| 13 | Short locks, and any lock with `ask_on_unlock` off, drop the locked time silently. | Fix. Below the threshold the time counts as work. With `ask_on_unlock` off, the preference `unlock_default` (`work` or `break`, default `break`) applies without a prompt. | 5 | none yet |
| 14 | The default threshold is 0, so every lock asks. | Fix. The default is 5 minutes, as `settings.yaml` intended. | 4, 5 | none yet |
| 15 | The wall-clock timer counts a DST hour as 0 s or 7200 s. | Fix. Durations come from UTC instants. | 5 | none yet |
| 16 | Crash recovery loses up to 59 s and adds a leading space to an empty note. | Fix. Persist a heartbeat every 10 s and close the entry at the last heartbeat. The note does not change. | 5 | none yet |
| 17 | The detailed CSV does not escape quotes. Its Total row has six fixed commas. | Fix. RFC 4180 quoting with the `csv` crate. The Total row has one field per column. | 7 | none yet |
| 18 | English holiday names depend on the OS locale. | Fix. Names come from a table in `tt-core`, per language. | 3 | none needed: the fixtures were generated under `en_US.UTF-8`, so every `name_en` in `calendar/` already equals the table (2784 of 2784) |
| 19 | Reports detect vacation by name substring, history by exact name. | Fix. A task kind column. Migration sets the kind from the exact names `Vacation`, `Sickness`, and `Pause`. Substring matches such as `Bildungsurlaub` are listed for the user to confirm on first start. | 4, 6, 7 | none yet |
| 20 | Time off on a holiday adds hours. | Fix. A holiday already meets the target. Time off on a holiday adds nothing and is flagged. | 7 | none yet |
| 21 | A manual entry for an archived task's name creates a duplicate task. | Fix. Offer to restore the archived task, as the main window does. | 6 | none yet |
| 22 | Name lookup lowercases ASCII only. | Fix. Unicode case folding in Rust, not SQL `lower()`. | 4 | none yet |
| 23 | One invalid field resets all preferences silently. | Fix. Each invalid field falls back to its default on its own, with a notice. Invalid means the wrong JSON type or a value outside the field's domain: an unknown state, theme, language, or `unlock_default`, a font scale outside 0.5 to 2.0, a negative count, a `backup_time` that is not `HH:MM`. A file that does not parse gives defaults and a notice, and stays on disk unchanged. The notice texts are new i18n keys `prefs.invalid_field` and `prefs.unreadable`. | 4 | `expected-rust/i18n/en.json`, `expected-rust/i18n/de.json` |
| 24 | Backups lose archived tasks, inactive profiles, flags, and timestamps. | Fix. Backup format v2 holds every table and column. Restore reads v1 and v2. | 8 | none yet |
| 25 | IDs are reused after a delete. | Fix. The new schema uses `AUTOINCREMENT`. | 4 | none yet |
| 26 | Legacy migration puts `accounting_id` last. | Keep. Code reads columns by name, and the harness compares a schema by its set of columns. | 4 | none, keep |
