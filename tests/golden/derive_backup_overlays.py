"""Write the overlay files of PR 8 under expected-rust/backup/.

The values follow the backup format v2 and the restore rules in DEVIATIONS.md ("Backup
format v2", quirk 24). This script computes them with Python's own json, sqlite3 and
zoneinfo, independent of the Rust code they check. It reuses the schema v2 conversion of
derive_store_overlays.py, which is independent of the Rust code too.

    python3 tests/golden/derive_backup_overlays.py           # write the files
    python3 tests/golden/derive_backup_overlays.py --check   # exit 1 if a file differs
"""

import json
import sys
from datetime import datetime
from pathlib import Path

from derive_store_overlays import GOLDEN, kind, migrated_tables, rust_defaults, text, utc

FROZEN_NOW = "2026-10-30T17:00:00"
PYTHON_FILE = "timetracker_backup_2026-10-30_170000.json"


def file_name(local):
    return "timetracker_backup_" + datetime.fromisoformat(local).strftime("%Y-%m-%d_%H%M%S") + ".json"


def safety_copy_name(local):
    return "timetracker_db_before_restore_" + datetime.fromisoformat(local).strftime("%Y-%m-%d_%H%M%S") + ".db"


def rust_prefs(python_prefs):
    """A Python preferences dict as the Rust app reads it: the new unlock_default joins."""
    prefs = dict(rust_defaults())
    prefs.update(python_prefs)
    return prefs


def v2_bytes(tables, prefs, created_local):
    """Backup format v2: every row of every table in id order, keys sorted, two-space indent."""
    doc = {
        "app_name": "TimeTracker",
        "version": 2,
        "created_utc": utc(created_local),
        "data": {
            "accounting": [
                {**a, "attributes": json.loads(a["attributes"]), "is_active": bool(a["is_active"])}
                for a in tables["accounting"]],
            "tasks": tables["tasks"],
            "time_entries": tables["time_entries"],
            "preferences": prefs,
        },
    }
    return (json.dumps(doc, indent=2, sort_keys=True, ensure_ascii=False) + "\n").encode("utf-8")


def stored_attributes(attributes):
    """How the Rust store writes accounting attributes: compact JSON, keys sorted."""
    return json.dumps(attributes, separators=(",", ":"), sort_keys=True, ensure_ascii=False)


def restored_from_v2(tables):
    """A v2 restore writes every row back as it was. Only the attributes text is rewritten."""
    return {
        "accounting": [{**a, "attributes": stored_attributes(json.loads(a["attributes"]))}
                       for a in tables["accounting"]],
        "tasks": tables["tasks"],
        "time_entries": tables["time_entries"],
    }


def restored_from_v1(backup):
    """The v1 restore rules: ids kept, the file's created_at for every row, no interruption,
    and a link to a profile the file lacks is dropped."""
    created = utc(backup["created_at"])
    data = backup["data"]
    profiles = {a["id"] for a in data["accounting"]}
    return {
        "accounting": [
            {"id": a["id"], "name": a["name"], "attributes": stored_attributes(a.get("attributes", {})),
             "is_active": int(a.get("is_active", True)), "created_utc": created}
            for a in sorted(data["accounting"], key=lambda a: a["id"])],
        "tasks": [
            {"id": t["id"], "name": t["name"], "description": t.get("description"), "kind": kind(t["name"]),
             "accounting_id": t.get("accounting_id") if t.get("accounting_id") in profiles else None,
             "created_utc": created, "archived_utc": None if t.get("is_active", True) else created}
            for t in sorted(data["tasks"], key=lambda t: t["id"])],
        "time_entries": [
            {"id": e["id"], "task_id": e["task_id"], "start_utc": utc(e["start_time"]),
             "end_utc": utc(e.get("end_time")), "duration_seconds": e.get("duration_seconds", 0),
             "interruption": "none", "notes": e.get("notes"), "created_utc": created, "heartbeat_utc": None}
            for e in sorted(data["time_entries"], key=lambda e: e["id"])],
    }


def counts(tables):
    return {name: len(rows) for name, rows in tables.items()}


def restore_case(backup_file, tables, prefs):
    return {
        "backup_file": backup_file,
        "returned_counts": counts(tables),
        "safety_copy": safety_copy_name(FROZEN_NOW),
        "tables": tables,
        "user_prefs_json": {"version": 2, **prefs},
    }


def schedule(seed_tables):
    """should_backup and the scheduled runs keep Python's values: the decision rules did not
    change, and "9am" and "yesterday" fall back to 09:00 and no date as Python's did. The kept
    files are v2 backups of the restored seed, so their size changes."""
    python = json.loads((GOLDEN / "expected/backup/schedule.json").read_text(encoding="utf-8"))
    rotation = {**rust_defaults(), "backup_enabled": True, "backup_frequency_days": 2,
                "backup_retention_count": 3, "backup_time": "09:00"}
    last = None
    sizes = {}
    for run in python["scheduled_runs"]:
        if run["created"]:
            sizes[run["created"]] = len(v2_bytes(seed_tables, {**rotation, "last_backup_date": last}, run["now"]))
        last = run["last_backup_date"]
    kept = [{"date": k["date"], "filename": k["filename"], "size_bytes": sizes[k["filename"]]}
            for k in python["kept_after_runs"]]
    return {"should_backup": python["should_backup"], "scheduled_runs": python["scheduled_runs"],
            "kept_after_runs": kept}


def overlays():
    seed_tables = migrated_tables(GOLDEN / "inputs/seed.sqlite")
    seed_prefs = rust_prefs(json.loads((GOLDEN / "inputs/user_prefs.json").read_text(encoding="utf-8")))
    v2_file = file_name(FROZEN_NOW)
    python_backup = json.loads((GOLDEN / "expected/backup" / PYTHON_FILE).read_text(encoding="utf-8"))
    return {
        f"backup/{v2_file}": v2_bytes(seed_tables, seed_prefs, FROZEN_NOW),
        "backup/restore_into_seed.json": text({
            "python_v1_file": restore_case(PYTHON_FILE, restored_from_v1(python_backup),
                                           rust_prefs(python_backup["data"]["preferences"])),
            "rust_v2_file": restore_case(v2_file, restored_from_v2(seed_tables), seed_prefs),
        }).encode("utf-8"),
        "backup/schedule.json": text(schedule(seed_tables)).encode("utf-8"),
    }


def main():
    check = "--check" in sys.argv[1:]
    differ = []
    for rel, data in overlays().items():
        path = GOLDEN / "expected-rust" / rel
        if check:
            if not path.is_file() or path.read_bytes() != data:
                differ.append(rel)
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
    for rel in differ:
        print(f"differs: expected-rust/{rel}")
    return 1 if differ else 0


if __name__ == "__main__":
    sys.exit(main())
