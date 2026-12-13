"""Write the overlay files of PR 5 under expected-rust/timer/.

Replays every scenario of inputs/timer_scenarios.json under the rules in DEVIATIONS.md
("Timer", and quirks 1, 10, 13, 14, 15, 16, 22) with Python's zoneinfo, independent of the
Rust code they check. A scenario whose replay equals the Python fixture gets no overlay, and
the script fails when it does not reproduce such a fixture exactly, which checks the replay.

    python3 tests/golden/derive_timer_overlays.py           # write the files
    python3 tests/golden/derive_timer_overlays.py --check   # exit 1 if a file differs
"""

import json
import sys
from collections import defaultdict
from datetime import date, datetime, time, timedelta, timezone
from pathlib import Path
from zoneinfo import ZoneInfo

GOLDEN = Path(__file__).resolve().parent
BERLIN = ZoneInfo("Europe/Berlin")
SECOND = timedelta(seconds=1)
MICRO = timedelta(microseconds=1)
HEARTBEAT = timedelta(seconds=10)
# The Rust defaults of the fields the timer reads (DEVIATIONS.md quirks 13 and 14).
DEFAULT_PREFS = {
    "auto_pause_on_lock": True,
    "ask_on_unlock": True,
    "auto_pause_threshold_minutes": 5,
    "unlock_default": "break",
    "work_hours_per_day": 8.0,
    "max_daily_hours": 10.0,
    "german_state": "BY",
    "respect_holidays": True,
    "respect_weekends": True,
}
DEFAULT_TASKS = [
    ("General Admin", "Administrative work"),
    ("Software Development", "Coding and development"),
    ("Meetings", "Meetings and calls"),
]


def local(text):
    """A naive Berlin wall-clock time as a UTC instant; a repeated time is its first one."""
    return datetime.fromisoformat(text).replace(tzinfo=BERLIN, fold=0).astimezone(timezone.utc)


def wall(t):
    """The fixtures' `at`: naive Berlin wall-clock ISO text."""
    return t.astimezone(BERLIN).replace(tzinfo=None).isoformat()


def stored(t):
    """A time as the Python app stores it."""
    return None if t is None else t.astimezone(BERLIN).strftime("%Y-%m-%d %H:%M:%S.%f")


def local_date(t):
    return t.astimezone(BERLIN).date()


def midnight(day):
    return datetime.combine(day, time()).replace(tzinfo=BERLIN).astimezone(timezone.utc)


def kind(name):
    """The task kind schema v2 gives a name (quirk 19); the scenarios hold work tasks only."""
    return {"vacation": "time_off", "sickness": "time_off", "pause": "pause"}.get(name.casefold(), "work")


def seconds(delta):
    return delta // SECOND


