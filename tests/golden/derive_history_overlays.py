"""Write the overlay files of PR 6 under expected-rust/regulations/ and expected-rust/history/.

The values follow DEVIATIONS.md ("Counting time per day", "History window", and quirks 1, 8,
10, 11, 19, 21, 25). This script computes them from the seed database, the preferences file,
and the Python fixtures with Python's own sqlite3 and zoneinfo, independent of the Rust code
they check.

    python3 tests/golden/derive_history_overlays.py           # write the files
    python3 tests/golden/derive_history_overlays.py --check   # exit 1 if a file differs
"""

import json
import sqlite3
import sys
from datetime import date, datetime, time, timedelta, timezone
from pathlib import Path
from zoneinfo import ZoneInfo

GOLDEN = Path(__file__).resolve().parent
sys.path.insert(0, str(GOLDEN))
from derive_store_overlays import interruption, kind, utc  # noqa: E402

BERLIN = ZoneInfo("Europe/Berlin")
MICRO = timedelta(microseconds=1)
TIME_OFF = {"vacation", "sickness", "time_off"}


def read_json(rel):
    return json.loads((GOLDEN / rel).read_text(encoding="utf-8"))


def local(naive_text):
    """A stored Python wall-clock time as an aware UTC instant, read with fold=0."""
    return datetime.fromisoformat(naive_text).replace(tzinfo=BERLIN, fold=0).astimezone(timezone.utc)


def midnight(day):
    return datetime.combine(day, time()).replace(tzinfo=BERLIN).astimezone(timezone.utc)


def hh_mm(seconds):
    """Minutes rounded half to even, as Python's round() in the history window."""
    minutes = round(seconds / 60)
    return f"{minutes // 60:02d}:{minutes % 60:02d}"


def seed(path=GOLDEN / "inputs/seed.sqlite"):
    """Tasks by id and entries of a database the Python app wrote."""
    con = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    con.row_factory = sqlite3.Row
    try:
        tasks = {t["id"]: dict(t) for t in con.execute("SELECT * FROM tasks")}
        entries = [dict(e) for e in con.execute("SELECT * FROM time_entries ORDER BY id")]
    finally:
        con.close()
    return tasks, entries


# --- regulations/ ---------------------------------------------------------------------------


