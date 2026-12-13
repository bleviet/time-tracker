# Rust rewrite plan

Status: accepted by the operator on 2026-12-13. Work runs on branch `rewrite/rust`.

## What changes

The Python/PySide6 app is replaced by a Rust app with a Slint UI on the software renderer. Users keep their data: the new app opens the existing SQLite database and `user_prefs.json` in place.

The work lands as 15 PRs. Each PR passes a slice of the golden fixtures in `tests/golden/` before it merges. The Python app keeps running until PR 14 proves the Rust app replaces it. PR 15 deletes the Python code.

Evidence behind the stack choice is in `C:\Users\blevi\tt-proto\RESULTS.md`. Measured on Windows 11, release builds, N=20, median/p90:

| | Python app | Rust + Slint software |
|---|---|---|
| tray icon visible, cold | 2244 / 2326 ms | 32 / 41 ms |
| first window frame, cold | no window at startup | 82 / 100 ms |
| idle private memory | not measured | 5.6 MB |

## Ground rules for every PR

- **Golden fixtures are the contract.** `tests/golden/expected/` records what the Python app does. A Rust module is done when its fixture category matches, compared as `tests/golden/README.md` "How to compare" says.
- **Fixes go through the overlay, never by editing `expected/`.** A quirk marked *fix* in the decision table gets a replacement file under `tests/golden/expected-rust/` with the same relative path. The harness prefers the overlay file. `tests/golden/DEVIATIONS.md` maps each overlay file to its quirk number. `tests/golden/diff_overlay.py` prints the Python-vs-overlay diff, which is what the reviewer reads. Overlay values are derived from the requirement by hand or by a separate script, never by running the Rust code under test.
- **Pure core, thin shell.** Business logic takes a `Clock` and plain data and returns plain data. Only `tt-store`, `tt-os` and `tt-app` do I/O. This is what lets the golden harness run headless and fast.
- **Model the domain in types.** The timer is a state machine (`Idle`, `Running`, `Paused`), not flags. Task kind (`Work`, `Vacation`, `Sickness`, `Pause`, `TimeOff`) is a column, not a substring match on the name. Instants are stored as UTC with the zone applied at the edges.
- **Allowed breakage.** Until PR 14 the Rust app may lack features. The Python app stays the shipped app. No compatibility shims between the two apps beyond reading the same data files.
- **Checks on every PR.** `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test` (includes the golden harness), and a build on Windows, Linux and macOS in CI.
- **Windows exe manifest.** `tt-app` embeds a manifest with Common Controls v6 (`embed-manifest` in `build.rs`). Without it the exe fails at load with "TaskDialogIndirect not found", as the prototype showed.
- **Commits.** Conventional messages. Small ordered commits inside each PR. PR body per `worker.md`: Why, What changed, Scope, Tradeoffs, Blast Radius, Verification.

## Target layout

```
Cargo.toml                 workspace, release profile: lto, codegen-units=1, strip, panic=abort
crates/
  tt-core/                 domain types, Clock, calendar + German holidays, i18n, timer state machine,
                           regulations, history rules, report models + CSV/XLSX writers. No I/O except writing report bytes to a Vec.
  tt-store/                rusqlite (bundled), schema + migrations via PRAGMA user_version, repositories,
                           preferences (JSON) and settings (YAML) loading, backup/restore.
  tt-os/                   lock monitor (from the prototype's lockmon), data paths, single instance, autostart.
  tt-app/                  Slint UI, tray (tray-icon on Windows/macOS, ksni on Linux), wiring. The only binary users run.
  tt-cli/                  dev tool: open a DB, print reports, run timer scenarios. The live surface for PRs 3 to 9.
  tt-golden/               integration tests: load tests/golden/inputs, run tt-core/tt-store, compare with expected/ + expected-rust/.
```

Key crates: `slint ~1.18` (Slint 1.19 needs rustc 1.95; the Windows host has 1.93), `tray-icon`, `ksni`, `rusqlite` (bundled), `rust_xlsxwriter`, `serde`, `serde_json`, `serde_yaml`, `chrono` + `chrono-tz`, `directories`, `zbus`, `windows-sys`, `objc2`. No async runtime: every DB call is synchronous and takes well under a frame.

## Quirk decisions (accepted 2026-12-13)

`tests/golden/README.md` lists 26 behaviors the fixtures record as-is. Proposal per quirk. *Keep* means the Rust app reproduces the Python output. *Fix* means an overlay file. *Decide* means a product call I can't make for you; the proposal is my recommendation. The operator accepted every proposal on 2026-12-13: each *Decide → fix* row is a fix, and #26 is keep. `tests/golden/DEVIATIONS.md` is the record.