class Replay:
    def __init__(self, spec, scenario):
        self.prefs = {**DEFAULT_PREFS, **scenario.get("preferences", {})}
        calendar = json.loads((GOLDEN / f"expected/calendar/{self.prefs['german_state']}.json").read_text())
        self.holidays = {date.fromisoformat(h["date"]): h["name_en"] for h in calendar["holidays"]}
        self.clock = local(scenario["start"])
        self.tasks, self.entries = [], []
        self.state = ("idle",)
        self.observed, self.last_tick = [], None
        for task in scenario.get("tasks", spec["default_tasks"]):
            assert self.add_task(task["name"], task.get("description"))["id"] == task["id"]
        for e in scenario.get("time_entries", []):
            self.entries.append({
                "id": len(self.entries) + 1, "task": e["task_id"], "start": local(e["start_time"]),
                "end": local(e["end_time"]) if e.get("end_time") else None,
                "duration": e["duration_seconds"], "interrupted": e.get("was_interrupted", False),
                "handled": e.get("interruption_handled", False), "notes": e.get("notes"),
                "created": self.clock, "heartbeat": None,
            })
        for task in scenario.get("tasks", []):
            if task.get("archived_at"):
                self.task(task["id"])["archived"] = local(task["archived_at"])

    # --- rows and totals -------------------------------------------------------------------

    def add_task(self, name, description=None):
        # No row is ever deleted here, so the next id follows the highest one.
        task = {"id": len(self.tasks) + 1, "name": name, "description": description,
                "created": self.clock, "archived": None}
        self.tasks.append(task)
        return task

    def task(self, task_id):
        return next((t for t in self.tasks if t["id"] == task_id), None)

    def day(self, day, upto):
        """Seconds per task and per kind on the local `day`, open entries up to `upto`.

        DEVIATIONS.md "Counting time per day": recorded seconds spread in proportion to the
        real time on each day, floor(recorded × elapsed / span) at each end of the part.
        """
        lo, hi = midnight(day), midnight(day + timedelta(days=1))
        by_task, by_kind = defaultdict(int), defaultdict(int)
        for e in self.entries:
            start = e["start"]
            end = max(upto if e["end"] is None else e["end"], start)
            recorded = seconds(end - start) if e["end"] is None else max(e["duration"], 0)
            span = (end - start) // MICRO
            if span == 0:
                part = recorded if lo <= start < hi else 0
            elif max(start, lo) < min(end, hi):
                share = lambda t: recorded * ((t - start) // MICRO) // span  # noqa: E731
                part = share(min(end, hi)) - share(max(start, lo))
            else:
                continue
            by_task[e["task"]] += part
            by_kind[kind(self.task(e["task"])["name"])] += part
        return by_task, by_kind

    def working_day(self, day):
        weekend = self.prefs["respect_weekends"] and day.weekday() >= 5
        holiday = self.prefs["respect_holidays"] and day in self.holidays
        return not (weekend or holiday)

    # --- what the app shows ----------------------------------------------------------------

    def show(self, kind_, **fields):
        self.observed.append({"at": wall(self.clock), "kind": kind_, **fields})

    def tray(self, title, body):
        self.show("tray_message", title=title, body=body)

    # --- the timer -------------------------------------------------------------------------

    def startup(self):
        if all(t["archived"] for t in self.tasks):
            for name, description in DEFAULT_TASKS:
                self.add_task(name, description)
        today = local_date(self.clock)
        if not self.working_day(today):
            name = self.holidays.get(today)
            body = f"Today is {name}. Enjoy your day!" if name else "It's the weekend. Time to relax!"
            self.tray("Holiday Notice", body)
        left_open = [e for e in self.entries if e["end"] is None]
        for e in left_open:
            # Quirk 16: the last heartbeat, else the duration the Python app saved. No note.
            end = e["heartbeat"] or e["start"] + timedelta(seconds=max(e["duration"], 0))
            self.end(e, end)
        if left_open:
            self.tray("Session Recovery", f"Recovered {len(left_open)} unfinished task(s) from previous session.")
        self.state = ("idle",)

    def end(self, e, end):
        e["end"] = max(end, e["start"])
        e["duration"] = seconds(e["end"] - e["start"])
        e["heartbeat"] = None

    def beat(self, e):
        e["heartbeat"] = self.clock
        e["duration"] = seconds(self.clock - e["start"])

    def open(self, task_id):
        e = {"id": len(self.entries) + 1, "task": task_id, "start": self.clock, "end": None,
             "duration": 0, "interrupted": False, "handled": False, "notes": None,
             "created": self.clock, "heartbeat": self.clock}
        self.entries.append(e)
        self.show("task_started", task_id=task_id)
        self.state = ("running", e, self.clock, self.clock)

    def close(self, e, end):
        self.end(e, end)
        by_task, _ = self.day(local_date(self.clock), self.clock)
        self.show("task_stopped", task_id=e["task"], total_seconds=by_task[e["task"]])

    def start(self, task_id):
        if self.task(task_id) is None:
            return
        self.stop()
        self.open(task_id)

    def stop(self):
        if self.state[0] == "running":
            self.close(self.state[1], self.clock)
        elif self.state[0] == "paused":
            self.close(self.state[1], self.state[2])  # an unanswered lock is not work
        self.state = ("idle",)

    def check(self, frm, to):
        today = local_date(to)
        target = round(self.prefs["work_hours_per_day"] * 3600) if self.working_day(today) else 0
        limit = round(self.prefs["max_daily_hours"] * 3600)

        def balance(upto):
            _, k = self.day(today, upto)
            return k["work"] + min(k["time_off"], target) - target, k["work"]

        (over_before, work_before), (over_after, work_after) = balance(frm), balance(to)
        if over_before < 0 <= over_after:
            self.show("target_reached", hours=target / 3600)
            self.tray("Target Reached!",
                      f"Congratulations! You have reached your daily target of {target / 3600:.1f} hours.")
        if work_before < limit <= work_after:
            self.show("limit_reached", hours=limit / 3600)
            self.tray("Maximum Limit Reached!",
                      f"Warning: You have reached the maximum daily limit of {limit / 3600:.1f} hours."
                      "\nPlease stop working.")

    def tick(self):
        if self.state[0] != "running":
            return
        _, e, heartbeat, checked = self.state
        total = self.day(local_date(self.clock), self.clock)[0][e["task"]]
        h, rest = divmod(total, 3600)
        self.last_tick = f"{self.task(e['task'])['name']}: {h:02d}:{rest // 60:02d}:{rest % 60:02d}"
        self.check(checked, self.clock)
        if self.clock - heartbeat >= HEARTBEAT:
            self.beat(e)
            heartbeat = self.clock
        self.state = ("running", e, heartbeat, self.clock)

    def lock(self):
        if not self.prefs["auto_pause_on_lock"] or self.state[0] == "paused":
            return
        if self.state[0] == "running":
            _, e, _, checked = self.state
            self.check(checked, self.clock)
            self.beat(e)
            self.show("task_paused", task_id=e["task"])
            self.state = ("paused", e, self.clock)
        self.tray("Paused", "Tracking paused (screen locked)")

    def unlock(self, choice):
        """Returns True when the interruption dialog asks."""
        if self.state[0] != "paused":
            return False
        _, e, locked_at = self.state
        away = self.clock - locked_at
        if choice is None:
            if away < timedelta(minutes=self.prefs["auto_pause_threshold_minutes"]):
                self.resume(e, locked_at)  # quirk 13: a short lock is work
                return False
            if self.prefs["ask_on_unlock"]:
                self.show("interruption_dialog", elapsed_minutes=away / timedelta(minutes=1))
                return True
            choice = self.prefs["unlock_default"]  # quirk 13: no question
        if choice == "work":
            e["interrupted"] = e["handled"] = True
            self.tray("Time Added", f"Added {away / timedelta(minutes=1):.1f} minutes to task")
            self.resume(e, locked_at)
        else:
            self.close(e, locked_at)
            self.open(e["task"])
        return False

    def resume(self, e, locked_at):
        self.beat(e)
        self.show("task_resumed", task_id=e["task"])
        self.state = ("running", e, self.clock, locked_at)

    def start_by_name(self, name, restore):
        """Returns True when the restore question asks."""
        name = name.strip()
        found = sorted((t for t in self.tasks if t["name"].casefold() == name.casefold()),
                       key=lambda t: (t["archived"] is not None, t["id"]))
        if not name:
            return False
        if found and not found[0]["archived"]:
            self.start(found[0]["id"])
            return False
        if found:
            task = found[0]
            if restore is None:
                self.show("message_box", box="question", title="Restore Task",
                          text=f"Task '{task['name']}' is currently archived. Do you want to restore it?")
                return True
            if not restore:
                return False
            task["archived"] = None
        else:
            task = self.add_task(name)
        self.show("task_created", task_id=task["id"], name=task["name"])
        self.start(task["id"])
        return False

    # --- the scenario ------------------------------------------------------------------------

    def run(self, scenario):
        self.startup()
        log = [{"at": scenario["start"], "event": {"type": "app_start"}, "observed": self.observed}]
        for event in scenario["events"]:
            self.observed, self.last_tick, at = [], None, wall(self.clock)
            kind_ = event["type"]
            if kind_ == "start":
                self.start(event["task_id"])
            elif kind_ == "start_by_name":
                if self.start_by_name(event["name"], None):
                    self.start_by_name(event["name"], event.get("restore_answer", "yes") == "yes")
            elif kind_ == "stop":
                self.stop()
            elif kind_ == "advance":
                for _ in range(event["seconds"]):
                    self.clock += SECOND
                    self.tick()
            elif kind_ == "lock":
                self.lock()
            elif kind_ == "unlock":
                if self.unlock(None):
                    self.unlock({"track": "work", "ignore": "break"}[event["dialog_choice"]])
            elif kind_ == "restart":
                self.startup()
            else:
                raise ValueError(kind_)
            item = {"at": at, "event": event, "observed": self.observed}
            if self.last_tick is not None:
                item["last_tick"] = self.last_tick
            log.append(item)
        return {
            "name": scenario["name"],
            "description": scenario["description"],
            "log": log,
            "tasks": [{
                "accounting_id": None, "archived_at": stored(t["archived"]), "created_at": stored(t["created"]),
                "description": t["description"], "id": t["id"], "is_active": int(t["archived"] is None),
                "name": t["name"],
            } for t in self.tasks],
            "time_entries": [{
                "created_at": stored(e["created"]), "duration_seconds": e["duration"],
                "end_time": stored(e["end"]), "id": e["id"], "interruption_handled": int(e["handled"]),
                "notes": e["notes"], "start_time": stored(e["start"]), "task_id": e["task"],
                "was_interrupted": int(e["interrupted"]),
            } for e in self.entries],
        }


def dump(value):
    return json.dumps(value, indent=1, sort_keys=True, ensure_ascii=False) + "\n"


def main(check):
    spec = json.loads((GOLDEN / "inputs/timer_scenarios.json").read_text(encoding="utf-8"))
    problems = []
    for scenario in spec["scenarios"]:
        name = scenario["name"]
        result = Replay(spec, scenario).run(scenario)
        python = json.loads((GOLDEN / f"expected/timer/{name}.json").read_text(encoding="utf-8"))
        overlay = GOLDEN / f"expected-rust/timer/{name}.json"
        if result == python:
            if overlay.exists():
                problems.append(f"{overlay.relative_to(GOLDEN)} exists, but the replay equals the Python fixture")
            print(f"{name}: equals the Python fixture")
            continue
        print(f"{name}: overlay")
        text = dump(result)
        if check:
            if not overlay.exists() or overlay.read_text(encoding="utf-8") != text:
                problems.append(f"{overlay.relative_to(GOLDEN)} differs from the replay")
        else:
            overlay.parent.mkdir(parents=True, exist_ok=True)
            overlay.write_text(text, encoding="utf-8")
    for problem in problems:
        print(f"FAIL {problem}", file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main("--check" in sys.argv[1:]))
