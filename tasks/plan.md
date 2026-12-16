# Implementation plan: set a day's status without right-click cycling

Source: user request, 2026-12-16. No spec file. Status: waiting for review.

## Overview

In the history window, vacation and sickness can only be set by right-clicking a calendar day,
which steps it through work, vacation, sickness and back. The only explanation is a small hint:
"(Right-click a date to cycle, Ctrl+Z to undo)". The plan replaces this with a visible choice
for the selected day. The rule for every decision is "don't make me think": each action is
visible, says what it does, and takes one click.

## What is wrong today

1. "Cycle" does not say what changes or what comes next. The German hint, "Rechtsklick zum
   Wechseln", does not say what is switched either.
2. Right-click is the only way. The keyboard and screen readers cannot set a status
   (`DayCell` in `crates/tt-app/ui/history.slint`).
3. Sickness takes two steps. The first one writes a vacation entry, and asks to replace the
   work on the day if there is any.
4. The right-click changes the clicked day, but the panel on the right keeps showing the
   selected day.
5. Weekends and holidays look clickable and answer with an error message.
6. Clearing a status also deletes work entries on that day, while the question only says
   "Clear Sickness status on ...?" (`cycle_day_status` deletes everything in `within`).

## The design

Click a day, as today. Under its date on the right:

    Thursday, March 12, 2026
    [ Work day ] [ Vacation ] [ Sickness ]

- The current status is highlighted in its calendar color. One click sets another.
- On a weekend or holiday the buttons are disabled and a line says why.
- Right-click selects the day and opens a menu with the same choices: a shortcut, no longer
  the only way. The entry table already has such a menu.
- The hint is removed. Nothing is left to explain.

## Decisions

- **Set, not cycle.** `set_day_status(date, status, ...)` replaces `cycle_day_status` in
  `tt_core::history`. Choosing the current status does nothing.
- **Undo and questions stay.** Replacing work entries still asks first. Ctrl+Z still works.
- **Fixtures stay.** `history/day_status.json` keeps its `cycle` steps. The test code works out
  the next status and calls `set_day_status`, so the stored rows prove nothing else changed.
- **Clearing keeps work entries.** "Work day" deletes only absence entries (problem 6).

Rejected: a clearer hint (still hidden, still several steps), left-click cycling (a click
selects the day, and browsing would change data), and a popup on every click (slows browsing).

## Dependencies

    Task 1 set_day_status (tt-core)
      +-- Task 2 status buttons
      |     +-- Task 3 right-click menu, cycle and hint removed
      |     +-- Task 4 "Time off" as a choice (question 1)
      Task 5 Edit, Delete and Undo buttons (question 2, independent)
      Task 6 report calendar (question 3, independent)

Tasks and acceptance criteria: `tasks/todo.md`.

## Risks

| Risk | Impact | Mitigation |
|---|---|---|
| A status change deletes tracked time | High | Keep the question before work is replaced; test a day with work and sickness; keep undo |
| The new row makes the window too tall or wide on a laptop | Medium | Check at 100, 110, 150 and 200 % in German, the longer language |
| Users who know right-click lose their habit | Low | Right-click still works, as a menu |
| The tutorial video shows the old cycling | Low | Update `docs/tutorial/script.md`; the video needs a new recording by hand |

## Open questions

1. Should "Time off" be a fourth choice? The legend shows it, but the history window cannot
   set it. Recommended: yes (Task 4).
2. Edit and Delete for entries are also only in a right-click menu (double-click edits), and
   undo is only Ctrl+Z. Add buttons? Recommended: yes (Task 5).
3. The report window's calendar cycles on left click: vacation, sickness, time off, nothing.
   Make its legend a picker: choose "Vacation", then click days? Recommended: yes, but after
   Tasks 1 to 3 have been in use (Task 6).
