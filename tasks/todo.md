# Tasks: set a day's status without right-click cycling

Plan: `tasks/plan.md`. All three open questions there were answered as recommended; Task 6
waits until Tasks 1 to 3 have been in use.

Every task also passes `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`
and `cargo test --workspace`.

## Phase 1: the visible choice

- [x] **Task 1: set a day to a given status in `tt_core::history`** (S, depends on: none)
  - Acceptance:
    - [x] `set_day_status` sets work, vacation or sickness directly from any status, with undo
    - [x] Choosing the current status changes nothing and asks nothing
    - [x] "Work" deletes only absence entries; work entries on the day stay
  - Verify: new tests first, in `crates/tt-core/src/history/tests.rs`: work to sickness, a day
    with work and sickness back to work, undo. `history/day_status.json` passes unchanged.
  - Files: `crates/tt-core/src/history/{commands,mod,tests}.rs`
  - `cycle_day_status` stays for now and calls `set_day_status`.

- [x] **Task 2: status buttons under the date** (M, depends on: 1)
  - Acceptance:
    - [x] One click sets the selected day; the calendar color and the highlight follow
    - [x] On weekends and holidays the buttons are disabled and the reason is shown
    - [x] Tab and Space reach and press the buttons; a screen reader gets name and state
  - Verify: run the dev-hooks build with real clicks on seed data, in English and German, at
    100, 110, 150 and 200 %. Compare the database rows after each click.
  - Files: `crates/tt-app/ui/history.slint`, `crates/tt-app/src/history.rs`,
    `crates/tt-app/src/history/{window,tests}.rs`, the two i18n files

### Checkpoint 1
- [x] Vacation and sickness can be set without right-click
- [x] You try it and confirm the wording and position before the old way goes

- [x] **Task 3: right-click opens a menu; cycle and hint are removed** (M, depends on: 2)
  - Acceptance:
    - [x] Right-click selects the day and offers the same choices as the buttons
    - [x] No cycle code is left and the hint no longer mentions right-click; the fixtures are
      unchanged. The line keeps "Ctrl+Z undoes the last change" until Task 5 adds the button
    - [x] `README.md`, `tests/golden/DEVIATIONS.md` and `docs/tutorial/script.md` describe it
  - Verify: real right-clicks in the app; `grep -rn "cycle_day_status\|legend_hint" crates` is empty
  - Do it in two commits, the menu first, then the removal, to keep each under five files.

### Checkpoint 2
- [x] Whole flow on a Windows build at 110 %: set, replace work, clear, undo
- [x] Review before the optional tasks

## Phase 2: the same rule elsewhere (needs your answers)

- [x] **Task 4: "Time off" as a fourth choice** (S, depends on: 2, question 1)
  - Acceptance: [x] it writes an entry on a time-off task; [x] the day gets the time-off color; [x] undo works
  - Verify: a core test, then a click in the app and the report's Time Off row

- [x] **Task 5: Edit, Delete and Undo buttons by the entry table** (S, depends on: none, question 2)
  - Acceptance: [x] Edit and Delete act on the selected row and are disabled without one;
    [x] Undo is disabled when there is nothing to undo, and `history.undo_hint` goes; [x] menu, double-click and Ctrl+Z still work
  - Verify: real clicks on seed data

- [x] **Task 6: pick a kind, then click days in the report calendar** (M, depends on: none, question 3)
  - Acceptance: [x] the legend entries are selectable, vacation first; [x] a click marks a day
    with the chosen kind, a second click clears it; [x] saved marks still load
  - Verify: form tests in `crates/tt-app/src/reports/tests.rs`, then real clicks

### Checkpoint 3
- [x] All accepted tasks done, docs updated, ready to commit

## Found on the way

- [x] The timer window's right-click menu never opened, as its TouchArea grabbed the click. On
      Windows it now shows the tray menu. Elsewhere use the tray icon: Slint would draw the menu
      inside the window, which is too low for one.
- [x] Choices in Slint's native menus did nothing on Windows, as the tray icon holds the one menu
      handler of the process. Slint now draws its menus itself.
- [x] The arrow keys and Ctrl+Z stopped working after a click on an empty spot of the history
      window, as the outer AppKeys took the focus.