| # | Quirk (short) | Proposal | Lands in |
|---|---|---|---|
| 1 | Archived tasks vanish from reports, history, backups, daily total | **Decide → fix.** Archiving hides a task from pickers, not its past hours. | 6, 7, 8 |
| 2 | Matrix totals leave out tasks without accounting, incl. vacation and sickness; vacation shows full target as negative overtime | **Decide → fix.** Time off credits the day's target, so a vacation day has 0 overtime. Pause stays out of Total Work. | 7 |
| 3 | `excluded_tasks` has no effect | **Fix.** Exclude by task id in every report. | 7 |
| 4 | Excel dashboard totals differ from data sheet totals | **Fix.** Both use the same totals as the matrix (follows #2). | 7 |
| 5 | Excel parses only `MM.YYYY`, falls back to the current month | **Fix.** Period is a typed `YearMonth`; bad input is an error. | 7 |
| 6 | German Excel shows English day names | **Fix.** Day names from the i18n tables. | 7 |
| 7 | Report window always uses `BY` | **Fix.** Reports use the configured state. | 12 |
| 8 | Preferences split between `user_prefs.json` and `settings.yaml` | **Fix.** One preferences file. YAML is read once at migration and merged in. | 4 |
| 9 | `settings.yaml` read from the working directory first | **Fix.** Only the user config folder. | 4 |
| 10 | Midnight-crossing entry counts in full on both days in history; reports use start day | **Decide → fix.** Split at midnight everywhere (ArbZG counts per calendar day). | 6, 7 |
| 11 | History uses a fixed 10 h limit; `check_breaks` and `check_rest_periods` do nothing | **Decide → fix.** Use `max_daily_hours` everywhere. Implement ArbZG §4 breaks (30 min after 6 h, 45 min after 9 h) and §5 rest (11 h) as warnings, or delete the two settings. Proposal: implement. | 6 |
| 12 | History counts open entries to now; reports use last saved duration | **Fix.** Both count to now. | 7 |
| 13 | Short locks and `ask_on_unlock` off drop the locked time silently | **Decide → fix.** Below threshold the time counts as work. With `ask_on_unlock` off, a preference `unlock_default` (`work` or `break`, default `break`) applies without a prompt. | 5 |
| 14 | Default threshold 0, so every lock asks | **Fix.** Default 5 minutes, as `settings.yaml` intended. | 4, 5 |
| 15 | Wall-clock timer: DST hour counts 0 s or 7200 s | **Fix.** Durations from UTC instants. | 5 |
| 16 | Crash recovery loses up to 59 s; leading space in note | **Fix.** Persist a heartbeat every 10 s and close at the last heartbeat. No note change. | 5 |
| 17 | Detailed CSV doesn't escape quotes; fixed six commas in Total row | **Fix.** RFC 4180 quoting via the `csv` crate; Total row sized to the columns. | 7 |
| 18 | English holiday names depend on OS locale | **Fix.** Names from a table in `tt-core`, per language. | 3 |
| 19 | Vacation detected by name substring in reports, exact name in history | **Fix.** Task kind column (see ground rules). Migration sets kind from the current exact names `Vacation`, `Sickness`, `Pause`; substring matches like `Bildungsurlaub` are listed for the user to confirm on first start. | 4, 6, 7 |
| 20 | Time off on a holiday adds hours | **Fix.** A holiday already meets the target; time off on it adds nothing and is flagged. | 7 |
| 21 | Manual entry for an archived name creates a duplicate task | **Fix.** Offer to restore, as the main window does. | 6 |
| 22 | Name lookup lowercases ASCII only | **Fix.** Unicode case folding in Rust, not SQL `lower()`. | 4 |
| 23 | One invalid field resets all preferences silently | **Fix.** Invalid fields fall back one by one, with a notice. | 4 |
| 24 | Backups lose archived tasks, inactive profiles, flags, timestamps | **Fix.** Backup format v2 holds every table and column. Restore reads v1 and v2. | 8 |
| 25 | IDs reused after delete | **Fix.** New schema uses `AUTOINCREMENT`. | 4 |
| 26 | Legacy migration puts `accounting_id` last | **Keep, ignore.** Code reads columns by name; the harness compares schema by column set. | 4 |

## PRs in landing order

| PR | Title | Depends on | Review-gated |
|---|---|---|---|
| 0 | Golden fixtures (branch `test/golden-fixtures`, done) | – | no |
| 1 | Quirk decisions + overlay mechanism | 0 | **yes** (product decisions) |
| 2 | Workspace scaffold, CI, golden harness, i18n | 1 | no |
| 3 | Calendar and German holidays | 2 | no |
| 4 | Store: schema, migrations, repositories, preferences | 2 | no |
| 5 | Timer state machine and lock/unlock policy | 3, 4 | no |
| 6 | Regulations and history rules | 3, 4 | no |
| 7 | Reports: matrix CSV, detailed CSV, Excel | 3, 4 | no |
| 8 | Backup and restore | 4 | no |
| 9 | OS layer: lock monitor, paths, single instance, autostart | 2 | no |
| 10 | App shell: tray, timer window, interruption dialog | 5, 9 | **yes** (interaction) |
| 11 | History window | 6, 10 | **yes** (interaction) |
| 12 | Report, settings, task and accounting windows | 7, 8, 10 | **yes** (interaction) |
| 13 | Packaging and release builds | 10 | no |
| 14 | Cutover: real-data parity and first-run migration | 11, 12, 13 | **yes** (user data) |
| 15 | Delete the Python app | 14 | **yes** (removal) |

Dependency graph:

```
0 ─ 1 ─ 2 ─┬─ 3 ─┬─ 5 ──────────┐
           │     ├─ 6 ──────┐   ├─ 10 ─┬─ 11 ─┐
           ├─ 4 ─┼─ 7 ──┐   │   │      ├─ 12 ─┼─ 14 ─ 15
           │     └─ 8 ──┴───┼───┘      └─ 13 ─┘
           └─ 9 ────────────┴── (10)
```

Parallel waves after PR 2: {3, 4, 9}, then {5, 6, 7, 8}, then {11, 12, 13}. Each PR in a wave owns its own crate module files. The shared files are `Cargo.toml`, `Cargo.lock` and each crate's `lib.rs` `mod` lines. The owner merges a wave one PR at a time and rebases the rest. Parallel workers each get their own worktree.

## PR sections

### PR 1: Quirk decisions + overlay mechanism

- [x] Depends on: PR 0 merged or stacked. Stacked on `6b9b2eb` in `rewrite/rust`.
- [x] Files: `tests/golden/DEVIATIONS.md`, `tests/golden/diff_overlay.py`, `tests/golden/expected-rust/.gitkeep`, `tests/golden/README.md` (one section). Plus `tests/test_diff_overlay.py` and the overlay entry in `tests/golden/.editorconfig`.
- [x] Change: record the operator's keep/fix answer for all 26 quirks with the PR that lands each fix. Add the overlay rule and the diff script. 25 fix, 1 keep (#26), in `DEVIATIONS.md` "Decisions".
- [x] Result: one table a reviewer reads to know every intended behavior change. `DEVIATIONS.md`.
- [x] Unit: `diff_overlay.py` on an empty overlay prints nothing and exits 0; with a dummy overlay file it prints the diff. `uv run --no-sync pytest -q tests/test_diff_overlay.py`: 5 passed.
- [x] Live: n/a, no runtime surface.
- [x] Perf: n/a.

### PR 2: Workspace scaffold, CI, golden harness, i18n

- [x] Depends on: PR 1. Stacked on `725e868`.
- [x] Files: `Cargo.toml`, `crates/*/Cargo.toml`, `crates/*/src/lib.rs` or `main.rs`, `crates/tt-core/src/i18n.rs`, `crates/tt-golden/**`, `.github/workflows/rust.yml`, `rust-toolchain.toml`. Plus `crates/tt-app/build.rs` (manifest), `.gitattributes` (no line-ending conversion of fixtures), and `/target/` in `.gitignore`.
- [x] Change: empty crates with the layout above. `tt-golden` walks `expected/`, applies the overlay, and runs one test per fixture category. A category is listed in `crates/tt-golden/required.toml` once its PR lands; unlisted categories report "pending" without failing. i18n loads `tests/golden/expected/i18n/{en,de}.json` at build time (`include_str!`) as the Rust translation tables, with `{name}` placeholders. Also in `tt-golden`: `sqlite` (rows and column sets) and `xlsx::xlsx_to_data`, the Rust port of the reference parser for PR 7. To add a category, write a module with `check`, add it to `CATEGORIES` in `src/lib.rs`, and list it in `required.toml`.
- [ ] Result: `cargo test` green on three OSes. i18n category required and passing. PENDING-HUMAN: macOS needs a CI run (a push) or a Mac. Linux (WSL) and the Windows host are green; `cargo check --workspace --all-targets --target aarch64-apple-darwin` is green with `LIBSQLITE3_SYS_USE_PKG_CONFIG=1`, which skips compiling the bundled SQLite C source.
- [x] Unit: i18n round-trip of all 258 keys in both languages; missing key returns the key, as Python's `tr()` does. Golden `i18n` category plus `tt-core` `i18n::tests` (6 tests). Breaking `tr` fails both files with 258 differences each.
- [ ] Live: CI run on `windows-latest`, `ubuntu-latest`, `macos-latest` shows the harness summary line with `i18n: pass` and other categories `pending`. PENDING-HUMAN: no push allowed, so `.github/workflows/rust.yml` is written but has not run. `cargo test --workspace` prints the line on Linux and on the Windows host.
- [x] Perf: `cargo test -p tt-golden` wall time recorded as baseline (budget < 30 s). Warm: 0.10 s, 5 runs, range 0.10 to 0.10 s; the `golden` binary alone takes under 0.01 s. Cold build plus run: 8.85 s, 1 run, mostly compiling the bundled SQLite.

### PR 3: Calendar and German holidays

- [x] Depends on: PR 2. Stacked on `3f96af2`.
- [x] Files: `crates/tt-core/src/calendar/**`, `crates/tt-golden/required.toml`, `tests/golden/expected-rust/calendar/*` (only if quirk 18 changes English names). Plus `crates/tt-golden/src/calendar.rs` (the category), `crates/tt-cli/src/holidays.rs` (the live command), `chrono` in the `tt-core`, `tt-golden` and `tt-cli` manifests, and the quirk 18 row of `DEVIATIONS.md`. No overlay: quirk 18 changes no fixture.
- [x] Change: table-driven holidays for 16 states: fixed dates, Easter-relative dates (computus), Buß- und Bettag, and the state-specific rules the `holidays` 0.89 library applies. Working-day counts with `respect_holidays` and `respect_weekends`. `calendar/rules.rs` `RULES`: 26 rows of holiday, states and years, read from `holidays/countries/germany.py` (public category only, as the Python app asks; years 1991 to 2100). Quirk 18: English names come from `Holiday::name`. The fixtures were generated under `en_US.UTF-8`, so all 2784 `name_en` values already equal the library's `en_US` catalog, and no overlay is needed.
- [x] Result: `calendar` category passes for all 16 states, 2020 to 2035. `golden: ... calendar: pass (16 files) ...` on Linux and the Windows host. Moving Frauentag MV to 2022 fails `MV.json`; renaming Labor Day fails all 16 files.
- [x] Unit: golden `calendar/*.json`; plus Easter dates 1900 to 2100 against a published table. `easter_matches_the_published_table_from_1900_to_2100` checks all 201 years in `calendar/easter_1900_2100.txt`, from the Royal Observatory of Belgium table; the US Census Bureau table gives the same dates for 1900 to 2099. Five more tests cover dates outside the fixtures (two holidays on one day, Reformationstag 2017, the 1991 and 2100 bounds, Buß- und Bettag before and after 1995), with values from the Python app.
- [x] Live: `tt-cli holidays --state BY --year 2027` matches `uv run python -c` on the same call. `diff` of the Python `CalendarService` output (run under `en_US.UTF-8`) and `tt-cli` output: empty, 27 lines, on Linux and with `tt-cli.exe` on Windows. The same diff over all 16 states and every year from 1985 to 2105 is empty (49,978 lines). Under `LANG=C` or `de_DE.UTF-8` the Python English column turns German on 12 lines; `tt-cli` does not (quirk 18).
- [x] Perf: all 16 states × 16 years computed in < 50 ms. `cargo test -p tt-core --release -- --ignored --nocapture calendar_perf` computes everything the 16 fixtures hold: 13.1 ms median of 20 runs, range 12.6 to 13.6 ms, three invocations on WSL; 13.9 to 14.1 ms medians on the Windows host. The limit is the per-day scan of the 26 rules. Computing Easter once per query and storing states as a bit set took it from 35 ms.

### PR 4: Store: schema, migrations, repositories, preferences

- [x] Depends on: PR 2. Rebased onto `6f589d8` (PRs 3 and 9 merged); `german_state` reuses PR 3's `calendar::State`, and the preference paths come from PR 9's `DataPaths::preferences` and `settings_yaml`.
- [x] Files: `crates/tt-store/**`, `crates/tt-core/src/model.rs`, `crates/tt-golden/required.toml`, overlays for `db/`, `settings/`. Plus `crates/tt-core/src/model/preferences.rs`, `crates/tt-core/build.rs` and `src/i18n.rs` (i18n overlay), `crates/tt-golden/src/{db,settings,scratch}.rs`, two Python-input tests in `crates/tt-golden/src/sqlite.rs`, `crates/tt-cli/src/db.rs`, `tests/golden/derive_store_overlays.py`, overlays for `i18n/`, and `tests/golden/DEVIATIONS.md` ("Schema v2" and rows 8, 9, 14, 19, 22, 23, 25, 26).
- [x] Change: open the Python schema as `user_version = 0`. Migrations: v1 adds `accounting_id` when missing (legacy DB), v2 adds task `kind`, UTC columns, `AUTOINCREMENT` tables via copy-and-rename, and a `heartbeat_at` column. Migrations run in one transaction and are idempotent. Repositories mirror the Python ones that the fixtures exercise. Preferences: one JSON file in the user config folder, merging the old YAML once (quirks 8, 9, 14, 23). Name lookup with Unicode case folding (22). As built: v2 reads every row, rebuilds the tables, and writes each row back converted; instant columns are `start_utc`, `end_utc`, `created_utc`, `archived_utc`, `heartbeat_utc`, read as Berlin time with `fold=0` (DEVIATIONS "Schema v2"). The one preferences file is `user_prefs.json` where the Python app keeps it, which on Windows is the config folder.
- [x] Result: `seed.sqlite` and `legacy_v1.sqlite` open, migrate, and read back the same rows as `db/` and `settings/` fixtures (plus overlays). Golden `db: pass (3 files)` and `settings: pass (3 files)`; `db/seed_after_migration.json` holds all 113 seed entries in UTC, derived by `derive_store_overlays.py --check` (exit 0).
- [x] Unit: golden `db/`, `settings/`; migrating twice is a no-op; a migration that fails midway leaves the DB at its old version. `tt-store` tests: `opening_a_migrated_database_changes_nothing` (file bytes identical), `failure_midway_leaves_the_old_version` (bad value in the last converted row, after every table was rebuilt: `user_version` 0 and every row unchanged). Mutations caught: committing v1 separately, picking the second DST occurrence, dropping `AUTOINCREMENT`, a threshold default of 0.
- [x] Live: `tt-cli db info <copy of the operator's real DB>` migrates a copy and prints row counts equal to the Python app's counts on the original. Tasks 24 (7 archived), entries 41 (0 running), profiles 0, from sqlite3 on the original, from the Python repositories on a copy, and from `db info`. All 65 migrated rows equal the independent Python conversion of the original. `user_prefs.json`: 0 notices. Original unchanged (sha256).
- [x] Perf: open + migrate of the real DB copy < 100 ms; plain open of a migrated DB < 10 ms. Release `tt-cli`, 10 fresh copies each. WSL: open + migrate 1.03 ms median (0.97 to 1.39), reopen 0.05 ms (0.05 to 0.09). Windows host: 6.28 ms (5.70 to 6.51), reopen 0.80 ms (0.71 to 0.94). Bound by page writes and 4 fsyncs per migration (strace on WSL); the Windows gap is inferred to be the slower NTFS flush.

### PR 5: Timer state machine and lock/unlock policy

- [x] Depends on: PR 3, PR 4. Rebased onto `6239938` (PRs 3, 4, 6, 7, 8, 9 merged); counts time through PR 6's `tt_core::days` and `regulations::WorkRules`, and uses PR 4's `Store`, `Preferences` and `names_match`.
- [x] Files: `crates/tt-core/src/timer/**`, `crates/tt-store/src/timer_repo.rs`, `crates/tt-golden/src/timer.rs`, overlays for `timer/`. Plus `crates/tt-store/tests/timer.rs`, `crates/tt-store/src/lib.rs` (`StoreError::NoRunningEntry`, the books cache), `crates/tt-golden/required.toml`, `crates/tt-cli/src/timer.rs` (the live command, with a `tt-golden` dependency), `tests/golden/derive_timer_overlays.py`, overlays for `i18n/` (9 tray keys), and `tests/golden/DEVIATIONS.md` ("Timer" and rows 1, 10, 13, 14, 15, 16, 22).
- [x] Change: `Idle | Running { entry, since } | Paused { entry, locked_at }` with events `Start`, `StartByName`, `Stop`, `Tick`, `Lock`, `Unlock { choice }`, `Restart`. The machine returns effects (persist, notify, show dialog) instead of calling the UI. Target and limit notifications. Startup steps: default tasks, holiday notice, crash recovery from `heartbeat_at` (16). Lock policy per quirks 13, 14. Durations from UTC instants (15). As built: `Timer::handle(&Event, now, &Books) -> Step { writes, effects }`; `State::Running` also holds the last heartbeat and the last target check. Restart is `Timer::startup`, because a new process has no machine state. `Store::start_timer` and `Store::timer_event` apply each step in one transaction. A dialog is answered by sending the event again with the answer (`Unlock { choice: Some(..) }`, `StartByName { restore: Some(..) }`). Heartbeat on start, every 10 s of ticks, at a lock and at a resume. Target and limit notices fire once, when today's total crosses them (DEVIATIONS "Timer").
- [x] Result: all 15 timer scenarios pass, with overlays for DST, crash recovery and lock policy. `golden: ... timer: pass (15 files)`. The nine overlays (`lock_below_threshold`, `ask_on_unlock_off`, `default_threshold_zero`, `midnight_crossing`, `dst_spring_forward`, `dst_fall_back`, `target_and_limit`, `crash_recovery`, `start_by_name`) come from `derive_timer_overlays.py --check` (exit 0), which also reproduces the 6 unchanged Python fixtures exactly.
- [x] Unit: golden `timer/`; property test: for any event sequence, total recorded seconds ≤ real elapsed seconds, and entries never overlap. `tt-store` `any_event_sequence_records_at_most_the_real_time_and_never_overlaps`: a seeded generator, 100 preference sets × 80 events, with restarts, lock answers and sleep gaps, starting on a plain day, before midnight, and on both DST nights. It checks after every event: no overlap, a closed entry records exactly its real time, the total is at most the elapsed time, and one open entry matches the state. Every effect kind comes up at least 10 times. Plus 22 `timer::tests` (each lock branch, DST, heartbeat, recovery, target and limit, names) and 5 more `tt-store` timer tests. Mutations caught: 13 of 13 (threshold boundary, stop while paused at now, target on every tick, recovery without heartbeat, break reopening at the lock, `unlock_default` ignored, ASCII-only names, durations 1 s long, archived tasks left out, close keeping the heartbeat, cache ignoring writes, no heartbeat at a lock, 60 s heartbeat).
- [x] Live: `tt-cli timer run tests/golden/inputs/timer_scenarios.json --scenario lock_above_threshold_break` prints the same log as the fixture. Byte-identical to `expected/timer/lock_above_threshold_break.json`; all 15 scenarios byte-identical to their fixture or overlay, on WSL and with `tt-cli.exe` on the Windows host. Real DB copy (`--db`, after `chmod u+w`): start by name, lock 400 s, answer break, stop. Tasks 24 to 25, entries 41 to 43, running 0 to 0; the two new entries record 65 s and 30 s; original unchanged (sha256).
- [x] Perf: n/a, no hot path; a tick does no DB write except the 10 s heartbeat. `timer_repo::tests::a_tick_writes_nothing_but_the_heartbeat_every_ten_seconds`: 60 ticks change 6 rows, one at each tenth second, counted with `total_changes`. Between heartbeats a tick reads no rows either: the books are cached by local date and `total_changes`, which took the golden replay of 65,441 ticks from 7.9 s to 2.05 s (debug build on WSL, median of 5 runs, range 2.03 to 2.08 s).

### PR 6: Regulations and history rules

- [x] Depends on: PR 3, PR 4. Branched from `49fbe64`; uses PR 3's `HolidayCalendar` and PR 4's `Store`, `Preferences`, `TaskKind` and repositories.
- [x] Files: `crates/tt-core/src/regulations/**`, `crates/tt-core/src/history/**`, overlays for `regulations/`, `history/`. Plus the shared primitive `crates/tt-core/src/days.rs` (for PRs 5 and 7), `crates/tt-core/src/model/changes.rs` (`ChangeSet`), `crates/tt-store/src/changes.rs` (`Store::apply`) and `Entries::restore`, `crates/tt-golden/src/{regulations,history,seed}.rs`, `crates/tt-cli/src/day.rs`, `tests/golden/derive_history_overlays.py`, overlays for `i18n/` (21 new keys), and `tests/golden/DEVIATIONS.md` ("Counting time per day", "History window", rows 1, 8, 10, 11, 19, 21, 25).
- [x] Change: per-day view model (status, holiday, entries, summary, total, overtime, violations) as a pure function. Midnight split (10), one limit source and ArbZG §4/§5 checks (11), archived hours counted (1), task kind (19). Manual entry validation and the day-status cycle with undo, as commands returning DB changes and prompts (21). As built: `days::segments` cuts entries at local midnight from UTC instants and spreads recorded seconds in proportion; `history::day_views` builds the views; `regulations::check_day` checks the limit (`max_daily_hours`), §4 (30/45 min, 15 min pieces, 6 h in a row) and §5 (11 h), each behind its switch; Pause is a break, not working time. `ManualEntry::decide`, `cycle_day_status` and `undo` return `Outcome::{Refused, Ask, Apply(Plan)}`; `Store::apply` writes a `ChangeSet` in one transaction, and undo restores the old rows with their ids.
- [x] Result: `regulations` and `history` categories pass with overlays. Golden `history: pass (2 files), regulations: pass (3 files)`, both in `required.toml`; overlays derived by `derive_history_overlays.py --check` (exit 0), never from Rust output. Mutations caught: all seconds on the first day, running flag off, running from stored duration, Pause as work, target on every day, create instead of restore, undo with new ids, vacation status ignored.
- [x] Unit: golden fixtures; ArbZG cases: 6 h 01 min without break warns, 9 h 01 min with 30 min break warns, 10 h 59 min rest between days warns. `regulations::tests::{six_hours_one_minute_without_a_break_warns, nine_hours_one_minute_with_a_thirty_minute_break_warns, ten_hours_fifty_nine_minutes_of_rest_between_days_warns}` plus night-work rest, 15 min pieces, switches; `days` 11 tests (midnight, DST 23/25 h days, sums exact); `history` 12 tests; `tt-store` `changes` 3 tests. Mutations caught: no 15 min floor, stretch 6 h 02, rest 10 h 59, 45 min after 9 h 02, 30 min at exactly 6 h.
- [x] Live: `tt-cli day 2026-03-03 --db seed.sqlite` prints the same view the Python history window shows for that day (screenshot of the Python window attached to the PR). Python `HistoryWindow` grabbed offscreen on a seed copy; entry rows and summary identical. Total 11:00 vs 11:30, Overtime +03:30 vs +04:00, the 9.5 h limit line, the new §4 line, and the 3.5 h target line differ, each by a "History window" row (Pause is a break; quirk 11). Real DB copy: `tt-cli day` for each month Jan to Jun 2026 equals the independent `derive_history_overlays.day_view` on every day (181 of 181), also with every check on; original unchanged (sha256). Attaching the screenshot: PENDING-HUMAN, workers open no PRs; the PNG is in the PR 6 scratch dir.
- [x] Perf: one month of day views on the real DB copy < 20 ms. Release `tt-cli day 2026-02 --time`, 15 runs: query + views 0.22 ms median (0.21 to 0.33), views alone 0.04 ms; whole process 2.13 ms (1.95 to 3.21), bound by process start and SQLite open (0.17 ms), not the views. March: 0.22 ms (0.21 to 0.35). Seed March (76 entries): 0.34 ms. WSL only.

### PR 7: Reports: matrix CSV, detailed CSV, Excel

- [x] Depends on: PR 3, PR 4. Branched from `77db01b`; uses PR 3's `HolidayCalendar`, PR 4's `Store`, `Preferences` and `TaskKind`, and PR 6's `days::segments` and `WorkRules`.
- [x] Files: `crates/tt-core/src/reports/**`, overlays for `reports/`. Plus `crates/tt-store/src/reports.rs` (`Store::report_rows`, `read_report_config`), `crates/tt-golden/src/reports.rs` (required in `required.toml`), `crates/tt-cli/src/report.rs`, `tests/golden/derive_report_overlays.py`, overlays for `i18n/` (15 new keys), the `csv` crate, and `tests/golden/DEVIATIONS.md` ("Reports", rows 1 to 6, 10, 12, 17, 19, 20).
- [x] Change: one `ReportData` model built from entries, calendar and time off, then three writers. Matrix CSV with QLocale-equivalent date and number formatting for en and de. Detailed CSV with real quoting (17). Excel with `rust_xlsxwriter`, same sheets, formulas, formats and charts. Fixes 1, 2, 3, 4, 5, 6, 10, 12, 19, 20. As built: `ReportData::build` counts through `days::segments` and `DayBalance` (one overtime with the history window), credits time off up to the target (sickness, vacation, other), flags time off on a day without target, excludes tasks by id; `matrix_csv`, `detailed_csv` and `excel` write it; `YearMonth` parses `YYYY-MM` or `MM.YYYY`; `qlocale_fixed1` matches PySide6 6.10 'f',1 output.
- [x] Result: `reports` category passes; Excel compared through the `xlsx_to_data` shape (port the parser to Rust in `tt-golden`). Golden `reports: pass (16 files)`, overlays derived by `derive_report_overlays.py --check` (exit 0), never from Rust output; Excel through the PR 2 Rust `xlsx_to_data`. Mutations caught: time off not capped, QLocale ties rounded down, archived task names hidden, default slices colored, wrong vacation fill, detailed CSV quoting, holiday flag dropped, English day names, a Saturday target, detailed row order.
- [x] Unit: golden fixtures for 3 months × 2 languages plus `matrix_report_example`. Plus `reports::tests` (13: exclusion, Pause by kind, credit order, time off on a holiday and a weekend, overtime equal to `check_day` on every day, slice order, archived names, running entry, RFC 4180 quoting, empty month, compliance on working time only), `period`, `text`, `config` tests, two `tt-store` tests and a `tt-golden` width test. Mutations caught: Pause counted, exclusion off, slice order, credit order, limit counting time off, excluded rows in the detailed CSV, profile column width without account columns.
- [ ] Live: generate all three reports from a copy of the operator's real DB for the last 3 months with Python and with `tt-cli report`. Open both Excel files side by side. Every difference maps to a row in `DEVIATIONS.md`. Done but the viewing: Apr, May, Jun 2026 on a chmod'ed copy, Python services vs release `tt-cli report`, 15 files per side; original unchanged (sha256). Detailed CSV: data rows identical, the Total row differs in 3 of 3 (row 17). Matrix CSV: 6 of 6 differ only in the new no-profile work row, Total Work and Overtime (row 2), and the dropped "Tasks without Accounting" section (Reports: last section); header, Day Info and Daily Target identical. Excel: Data sheet as the matrix, plus German date headers (row 6); Hidden_Chart_Data identical; dashboard cards differ in the last float digit only (Reports: whole seconds / 3600) and the doughnut lists no point for default slices (Reports: doughnut). The profile column width without account columns differed and now matches Python. Opening both Excel files side by side: PENDING-HUMAN, a person has to look; the files are in the PR 7 scratch dir.
- [x] Perf: Python vs Rust report time on the real DB copy, measured with `benchmark-checklist`. Fails if Rust is slower than Python. Rust is faster. 7 alternating rounds of 15 reports; Python service call (warm process) vs a whole release `tt-cli` process: detailed 24.7 ms vs 13.6 ms, matrix 22.6 ms vs 11.5 ms, Excel 30.6 ms vs 17.8 ms (medians; rank-sum p < 5e-5 each); Python's first matrix call per process 188 ms. Rust in-process 0.9, 1.0 and 5.1 ms. Python is bound by aiosqlite thread hand-offs and SQLAlchemy statement compiling (cProfile), the Rust process by process start; another process held ~45% CPU throughout, so the sides were interleaved. WSL only.

### PR 8: Backup and restore

- [x] Depends on: PR 4. Built on `rewrite/rust` at 49fbe64.
- [x] Files: `crates/tt-store/src/backup.rs`, overlays for `backup/`. Plus the `lib.rs` module line, `legacy_kind` made `pub(crate)` in `schema.rs`, `crates/tt-golden/src/backup.rs` with its registry and `required.toml` lines, `Golden::python_fixture` in `fixture.rs` (the v1 restore reads the Python file that the v2 overlay replaces), `crates/tt-cli/src/backup.rs`, `tests/golden/derive_backup_overlays.py`, and `tests/golden/DEVIATIONS.md` ("Backup format v2", row 24).
- [x] Change: format v2 with all tables and columns (24). Restore accepts v1 and v2, runs in one transaction, and takes a safety copy of the DB file first. Scheduling decision (`should_backup`) and retention as pure functions. As built: v2 holds every schema v2 column of every row, archived and deleted rows included, UTC instants, `"version": 2` and `created_utc` from the caller's clock, with keys sorted. `Store::restore` writes `timetracker_db_before_restore_<local time>.db` beside the DB with `VACUUM INTO` (never overwrites) and returns its path, then deletes and inserts with the file's ids in one transaction. `should_backup`, `backups_in`, `expired` are pure; `list_backups`, `create_backup`, `run_scheduled` do the file work. Names stay `timetracker_backup_YYYY-MM-DD_HHMMSS.json`. What a v1 restore cannot bring back is listed in DEVIATIONS "Backup format v2".
- [x] Result: `backup` category passes; a v1 file from the Python app restores. Golden `backup: pass (3 files)`, required. The three overlays come from `derive_backup_overlays.py` (`--check` exit 0), never from the Rust output. `restore_into_seed.json` restores the Python v1 fixture file (3 profiles, 9 tasks, 112 entries) and the v2 file of the seed (4, 10, 113: every row back); `schedule.json` keeps all 12 Python decisions and 10 scheduled runs.
- [x] Unit: golden fixtures; v2 backup → restore → backup gives identical bytes; restore interrupted midway leaves the DB unchanged. `tt-store` tests `v2_backup_restore_backup_gives_identical_bytes` (deleted profile, archived task, all interruption states, running entry with heartbeat, non-ASCII), `failing_restore_leaves_the_database_unchanged` (the last entry breaks a foreign key after every delete and insert ran: all rows as before, and the safety copy equals them), `safety_copy_holds_the_database_before_the_restore`, `v1_file_reads_with_local_times_and_without_lost_links`. Mutation caught: running the restore outside the transaction fails the midway test.
- [x] Live: restore the operator's latest real Python backup file into a scratch DB with `tt-cli backup restore`; row counts match the backup file. The operator's data has no Python backup file, so the Python `BackupService` wrote one from a scratch copy of the real DB (`HOME` pointed at a scratch folder). `tt-cli backup restore` put it into an empty scratch DB: 0 profiles, 17 tasks, 41 entries, equal to the file (PASS; the file holds the 17 of 24 tasks that are not archived). Then `tt-cli backup create` on a migrated copy and `restore` into another empty scratch DB: profiles 0/0, tasks 24/24, entries 41/41, every row and column equal (PASS), and a backup of the restored DB equals the first apart from `created_utc` (PASS). The real data folder's mtimes are unchanged. Counts only, in the scratch logs `live.log` and `live-v2.log`.
- [x] Perf: n/a, runs in the background.

### PR 9: OS layer

- [x] Depends on: PR 2. Built on `rewrite/rust` at 3f96af2.
- [x] Files: `crates/tt-os/**`, plus the `lockwatch` subcommand in `crates/tt-cli`.
- [x] Change: port `lockmon` from the prototype. Windows: WTS session notifications. Linux: logind Lock/Unlock/LockedHint/PrepareForSleep and screensaver ActiveChanged over zbus. macOS: `com.apple.screenIsLocked` / `screenIsUnlocked`, plus sleep/wake as `macos_monitor.py` does today. Data paths that match the Python app (`%APPDATA%\TimeTracker`, `~/.local/share/timetracker`) so PR 14 finds existing data. Single instance. Autostart entry per OS. Evidence: API and locations in `crates/tt-os/README.md`. `DataPaths` resolves to the folders that hold the Python data on this Windows host and in WSL (existence checked only).
- [x] Result: one `LockEvent` stream on all three OSes. `tt_os::lock::start(callback)`. Repeats are dropped, so `Locked`/`Unlocked` alternate. macOS is type-checked only (`cargo clippy --target aarch64-apple-darwin -p tt-os -p tt-cli` clean).
- [x] Unit: event parsing; path resolution per OS. 21 tests on Linux, 16 on Windows (plus 2 ignored live tests): window messages, mac notification names, zbus signals built as real `Message`s, the repeat filter, paths per OS with a fake env, the single-instance guard (second guard and a second process refused, released on drop), and autostart file contents in a temp home. The Run key round trip runs in a scratch HKCU key.
- [ ] Live: Windows: operator presses Win+L, waits 10 s, unlocks; `tt-cli lockwatch` prints `Locked` then `Unlocked` about 10 s apart. Linux: same on a real GNOME or KDE session (not WSL). macOS: same on a Mac, or marked unproven. PENDING-HUMAN: a real lock needs a person. Windows one-liner: `C:\Users\blevi\tt-build\pr9\tt-cli.exe lockwatch 60`, then Win+L, wait 10 s, unlock. Linux and macOS: `cargo run --release -p tt-cli -- lockwatch 60` on a real desktop session; macOS is unproven until then. Synthetic runs passed: `scripts/fake-lock.ps1` posted 400 LOCK/UNLOCK messages to `tt-cli lockwatch` on Windows, 400/400 printed in order; `scripts/fake-lock.sh` sent 400 gdbus signals on the WSL system and session buses, 400/400 printed with the right kind. The real HKCU Run key create-then-delete was checked with `reg.exe` and removed.
- [x] Perf: lock event reaches the callback < 100 ms after the OS sends it (timestamps in the log). Synthetic, release: Windows cross-process p90 0.050 to 0.078 ms, max 7.0 ms on the cold first event (4 runs × 100); Linux in-process zbus p90 0.163 to 0.174 ms (3 × 100). Table and limits in `crates/tt-os/README.md`. The OS-side delay of a real lock is not observable and not included.

### PR 10: App shell

- [x] Depends on: PR 5, PR 9. Built on `rewrite/rust` at 3b4024f.
- [x] Files: `crates/tt-app/**` (shell, tray, timer window, interruption dialog), `crates/tt-app/build.rs` (manifest). Layout and how PRs 11 and 12 add windows: `crates/tt-app/README.md`.
- [x] Change: tray with the Python menu items, floating timer window with task entry and autocomplete, interruption dialog, global shortcut Ctrl+Shift+T, notifications. Linux tray through `ksni`. macOS tray created after the event loop starts. No splash screen: startup is fast enough without one. Evidence: the tray menu keeps Show Window and Quit and adds Stop and the recent tasks (rows under App shell in `tests/golden/DEVIATIONS.md`). Ctrl+Shift+T works in every window of the app, not system-wide, as the kickoff asked; from another app, the tray icon shows the window. Notifications: a balloon on the tray icon on Windows (seen in the live run below); on Linux only through a notification service that already runs. macOS: the tray is created in `invoke_from_event_loop`; type-checked only (`cargo check --target aarch64-apple-darwin -p tt-app --all-targets` clean), and it shows no notifications yet.
- [ ] Result: a usable daily tracker on Windows and Linux. PENDING-HUMAN: needs a person using it for a day. On Windows the tray, balloons, timer window and lock flow ran live. Linux ran only under WSLg: the window renders (`--measure` first frame), but WSLg has no StatusNotifierItem host, so the app runs without a tray icon (the timer window's context menu has every command, and Hide minimizes). The `ksni` tray and the notifications need a run on a GNOME or KDE desktop.
- [x] Unit: view-model tests for timer text and menu state. 24 tests in `crates/tt-app` (`cargo test -p tt-app`), 13 of them in `src/view/tests.rs`: clock text, tray icon per state, tooltip in English and German, paused and without seconds, tray menu idle and tracking, context menu, command ids, effect to reaction for every effect, away message decimal separator, restore question. The rest: suggestions, day totals, options.
- [x] Live: start the app, start a task by name, lock for 6 min, choose "break", check the history rows in the DB show the gap. Repeat with "work". Run with `crates/tt-app/scripts/live-lock.ps1` on Windows against a dev-hooks build on a copy of the seed database: it posts the WM_WTSSESSION_CHANGE lock and unlock messages Windows sends on Win+L to the app's lock window (the PR 9 `fake-lock.ps1` method; a real Win+L is PR 9's pending check) and moves the app clock 360 s while locked. Break: entry 114 ends at the lock, entry 115 starts 363.9 s later. Work: one 370 s entry, `interruption = handled`. Both runs: the dialog opened and closed, the app quit through its own command, 0 processes left.
- [x] Perf: cold start to tray icon and to first timer-window frame on Windows, N=20, with the prototype's `measure.ps1`. Baseline: Python 2244 ms cold to tray. Fails above 100 ms p90 to tray or 150 ms p90 to first frame. `crates/tt-app/scripts/measure-startup.ps1` (the prototype's protocol: cold = `xcopy /J` copy after an 8 GiB memory hog, warm = second of two launches), release build, N=20 each, 0 failed runs. Cold: tray median 31.8 ms, p90 37.8 ms; first frame median 109.1 ms, p90 132.4 ms. Warm: tray p90 23.7 ms; first frame p90 89.5 ms. Of the cold medians, about 17 ms pass before `main` (loading the exe), 14 ms creating the tray icon, 12 ms opening the database and starting the timer, and 59 ms from the event loop start to the presented first frame (winit window, first software render).
- [ ] Operator review: look and feel, especially software-rendered text without ClearType. PENDING-HUMAN: screenshots at font scale 1.3 in `C:\Users\blevi\tt-build\pr10-shots\` (Windows) and `C:\Users\blevi\tt-build\pr10-shots\linux\` (WSLg): timer window idle, running, with suggestions, paused; interruption dialog; restore question; error message; each in English and German, light and dark; and the three tray icons.

### PR 11: History window

- [ ] Depends on: PR 6, PR 10.
- [ ] Files: `crates/tt-app/src/history/**`, `crates/tt-app/ui/history.slint`.
- [ ] Change: calendar with day colors, day table, summary, edit and delete, manual entry, right-click day status with undo, regulation warnings.
- [ ] Result: every action the Python history window offers.
- [ ] Unit: view-model tests driven by the `regulations` and `history` fixtures.
- [ ] Live: on a copy of the real DB, open March 2026, compare each day with the Python window (screenshots in the PR); add a manual entry, cycle a day to vacation and undo.
- [ ] Perf: open window and render a month < 50 ms on the real DB copy.
- [ ] Operator review.

### PR 12: Report, settings, task and accounting windows

- [x] Depends on: PR 7, PR 8, PR 10. Rebased on `rewrite/rust` at e82325f (after PR 13).
- [x] Files: `crates/tt-app/src/{reports,settings,tasks,accounting,backup}.rs` with tests in `src/<name>/tests.rs`, `src/forms.rs` (the windows, the shared question, `apply_lang!`, native file dialogs), `ui/{reports,settings,tasks,accounting,widgets}.slint`. Small edits to `shell.rs`, `commands.rs`, `lib.rs`, `dev.rs`, `ui/app.slint`, `examples/shots.rs`; new texts in `tests/golden/expected-rust/i18n/{en,de}.json`. Also `crates/tt-os/src/autostart.rs`: a one-line fix, since `cargo.exe test` failed on `rewrite/rust`.
- [x] Change: report wizard with file save dialog (`rfd`) and the configured state (7). Settings dialog for the single preferences file. Task and accounting management including archive and restore. Backup settings and the scheduled backup timer. Evidence: the report window writes the matrix, detailed and Excel reports, with marked time-off days and excluded tasks, and remembers them in `report_settings.yaml`. Both CSVs from the window start with a BOM. The settings dialog shows every field the app reads: `unlock_default`, the threshold, the hours, the ArbZG switches with `max_daily_hours` in the label, backup, and autostart through `tt_os::Autostart`. Language, theme and font scale apply live, and Cancel undoes them. Restore asks, stops the timer, and names the safety copy. The backup check runs every 30 minutes and at start, with tray messages. Rows under "Report, settings, task and accounting windows" in `tests/golden/DEVIATIONS.md`.
- [ ] Result: feature parity with the Python UI. PENDING-HUMAN: every Python window function has a counterpart (DEVIATIONS lists where it differs), but a person needs to use the windows once. The native save and folder dialogs (`rfd`) never ran under a script; the live run passed the file name through the dev hook.
- [x] Unit: view-model tests. 29 new tests in `crates/tt-app`: `reports` 10 (BY and NW on 6 January 2027 through `write_report`, BOM, time-off kinds, excluded names, calendar layout, settings file round trip including Python's `history: {}`), `settings` 8 (every field round trip, hours parsing, frequencies, labels), `tasks` 4, `accounting` 3, `backup` 3, `forms` 1 (every text key the windows use exists in en and de). WSL `cargo test --workspace`: 259 passed, 0 failed; Windows `cargo.exe test --workspace`: 254 passed, 0 failed.
- [x] Live: change state to NW in settings, generate a January matrix report, confirm 6 January (Heilige Drei Könige, a holiday in BY but not NW) is a working day. Windows, dev-hooks build, `--data-dir` holding a seed copy, driven through the windows' code paths. BY: 6 January target 0.0, Day Info `Holiday: Epiphany`. Then `settings state NW` (saved `"german_state": "NW"`): target 7.5, Day Info empty. The October Excel parsed with `tt_golden::xlsx::xlsx_to_data`: 3 sheets, Total Work 46.23. The detailed CSV: 24 rows summing to its Total, 49.23 (plus 3.0 Pause). A task was created, archived (`archived_utc` set) and restored (cleared). A backup was taken and a task added after it. With the timer running, restore asked first, then stopped the timer and restored 4 profiles, 11 tasks and 113 entries; the later task was gone and the safety copy named. The startup backup check wrote a file and set `last_backup_date`. Autostart on: the `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `TimeTracker` appeared; off: it was gone, and it stays removed.
- [x] Perf: n/a.
- [ ] Operator review. PENDING-HUMAN: screenshots at font scale 1.3 in `C:\Users\blevi\tt-build\pr12-shots\` (Windows) and `C:\Users\blevi\tt-build\pr12-shots\linux\` (WSLg): report window with marked days and an excluded task, the three settings tabs, Backup Now message, restore and archive questions, task and accounting windows, each in English and German, light and dark.

### PR 13: Packaging and release builds

- [x] Depends on: PR 10. Built on `rewrite/rust` at 9f7b74f.
- [x] Files: `.github/workflows/release.yml`, `packaging/**` (scripts per OS, `windows/main.wxs`, Linux desktop entry, macOS `Info.plist`, icons copied from `app/assets` to `packaging/icons` so packaging survives PR 15), `crates/tt-app/Cargo.toml` (`[package.metadata.wix]`, `[package.metadata.deb]`, `winresource`), `crates/tt-app/build.rs` (exe icon and version info next to the manifest), `crates/tt-app/scripts/measure-startup.ps1` (`-Exe`), packaging section in `crates/tt-app/README.md`.
- [x] Change: Windows zip + MSI (`cargo-wix`), Linux AppImage + `.deb`, macOS `.app` in a `.dmg`. Icons from `app/assets`. Signing is out of scope until the operator decides (see open decisions). The MSI is per-user (WiX 3.14 binaries zip, no admin to build or install): `%LOCALAPPDATA%\Programs\TimeTracker`, Start menu shortcut, Settings > Apps entry with icon, no wizard, never starts the app. The exe carries the app icon and version info (Time Tracker 0.1.0). The macOS bundle is universal, `LSUIElement` (menu bar only), ad hoc signed, macOS 12+. Signing steps for both OSes are written in `release.yml` but run only when the repository variable `SIGN_RELEASES` is `true`; secret names are listed at the top of the workflow.
- [ ] Result: installable artifacts from one tagged CI run. PENDING-HUMAN: `release.yml` is written, not run (no push; open decision 3). `actionlint` passes. Locally the same scripts built the MSI (5.5 MB), zip (6.5 MB), `.deb` (7.3 MB) and AppImage (10.2 MB); the macOS job needs a Mac runner.
- [x] Unit: n/a.
- [ ] Live: install each artifact on a clean machine or VM, start it, see the tray icon. Unavailable OSes are listed as unproven in the PR. Windows done: `packaging\windows\test-install.ps1` (not elevated) installed the MSI with `msiexec /qn`, found the exe, version info, shortcut to the installed exe and the Apps entry with its icon, ran the installed exe with `--measure --data-dir <scratch>` (MEASURE line with `tray_ms`, no tray error) and for 3 s normally, uninstalled, and found the install folder, shortcut, Apps entry and `HKCU\Software\TimeTracker` gone: 18 checks pass. The zip, unpacked, prints a MEASURE line with `--data-dir`. Linux: `dpkg-deb -c` lists the binary, desktop entry and 9 hicolor icons; `Depends` adds the display libraries winit opens at run time; the extracted AppImage holds the same binary and a valid desktop entry; under WSLg the AppImage rendered its first frame (`paint_ms` 74.5) and, as known, found no StatusNotifierItem host. PENDING-HUMAN: `.deb` install (needs sudo), tray on a real Linux desktop, and everything on macOS (only `cargo check -p tt-app` for `aarch64-apple-darwin` and `x86_64-apple-darwin` ran). The Windows run was on the dev machine, not a clean VM.
- [x] Perf: installed-build cold start on Windows, same budget as PR 10. `crates/tt-app/scripts/measure-startup.ps1 -Exe %LOCALAPPDATA%\Programs\TimeTracker\tt-app.exe` (PR 10 protocol, cold copies next to the installed exe), release build installed by the MSI, N=20 per mode, 0 failed runs. After the rebase, CPU load 3% at start: cold tray p90 56.8 ms (median 43.6), first frame p90 141.7 ms (median 109.7); warm tray p90 23.8 ms, first frame p90 103.3 ms. An earlier quiet run (5%): cold tray p90 40.0 ms, first frame p90 128.0 ms, the same as PR 10's build-folder exe (37.8, 132.4), so the install location changes nothing measurable. A run while parallel PRs compiled (40% load) missed the frame budget (cold p90 203.1 ms); it is left out, and the pre-main exe load (cold `main_ms` median 37.5 vs 26.9 and 17.1 quiet) shows where the load went. Cold spread comes from loading the exe before `main` (cold vs warm median 26.9 vs 10.4 ms) and the first software render (about 46 ms from window to frame).

### PR 14: Cutover

- [ ] Depends on: PR 11, PR 12, PR 13.
- [ ] Files: `crates/tt-app/src/first_run.rs`, `README.md`, `docs/`.
- [ ] Change: first start finds the Python data folder, makes a backup, migrates, and asks the user to confirm task kinds for substring matches (19). Docs switch to the Rust app.
- [ ] Result: the operator uses the Rust app on their real data for one week with the Python app untouched as fallback.
- [ ] Unit: first-run on `seed.sqlite` and `legacy_v1.sqlite`.
- [ ] Live: one week of daily use; end-of-week matrix and Excel reports match a Python report on the pre-migration copy, except listed deviations.
- [ ] Perf: n/a beyond PR 10.
- [ ] Operator review.

### PR 15: Delete the Python app

- [ ] Depends on: PR 14 accepted.
- [ ] Files: delete `app/`, `main.py`, `build.py`, `pyproject.toml`, `uv.lock`, `.python-version`, `scripts/*.py`, `tests/*.py`, `tests/golden/generate.py`. Keep `tests/golden/inputs`, `expected`, `expected-rust`.
- [ ] Change: the golden data stays as frozen fixtures for the Rust harness; the README says they can no longer be regenerated.
- [ ] Result: one language in the repo.
- [ ] Unit: `cargo test` green.
- [ ] Live: CI release build from the cleaned tree installs and starts on Windows.
- [ ] Perf: n/a.
- [ ] Operator review.

## Open decisions for the operator

1. ~~The *decide* rows in the quirk table: 1, 2, 10, 11, 13.~~ Decided 2026-12-13: all fix, as proposed.
2. Code signing: Windows (SmartScreen warns on unsigned exes) and macOS (Gatekeeper blocks unsigned apps). Both need paid certificates.
3. Whether CI may run on GitHub Actions. That needs a push to `github.com/bleviet/time-tracker`.
4. Minimum OS versions. Proposal: Windows 10 1809+, macOS 12+, Linux with a StatusNotifierItem tray (GNOME needs the AppIndicator extension).

## Unproven so far

- Real Win+L lock detection in Rust. The manual test from the prototype is still pending.
- Anything on macOS: lock monitor, tray timing, packaging. Only `cargo check` ran.
- Linux tray on a real desktop session. WSL has no tray host and no lock events.
- Software-rendered text quality on high-DPI Windows displays.