def pieces(day, entries, now):
    """Each entry's part on `day`: (start, end, running, seconds, entry), by start then id.

    The part's seconds are its share of the recorded duration: the recorded seconds spread
    over the entry's real time, floor(recorded × elapsed / span) at each end of the part.
    A running entry counts up to now.
    """
    day_start, day_end = midnight(day), midnight(day + timedelta(days=1))
    out = []
    for e in entries:
        start = local(e["start_time"])
        running = e["end_time"] is None
        end = max(now if running else local(e["end_time"]), start)
        recorded = int((end - start).total_seconds()) if running else max(e["duration_seconds"], 0)
        span = (end - start) // MICRO
        part_start, part_end = max(start, day_start), min(end, day_end)
        touches = part_start < part_end or (span == 0 and day_start <= start < day_end)
        if not touches:
            continue

        def share(t):
            return recorded if span == 0 else recorded * ((t - start) // MICRO) // span

        seconds = share(part_end) - (0 if part_start == start else share(part_start))
        out.append((part_start, part_end, running and part_end == end, seconds, e))
    return sorted(out, key=lambda p: (p[0], p[4]["id"]))


def rest_before(day, entries, kind_of, now):
    """ArbZG §5: seconds from the end of the previous work to the first work that starts on
    `day`. Whole work entries merged where they touch, so night work across midnight is one
    run that started the day before."""
    runs = []
    for e in sorted(entries, key=lambda e: e["start_time"]):
        if kind_of[e["task_id"]] != "work":
            continue
        start = local(e["start_time"])
        end = max(now if e["end_time"] is None else local(e["end_time"]), start)
        if runs and start <= runs[-1][1]:
            runs[-1][1] = max(runs[-1][1], end)
        else:
            runs.append([start, end])
    day_start, day_end = midnight(day), midnight(day + timedelta(days=1))
    first = next((i for i, run in enumerate(runs) if day_start <= run[0] < day_end), None)
    if not first:  # no work starts on the day, or nothing earlier is known
        return None
    return int((runs[first][0] - runs[first - 1][1]).total_seconds())


def day_view(day, tasks, entries, prefs, holidays, now):
    parts = pieces(day, entries, now)
    kind_of = {tid: kind(t["name"]) for tid, t in tasks.items()}  # quirk 19: by kind

    rows, summary = [], {}
    for start, end, running, seconds, e in parts:
        name = tasks[e["task_id"]]["name"]
        clock = lambda t: t.astimezone(BERLIN).strftime("%H:%M")  # noqa: E731
        rows.append([name, clock(start), "Active" if running else clock(end), hh_mm(seconds), e["notes"] or ""])
        summary.setdefault(e["task_id"], [name, 0])[1] += seconds
    ordered = sorted(summary.values(), key=lambda s: s[1], reverse=True)

    work = sum(p[3] for p in parts if kind_of[p[4]["task_id"]] == "work")
    time_off = sum(p[3] for p in parts if kind_of[p[4]["task_id"]] in TIME_OFF)
    weekend = prefs["respect_weekends"] and day.weekday() >= 5
    working_day = not weekend and not (prefs["respect_holidays"] and day.isoformat() in holidays)
    target = round(prefs["work_hours_per_day"] * 3600) if working_day else 0
    overtime = work + min(time_off, target) - target
    limit = round(prefs["max_daily_hours"] * 3600)

    def h(seconds):
        return f"{seconds / 3600:.1f}"

    violations = []
    limit_exceeded = prefs["enable_german_compliance"] and work > limit
    if limit_exceeded:
        violations.append(f"⚠️ Exceeded {h(limit)}h limit: {h(work)}h worked")
    if prefs["check_breaks"]:
        # ArbZG §4. Work intervals on the day merged where they touch; the gaps between them
        # are breaks (pauses, empty time), counted when 15 minutes or longer.
        blocks = []
        for start, end, _, _, e in parts:
            if kind_of[e["task_id"]] != "work":
                continue
            if blocks and start <= blocks[-1][1]:
                blocks[-1][1] = max(blocks[-1][1], end)
            else:
                blocks.append([start, end])
        gaps = [(b[0] - a[1]).total_seconds() for a, b in zip(blocks, blocks[1:])]
        breaks = int(sum(g for g in gaps if g >= 900))
        required = 2700 if work > 9 * 3600 else 1800 if work > 6 * 3600 else 0
        if breaks < required:
            violations.append(
                f"⚠️ Break too short: {breaks // 60} min after {h(work)}h of work ({required // 60} min required)")
        longest, run_start = 0, None
        for i, (start, end) in enumerate(blocks):
            run_start = run_start or start
            longest = max(longest, (end - run_start).total_seconds())
            if i + 1 == len(blocks) or (blocks[i + 1][0] - end).total_seconds() >= 900:
                run_start = None
        if longest > 6 * 3600:
            violations.append(f"⚠️ {h(int(longest))}h of work without a break (6h at most)")
    if prefs["check_rest_periods"]:
        rest = rest_before(day, entries, kind_of, now)
        if rest is not None and rest < 11 * 3600:
            violations.append(f"⚠️ Rest period too short: {h(rest)}h since the last work (11h required)")
    if overtime > 7200:
        violations.append(f"📊 {h(overtime)}h over daily target ({h(target)}h)")

    statuses = {kind_of[p[4]["task_id"]] for p in parts}
    status = next((s for s in ("sickness", "vacation", "time_off") if s in statuses), None)
    status = status or ("holiday" if day.isoformat() in holidays else "work")
    return {
        "weekday": day.strftime("%a"),
        "status": status,
        "holiday": holidays.get(day.isoformat()),
        "entries": rows,
        "summary": [[name, hh_mm(seconds)] for name, seconds in ordered],
        "total": hh_mm(work + time_off),
        "overtime": f"+{overtime // 3600:02d}:{overtime % 3600 // 60:02d}" if overtime > 0 else None,
        "limit_exceeded": limit_exceeded,
        "violations": violations,
        "calendar_violations": violations,
    }


def regulations_overlays():
    tasks, entries = seed()
    prefs = read_json("inputs/user_prefs.json")
    holidays = {h["date"]: h["name_en"]
                for h in read_json(f"expected/calendar/{prefs['german_state']}.json")["holidays"]}
    now = local(read_json("inputs/scenario.json")["now"])
    out = {}
    for path in sorted((GOLDEN / "expected/regulations").glob("daily_*.json")):
        year, month = (int(x) for x in path.stem.removeprefix("daily_").split("-"))
        day, days = date(year, month, 1), {}
        while day.month == month:
            days[day.isoformat()] = day_view(day, tasks, entries, prefs, holidays, now)
            day += timedelta(days=1)
        out[f"regulations/{path.name}"] = days
    return out


# --- history/ -------------------------------------------------------------------------------


def v2_task(t):
    return {"id": t["id"], "name": t["name"], "description": t["description"], "kind": kind(t["name"]),
            "accounting_id": t["accounting_id"], "created_utc": utc(t["created_at"]),
            "archived_utc": None if t["is_active"] else utc(t["archived_at"] or t["created_at"])}


def v2_entry(e):
    return {"id": e["id"], "task_id": e["task_id"], "start_utc": utc(e["start_time"]),
            "end_utc": utc(e["end_time"]), "duration_seconds": e["duration_seconds"],
            "interruption": interruption(e["was_interrupted"], e["interruption_handled"]),
            "notes": e["notes"], "created_utc": utc(e["created_at"]), "heartbeat_utc": None}


def manual_entry_overlay():
    tasks, _ = seed()
    out = []
    for result in read_json("expected/history/manual_entry.json"):
        case = result["case"]
        row = {
            "case": case,
            "messages": result["messages"],
            "tasks_added": [v2_task(t) for t in result["tasks_added"]],
            "tasks_removed": [v2_task(t) for t in result["tasks_removed"]],
            "time_entries_added": [v2_entry(e) for e in result["time_entries_added"]],
            "time_entries_removed": [v2_entry(e) for e in result["time_entries_removed"]],
        }
        archived = next((t for t in tasks.values() if not t["is_active"]
                         and t["name"].casefold() == case["task"].strip().casefold()), None)
        if archived:
            # Quirk 21: the main window's question, then the archived task comes back
            # (its row changes) and the entry books to it. No second task.
            row["messages"] = [{**result["messages"][0], "title": "Restore Task",
                                "text": f"Task '{archived['name']}' is currently archived. Do you want to restore it?"}]
            row["tasks_removed"] = [v2_task(archived)]
            row["tasks_added"] = [{**v2_task(archived), "archived_utc": None}]
            row["time_entries_added"] = [{**e, "task_id": archived["id"]} for e in row["time_entries_added"]]
        out.append(row)
    return out


def day_status_overlay(prefs):
    """Replays the Python steps with the Rust rules: entries last work_hours_per_day from the
    preferences file from 09:00 (quirk 8), ids are never reused (quirk 25), and undo puts the
    deleted rows back as they were."""
    seconds = round(prefs["work_hours_per_day"] * 3600)
    next_id = max(e["id"] for e in seed()[1]) + 1
    now = utc(read_json("inputs/scenario.json")["now"])
    live = {}  # day -> the generated row now in the database
    undo_stack = []
    out = []
    for result in read_json("expected/history/day_status.json"):
        step = result["step"]
        added, removed = [], []
        day = step.get("date")
        for e in result["time_entries_removed"]:
            generated = e["notes"] and e["notes"].startswith("Auto-generated")
            removed.append(live.pop(e["start_time"][:10]) if generated else v2_entry(e))
        for e in result["time_entries_added"]:
            day = e["start_time"][:10]
            if step["action"] == "undo":
                row = undo_stack.pop()
                assert row == [] or len(row) == 1
                added.extend(row)
            else:
                start = local(f"{day}T09:00:00")
                row = {"id": next_id, "task_id": e["task_id"],
                       "start_utc": start.strftime("%Y-%m-%dT%H:%M:%S.%fZ"),
                       "end_utc": (start + timedelta(seconds=seconds)).strftime("%Y-%m-%dT%H:%M:%S.%fZ"),
                       "duration_seconds": seconds, "interruption": "none", "notes": e["notes"],
                       "created_utc": now, "heartbeat_utc": None}
                next_id += 1
                added.append(row)
            live[day] = added[-1]
        if step["action"] == "cycle" and (added or removed):
            undo_stack.append(removed)
        out.append({"step": step, "messages": result["messages"], "status_after": result["status_after"],
                    "tasks_added": [], "tasks_removed": [],
                    "time_entries_added": added, "time_entries_removed": removed})
        assert not result["tasks_added"] and not result["tasks_removed"]
    return out


def history_overlays():
    prefs = read_json("inputs/user_prefs.json")
    return {
        "history/manual_entry.json": manual_entry_overlay(),
        "history/day_status.json": day_status_overlay(prefs),
    }


def text(data):
    return json.dumps(data, indent=1, sort_keys=True, ensure_ascii=False) + "\n"


def main():
    check = "--check" in sys.argv[1:]
    differ = []
    for rel, data in {**regulations_overlays(), **history_overlays()}.items():
        path = GOLDEN / "expected-rust" / rel
        if check:
            if not path.is_file() or path.read_text(encoding="utf-8") != text(data):
                differ.append(rel)
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            with open(path, "w", encoding="utf-8", newline="") as f:
                f.write(text(data))
    for rel in differ:
        print(f"differs: expected-rust/{rel}")
    return 1 if differ else 0


if __name__ == "__main__":
    sys.exit(main())
