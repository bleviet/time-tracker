"""Write the overlay files of PR 4 under expected-rust/db/ and expected-rust/settings/.

The values follow the decisions in DEVIATIONS.md ("Schema v2" and quirks 8, 9, 14, 19, 23,
25). This script computes them with Python's own sqlite3 and zoneinfo, independent of the
Rust code they check.

    python3 tests/golden/derive_store_overlays.py           # write the files
    python3 tests/golden/derive_store_overlays.py --check   # exit 1 if a file differs
"""

import json
import sqlite3
import sys
from datetime import datetime, timezone
from pathlib import Path
from zoneinfo import ZoneInfo

GOLDEN = Path(__file__).resolve().parent
BERLIN = ZoneInfo("Europe/Berlin")

# The Rust schema, statement by statement, as sqlite_master keeps it.
V2_SCHEMA = [
    ("index", "time_entries_by_start", "CREATE INDEX time_entries_by_start ON time_entries (start_utc)"),
    ("table", "accounting",
     "CREATE TABLE accounting (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, "
     "attributes TEXT NOT NULL, is_active INTEGER NOT NULL CHECK (is_active IN (0, 1)), "
     "created_utc TEXT NOT NULL)"),
    # SQLite creates this table for AUTOINCREMENT (quirk 25).
    ("table", "sqlite_sequence", "CREATE TABLE sqlite_sequence(name,seq)"),
    ("table", "tasks",
     "CREATE TABLE tasks (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, "
     "description TEXT, kind TEXT NOT NULL CHECK (kind IN ('work', 'vacation', 'sickness', "
     "'pause', 'time_off')), accounting_id INTEGER REFERENCES accounting (id), "
     "created_utc TEXT NOT NULL, archived_utc TEXT)"),
    ("table", "time_entries",
     "CREATE TABLE time_entries (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id INTEGER NOT NULL "
     "REFERENCES tasks (id), start_utc TEXT NOT NULL, end_utc TEXT, duration_seconds INTEGER "
     "NOT NULL, interruption TEXT NOT NULL CHECK (interruption IN ('none', 'pending', "
     "'handled')), notes TEXT, created_utc TEXT NOT NULL, heartbeat_utc TEXT)"),
]


def utc(text):
    """A naive Berlin wall-clock time read with fold=0 (PEP 495), as fixed-width UTC text."""
    if text is None:
        return None
    local = datetime.fromisoformat(text).replace(tzinfo=BERLIN, fold=0)
    return local.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%fZ")


def kind(name):
    """The exact names the Python history window knew, in any case (quirk 19)."""
    return {"vacation": "vacation", "sickness": "sickness", "pause": "pause"}.get(name.casefold(), "work")


def interruption(was_interrupted, handled):
    if not was_interrupted:
        return "none"
    return "handled" if handled else "pending"


def rows(con, sql):
    con.row_factory = sqlite3.Row
    return [dict(row) for row in con.execute(sql)]


def migrated_tables(db_path):
    con = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        has_accounting = con.execute(
            "SELECT count(*) FROM sqlite_master WHERE name = 'accounting'").fetchone()[0]
        accounting = rows(con, "SELECT * FROM accounting ORDER BY id") if has_accounting else []
        tasks = rows(con, "SELECT * FROM tasks ORDER BY id")
        entries = rows(con, "SELECT * FROM time_entries ORDER BY id")
    finally:
        con.close()
    profiles = {a["id"] for a in accounting}
    return {
        "accounting": [
            {"id": a["id"], "name": a["name"], "attributes": a["attributes"],
             "is_active": a["is_active"], "created_utc": utc(a["created_at"])}
            for a in accounting],
        "tasks": [
            {"id": t["id"], "name": t["name"], "description": t["description"], "kind": kind(t["name"]),
             "accounting_id": t.get("accounting_id") if t.get("accounting_id") in profiles else None,
             "created_utc": utc(t["created_at"]),
             "archived_utc": None if t["is_active"] else utc(t["archived_at"] or t["created_at"])}
            for t in tasks],
        "time_entries": [
            {"id": e["id"], "task_id": e["task_id"], "start_utc": utc(e["start_time"]),
             "end_utc": utc(e["end_time"]), "duration_seconds": e["duration_seconds"],
             "interruption": interruption(e["was_interrupted"], e["interruption_handled"]),
             "notes": e["notes"], "created_utc": utc(e["created_at"]), "heartbeat_utc": None}
            for e in entries],
    }


def db_overlays():
    schema = [{"type": t, "name": n, "sql": s} for t, n, s in V2_SCHEMA]
    legacy = migrated_tables(GOLDEN / "inputs/legacy_v1.sqlite")
    return {
        "db/schema.json": {"seed_sqlite": schema, "legacy_v1_after_init_db": schema},
        "db/legacy_v1_after_init_db.json": {
            "tables": legacy,
            "tasks_via_repository": [
                {"id": t["id"], "name": t["name"], "is_active": t["archived_utc"] is None,
                 "accounting_id": t["accounting_id"], "archived_at": t["archived_utc"],
                 "created_at": t["created_utc"], "kind": t["kind"]}
                for t in legacy["tasks"]],
        },
        "db/seed_after_migration.json": {"tables": migrated_tables(GOLDEN / "inputs/seed.sqlite")},
    }


def rust_defaults():
    """Python's defaults, with the threshold of quirk 14 and the new field of quirk 13."""
    python = json.loads((GOLDEN / "expected/settings/user_prefs_json.json").read_text(encoding="utf-8"))
    defaults = dict(python["missing_file"]["loaded"])
    defaults["auto_pause_threshold_minutes"] = 5
    defaults["unlock_default"] = "break"
    return defaults


def valid(key, value):
    """The rules the fixture inputs exercise: JSON types, and the font scale range."""
    if key == "font_scale":
        return isinstance(value, (int, float)) and 0.5 <= value <= 2.0
    if key == "language":
        return value in ("auto", "en", "de")
    if key == "theme":
        return value in ("auto", "light", "dark")
    if key == "work_hours_per_day":
        return isinstance(value, (int, float))
    raise ValueError(f"no rule for {key}")


def load(defaults, text):
    """Per-field fallback (quirk 23): each valid known key applies on its own."""
    if text is None:
        return dict(defaults), []
    try:
        fields = json.loads(text)
    except json.JSONDecodeError:
        return dict(defaults), [{"unreadable": "user_prefs.json"}]
    loaded, notices = dict(defaults), []
    for key, value in sorted(fields.items()):
        if key not in defaults:
            continue
        if valid(key, value):
            loaded[key] = value
        else:
            notices.append({"invalid_field": key, "value": value})
    return loaded, notices


def settings_overlays():
    defaults = rust_defaults()
    python_cases = json.loads((GOLDEN / "expected/settings/user_prefs_json.json").read_text(encoding="utf-8"))
    prefs_cases = {}
    for name, case in python_cases.items():
        loaded, notices = load(defaults, case["user_prefs_json"])
        prefs_cases[name] = {"user_prefs_json": case["user_prefs_json"], "loaded": loaded, "notices": notices}
    # Quirk 9: the working directory's config/settings.yaml and TIMETRACKER_* variables are not
    # read, and paths belong to tt-os. Only the user config folder's YAML is merged (quirk 8).
    yaml_cases = {
        "repo_config_settings_yaml": {"preferences": defaults, "notices": []},
        "no_settings_yaml": {"preferences": defaults, "notices": []},
        "user_config_dir_settings_yaml": {
            "preferences": {**defaults, "german_state": "NW", "work_hours_per_day": 7.8}, "notices": []},
    }
    return {
        "settings/settings_yaml.json": yaml_cases,
        "settings/user_prefs_json.json": prefs_cases,
        "settings/user_prefs_written_defaults.json": {"version": 2, **defaults},
    }


def text(data):
    return json.dumps(data, indent=1, sort_keys=True, ensure_ascii=False) + "\n"


def main():
    check = "--check" in sys.argv[1:]
    differ = []
    for rel, data in {**db_overlays(), **settings_overlays()}.items():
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
