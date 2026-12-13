#!/usr/bin/env python
"""Regenerate the golden fixtures from the app's real code paths.

    uv run --no-sync python tests/golden/generate.py          # rewrite fixtures in place
    uv run --no-sync python tests/golden/generate.py --check  # regenerate to a temp dir, diff, exit 1 on change

See README.md in this folder for the format of every file.
"""

import argparse
import asyncio
import datetime
import difflib
import json
import os
import posixpath
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import types
import zipfile
from pathlib import Path
from xml.etree import ElementTree as ET
from zoneinfo import ZoneInfo

GOLDEN = Path(__file__).resolve().parent
ROOT = GOLDEN.parent.parent
INPUTS = GOLDEN / "inputs"
GENERATED_INPUTS = ("seed.sqlite", "user_prefs.json", "legacy_v1.sqlite")

# Everything that can change app output from outside: clock zone, C library and Qt
# locale, hash order, Qt platform, the home folder (config and data dirs live there).
CHILD_ENV = {
    "TZ": "Europe/Berlin",
    "LC_ALL": "en_US.UTF-8",
    "LANG": "en_US.UTF-8",
    "LANGUAGE": "",
    "PYTHONHASHSEED": "0",
    "QT_QPA_PLATFORM": "offscreen",
    "QT_LOGGING_RULES": "*.debug=false;qt.qpa.*=false",
}


def reexec_with_fixed_env() -> int:
    with tempfile.TemporaryDirectory(prefix="golden-home-") as home:
        env = {k: v for k, v in os.environ.items() if not k.startswith("TIMETRACKER_")}
        env.update(CHILD_ENV, HOME=home, GOLDEN_CHILD="1")
        return subprocess.call([sys.executable, str(Path(__file__).resolve()), *sys.argv[1:]], env=env)


if __name__ == "__main__" and os.environ.get("GOLDEN_CHILD") != "1":
    sys.exit(reexec_with_fixed_env())

import time  # noqa: E402

time.tzset()
sys.path.insert(0, str(ROOT))

from PySide6.QtCore import QDate, QTime  # noqa: E402
from PySide6.QtWidgets import QApplication, QMessageBox  # noqa: E402

QT_APP = QApplication([])

import yaml  # noqa: E402

import app.ui.dialogs  # noqa: E402
import app.ui.history_window  # noqa: E402
import app.ui.main_window  # noqa: E402
import app.ui.tray_icon  # noqa: E402
from app.domain.models import Accounting, Task, TimeEntry, UserPreferences  # noqa: E402
from app.i18n import set_language  # noqa: E402
from app.i18n.translations import TRANSLATIONS  # noqa: E402
from app.infra.config import Settings, get_settings  # noqa: E402
from app.infra.db import DatabaseEngine, init_db  # noqa: E402
from app.infra.repository import (  # noqa: E402
    AccountingRepository,
    TaskRepository,
    TimeEntryRepository,
    UserRepository,
)
from app.services.accounting_matrix_service import AccountingMatrixService  # noqa: E402
from app.services.backup_service import BackupService  # noqa: E402
from app.services.calendar_service import CalendarService  # noqa: E402
from app.services.excel_report_service import ExcelReportService  # noqa: E402
from app.services.matrix_report_service import ReportConfiguration  # noqa: E402
from app.services.report_service import ReportService  # noqa: E402
from app.services.timer_service import TimerService  # noqa: E402
from app.ui.dialogs import ManualEntryDialog  # noqa: E402
from app.ui.history_window import HistoryWindow  # noqa: E402
from app.ui.main_window import MainWindow  # noqa: E402
from app.ui.tray_icon import SystemTrayApp  # noqa: E402

LOOP = asyncio.new_event_loop()
asyncio.set_event_loop(LOOP)
run = LOOP.run_until_complete


# --- Frozen clock -------------------------------------------------------------
# The app reads naive local time (datetime.now(), date.today()). The fake clock
# holds a UTC instant and answers with Europe/Berlin wall time, so advancing it
# across a DST switch makes wall time jump exactly as it does on a real machine.

BERLIN = ZoneInfo("Europe/Berlin")
REAL_DATETIME, REAL_DATE = datetime.datetime, datetime.date


class Clock:
    utc = REAL_DATETIME(2026, 1, 1, tzinfo=datetime.timezone.utc)

    def set_local(self, iso: str) -> None:
        naive = REAL_DATETIME.fromisoformat(iso)
        self.utc = naive.replace(tzinfo=BERLIN).astimezone(datetime.timezone.utc)

    def advance(self, seconds: int) -> None:
        self.utc += datetime.timedelta(seconds=seconds)

    def now(self) -> datetime.datetime:
        return self.utc.astimezone(BERLIN).replace(tzinfo=None)


CLOCK = Clock()


class _FakeMeta(type):
    def __instancecheck__(cls, obj):
        return isinstance(obj, cls.__mro__[1])


class FakeDatetime(REAL_DATETIME, metaclass=_FakeMeta):
    @classmethod
    def now(cls, tz=None):
        assert tz is None, "app code only reads naive local time"
        return CLOCK.now()

    @classmethod
    def today(cls):
        return CLOCK.now()


class FakeDate(REAL_DATE, metaclass=_FakeMeta):
    @classmethod
    def today(cls):
        return CLOCK.now().date()


def freeze_app_clock() -> None:
    shim = types.ModuleType("datetime")
    shim.__dict__.update(datetime.__dict__)
    shim.datetime, shim.date = FakeDatetime, FakeDate
    swaps = {id(datetime): shim, id(REAL_DATETIME): FakeDatetime, id(REAL_DATE): FakeDate}
    for name, module in list(sys.modules.items()):
        if name == "app" or name.startswith("app."):
            for attr, value in list(vars(module).items()):
                if id(value) in swaps:
                    setattr(module, attr, swaps[id(value)])
    # Field(default_factory=datetime.now) captured the real function at import time.
    for model in (Accounting, Task, TimeEntry):
        model.model_fields["created_at"].default_factory = FakeDatetime.now
        model.model_rebuild(force=True)


freeze_app_clock()


# --- Output helpers -------------------------------------------------------------


def write_text(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="") as f:
        f.write(text)


def write_json(path: Path, data) -> None:
    write_text(path, json.dumps(data, indent=1, sort_keys=True, ensure_ascii=False) + "\n")


def iso(value):
    return value.isoformat() if value is not None else None


def table_rows(db_path: Path, table: str) -> list:
    """Rows exactly as stored in SQLite (the format other programs must read and write)."""
    con = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    con.row_factory = sqlite3.Row
    try:
        return [dict(r) for r in con.execute(f"SELECT * FROM {table} ORDER BY id")]
    finally:
        con.close()


def schema(db_path: Path) -> list:
    con = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        return [{"type": t, "name": n, "sql": s} for t, n, s in
                con.execute("SELECT type, name, sql FROM sqlite_master ORDER BY type, name")]
    finally:
        con.close()


def sqlite_dump(db_path: Path) -> str:
    con = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        return "\n".join(con.iterdump()) + "\n"
    finally:
        con.close()


# --- Database plumbing --------------------------------------------------------------


def open_db(db_path: Path) -> None:
    """Point the app's engine singleton at db_path and run init_db (schema + migration)."""
    if DatabaseEngine._instance is not None:
        run(DatabaseEngine._instance.engine.dispose())
        DatabaseEngine._instance = None
    run(init_db(f"sqlite+aiosqlite:///{db_path}"))


def close_db() -> None:
    if DatabaseEngine._instance is not None:
        run(DatabaseEngine._instance.engine.dispose())
        DatabaseEngine._instance = None


def copy_db(src_dir: Path, dst_dir: Path) -> Path:
    """Copy seed.sqlite and its user_prefs.json (the app keeps them side by side)."""
    dst_dir.mkdir(parents=True)
    shutil.copy(src_dir / "seed.sqlite", dst_dir / "seed.sqlite")
    shutil.copy(src_dir / "user_prefs.json", dst_dir / "user_prefs.json")
    return dst_dir / "seed.sqlite"


async def seed_data(spec: dict, now: str) -> None:
    """Write accountings, tasks, entries and preferences through the app's repositories."""
    acc_repo, task_repo, entry_repo = AccountingRepository(), TaskRepository(), TimeEntryRepository()
    for acc in spec.get("accountings", []):
        created = await acc_repo.create(Accounting(name=acc["name"], attributes=acc["attributes"]))
        assert created.id == acc["id"], (created.id, acc)
        if not acc.get("is_active", True):
            await acc_repo.delete(created.id)
    for task in spec["tasks"]:
        created = await task_repo.create(Task(
            name=task["name"], description=task.get("description"), accounting_id=task.get("accounting_id")))
        assert created.id == task["id"], (created.id, task)
    for entry in spec.get("time_entries", []):
        created = await entry_repo.create(TimeEntry(
            task_id=entry["task_id"],
            start_time=REAL_DATETIME.fromisoformat(entry["start_time"]),
            end_time=REAL_DATETIME.fromisoformat(entry["end_time"]) if entry.get("end_time") else None,
            duration_seconds=entry["duration_seconds"],
            was_interrupted=entry.get("was_interrupted", False),
            interruption_handled=entry.get("interruption_handled", False),
            notes=entry.get("notes"),
        ))
        assert entry.get("id") in (None, created.id), (created.id, entry)
    for task in spec["tasks"]:
        if task.get("archived_at"):
            CLOCK.set_local(task["archived_at"])
            await task_repo.archive(task["id"])
    CLOCK.set_local(now)
    await UserRepository().update_preferences(UserPreferences(**spec.get("preferences", {})))


# --- calendar/ ----------------------------------------------------------------------

GERMAN_STATES = ["BW", "BY", "BE", "BB", "HB", "HH", "HE", "MV", "NI", "NW", "RP", "SL", "SN", "ST", "SH", "TH"]
CALENDAR_YEARS = (2020, 2035)


def month_ranges():
    for year in range(CALENDAR_YEARS[0], CALENDAR_YEARS[1] + 1):
        for month in range(1, 13):
            first = REAL_DATE(year, month, 1)
            last = (first + datetime.timedelta(days=32)).replace(day=1) - datetime.timedelta(days=1)
            yield f"{year}-{month:02d}", first, last


def gen_calendar(out: Path) -> None:
    for state in GERMAN_STATES:
        by_lang = {}
        for lang in ("de", "en"):
            set_language(lang)
            by_lang[lang] = CalendarService(german_state=state)
        set_language("en")
        no_holidays = CalendarService(german_state=state, respect_holidays=False)
        no_weekends = CalendarService(german_state=state, respect_weekends=False)

        holidays = []
        day = REAL_DATE(CALENDAR_YEARS[0], 1, 1)
        while day.year <= CALENDAR_YEARS[1]:
            if by_lang["de"].is_holiday(day):
                holidays.append({"date": day.isoformat(),
                                 "name_de": by_lang["de"].get_holiday_name(day),
                                 "name_en": by_lang["en"].get_holiday_name(day)})
            day += datetime.timedelta(days=1)
        months = {key: {"working_days": by_lang["en"].get_working_days_in_range(first, last),
                        "working_days_respect_holidays_off": no_holidays.get_working_days_in_range(first, last),
                        "working_days_respect_weekends_off": no_weekends.get_working_days_in_range(first, last)}
                  for key, first, last in month_ranges()}
        write_json(out / "expected/calendar" / f"{state}.json",
                   {"state": state, "first_day": f"{CALENDAR_YEARS[0]}-01-01",
                    "last_day": f"{CALENDAR_YEARS[1]}-12-31", "holidays": holidays, "months": months})


# --- i18n/ and settings/ ------------------------------------------------------------------


def gen_i18n(out: Path) -> None:
    for lang, table in TRANSLATIONS.items():
        write_json(out / "expected/i18n" / f"{lang}.json", table)


def gen_settings(out: Path, work: Path) -> None:
    home = Path(os.environ["HOME"])

    def scrub(text: str) -> str:
        return text.replace(str(work), "<tmp>").replace(str(home), "~")

    def settings_case(cwd: Path, user_yaml=None, env=None) -> dict:
        cwd.mkdir(parents=True, exist_ok=True)
        user_cfg = home / ".config/timetracker/settings.yaml"
        if user_yaml is not None:
            user_cfg.parent.mkdir(parents=True, exist_ok=True)
            user_cfg.write_text(user_yaml, encoding="utf-8")
        old_cwd = os.getcwd()
        os.chdir(cwd)
        os.environ.update(env or {})
        try:
            s = Settings()
            return {"preferences": s.preferences.model_dump(), "db_url": scrub(s.get_db_url()),
                    "config_dir": scrub(str(s.config_dir)), "data_dir": scrub(str(s.data_dir))}
        finally:
            os.chdir(old_cwd)
            for key in env or {}:
                del os.environ[key]
            if user_yaml is not None:
                user_cfg.unlink()

    workspace = work / "settings/workspace"
    (workspace / "config").mkdir(parents=True)
    shutil.copy(ROOT / "config/settings.yaml", workspace / "config/settings.yaml")
    settings_cases = {
        "repo_config_settings_yaml": settings_case(workspace),
        "no_settings_yaml": settings_case(work / "settings/empty"),
        "user_config_dir_settings_yaml": settings_case(
            work / "settings/empty", user_yaml="german_state: NW\nwork_hours_per_day: 7.8\nunknown_key: 1\n"),
        "env_database_url": settings_case(
            work / "settings/empty", env={"TIMETRACKER_DATABASE_URL": "sqlite+aiosqlite:///custom.db"}),
    }

    prefs_cases = {}
    prefs_inputs = {
        "missing_file": None,
        "partial": '{"language": "de", "work_hours_per_day": 7.5}',
        "unknown_keys": '{"theme": "dark", "removed_setting": true}',
        "one_invalid_value": '{"language": "de", "font_scale": 5.0}',
        "corrupt_json": '{"language": "de",',
    }
    for name, content in prefs_inputs.items():
        db_dir = work / "settings/prefs" / name
        db_dir.mkdir(parents=True)
        if content is not None:
            (db_dir / "user_prefs.json").write_text(content, encoding="utf-8")
        open_db(db_dir / "timetracker.db")
        prefs_cases[name] = {"user_prefs_json": content, "loaded": run(UserRepository().get_preferences()).model_dump()}
    db_dir = work / "settings/prefs/write_defaults"
    db_dir.mkdir(parents=True)
    open_db(db_dir / "timetracker.db")
    run(UserRepository().update_preferences(UserPreferences()))
    close_db()

    write_json(out / "expected/settings/settings_yaml.json", settings_cases)
    write_json(out / "expected/settings/user_prefs_json.json", prefs_cases)
    write_text(out / "expected/settings/user_prefs_written_defaults.json",
               (db_dir / "user_prefs.json").read_text(encoding="utf-8"))


# --- inputs/seed.sqlite and db/ ----------------------------------------------------------

# Schema of databases created before the accounting feature (git 0b9f5bd): no
# accounting table and no tasks.accounting_id. init_db must upgrade these.
LEGACY_V1_DDL = [
    """CREATE TABLE tasks (
\tid INTEGER NOT NULL,
\tname VARCHAR(200) NOT NULL,
\tdescription TEXT,
\tis_active BOOLEAN NOT NULL,
\tcreated_at DATETIME NOT NULL,
\tarchived_at DATETIME,
\tPRIMARY KEY (id)
)""",
    """CREATE TABLE time_entries (
\tid INTEGER NOT NULL,
\ttask_id INTEGER NOT NULL,
\tstart_time DATETIME NOT NULL,
\tend_time DATETIME,
\tduration_seconds INTEGER NOT NULL,
\twas_interrupted BOOLEAN NOT NULL,
\tinterruption_handled BOOLEAN NOT NULL,
\tnotes TEXT,
\tcreated_at DATETIME NOT NULL,
\tPRIMARY KEY (id),
\tFOREIGN KEY(task_id) REFERENCES tasks (id)
)""",
]


def sqlite_datetime(iso_text):
    """SQLAlchemy's SQLite DATETIME storage format."""
    if iso_text is None:
        return None
    return REAL_DATETIME.fromisoformat(iso_text).strftime("%Y-%m-%d %H:%M:%S.%f")


def gen_seed(out: Path, scenario: dict) -> Path:
    seed_dir = out / "inputs"
    seed_dir.mkdir(parents=True, exist_ok=True)
    CLOCK.set_local(scenario["now"])
    open_db(seed_dir / "seed.sqlite")
    run(seed_data(scenario, scenario["now"]))
    close_db()
    return seed_dir


def gen_db(out: Path, scenario: dict, work: Path) -> None:
    legacy = out / "inputs/legacy_v1.sqlite"
    con = sqlite3.connect(legacy)
    for ddl in LEGACY_V1_DDL:
        con.execute(ddl)
    spec = scenario["legacy_v1"]
    for t in spec["tasks"]:
        con.execute("INSERT INTO tasks VALUES (?, ?, ?, ?, ?, ?)",
                    (t["id"], t["name"], t["description"], t["is_active"],
                     sqlite_datetime(t["created_at"]), sqlite_datetime(t["archived_at"])))
    for e in spec["time_entries"]:
        con.execute("INSERT INTO time_entries VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    (e["id"], e["task_id"], sqlite_datetime(e["start_time"]), sqlite_datetime(e["end_time"]),
                     e["duration_seconds"], e["was_interrupted"], e["interruption_handled"], e["notes"],
                     sqlite_datetime(e["created_at"])))
    con.commit()
    con.close()

    migrated = work / "db/legacy_v1.sqlite"
    migrated.parent.mkdir(parents=True)
    shutil.copy(legacy, migrated)
    open_db(migrated)
    open_db(migrated)  # a second start must be a no-op
    tasks = run(TaskRepository().get_all())
    close_db()
    write_json(out / "expected/db/schema.json", {
        "seed_sqlite": schema(out / "inputs/seed.sqlite"),
        "legacy_v1_after_init_db": schema(migrated),
    })
    write_json(out / "expected/db/legacy_v1_after_init_db.json", {
        "tables": {t: table_rows(migrated, t) for t in ("accounting", "tasks", "time_entries")},
        "tasks_via_repository": [
            {"id": t.id, "name": t.name, "is_active": t.is_active, "accounting_id": t.accounting_id,
             "archived_at": iso(t.archived_at), "created_at": iso(t.created_at)} for t in tasks],
    })


# --- reports/ --------------------------------------------------------------------------

M = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
NS = {
    "m": M,
    "c": "http://schemas.openxmlformats.org/drawingml/2006/chart",
    "a": "http://schemas.openxmlformats.org/drawingml/2006/main",
    "xdr": "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing",
}
R_ID = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id"
BUILTIN_NUM_FORMATS = {0: "General"}


def xlsx_to_data(path: Path) -> dict:
    """Workbook content without the zip/timestamp noise: cells, styles that carry meaning, merges, charts."""
    z = zipfile.ZipFile(path)
    names = set(z.namelist())

    def xml(part):
        return ET.fromstring(z.read(part))

    def rels(part):
        folder, name = posixpath.split(part)
        rel_part = f"{folder}/_rels/{name}.rels"
        if rel_part not in names:
            return {}
        return {r.get("Id"): posixpath.normpath(posixpath.join(folder, r.get("Target"))) for r in xml(rel_part)}

    shared = []
    if "xl/sharedStrings.xml" in names:
        shared = ["".join(t.text or "" for t in si.iter(f"{{{M}}}t")) for si in xml("xl/sharedStrings.xml")]

    styles = xml("xl/styles.xml")
    num_formats = {int(n.get("numFmtId")): n.get("formatCode") for n in styles.iterfind("m:numFmts/m:numFmt", NS)}
    fonts = []
    for font in styles.iterfind("m:fonts/m:font", NS):
        color = font.find("m:color", NS)
        fonts.append({"bold": font.find("m:b", NS) is not None,
                      "color": color.get("rgb") if color is not None else None,
                      "size": float(font.find("m:sz", NS).get("val"))})
    fills = []
    for fill in styles.iterfind("m:fills/m:fill", NS):
        fg = fill.find("m:patternFill/m:fgColor", NS)
        fills.append(fg.get("rgb") if fg is not None else None)
    base_font = fonts[0]

    def style(index: int) -> dict:
        xf = list(styles.iterfind("m:cellXfs/m:xf", NS))[index]
        num_id = int(xf.get("numFmtId", 0))
        font, fill = fonts[int(xf.get("fontId", 0))], fills[int(xf.get("fillId", 0))]
        result = {}
        fmt = num_formats.get(num_id, BUILTIN_NUM_FORMATS.get(num_id, f"builtin:{num_id}"))
        if fmt != "General":
            result["num_format"] = fmt
        if font["bold"]:
            result["bold"] = True
        if font["color"] not in (None, base_font["color"]):
            result["font_color"] = font["color"]
        if font["size"] != base_font["size"]:
            result["font_size"] = font["size"]
        if fill:
            result["fill"] = fill
        if xf.find("m:alignment", NS) is not None and xf.find("m:alignment", NS).get("horizontal"):
            result["align"] = xf.find("m:alignment", NS).get("horizontal")
        return result

    def text(el):
        return "".join(t.text or "" for t in el.iter() if t.tag in (f"{{{NS['a']}}}t", f"{{{NS['c']}}}v")) or None

    def chart(part):
        root = xml(part)
        title = root.find("c:chart/c:title", NS)
        plots = []
        for plot in root.find("c:chart/c:plotArea", NS):
            if not plot.tag.endswith("Chart"):
                continue
            series = []
            for ser in plot.iterfind("c:ser", NS):
                fill = ser.find("c:spPr/a:solidFill/a:srgbClr", NS)
                cat, val, tx = ser.find("c:cat//c:f", NS), ser.find("c:val//c:f", NS), ser.find("c:tx", NS)
                series.append({
                    "name": text(tx) if tx is not None else None,
                    "categories": cat.text if cat is not None else None,
                    "values": val.text if val is not None else None,
                    "fill": fill.get("val") if fill is not None else None,
                    "point_fills": {p.find("c:idx", NS).get("val"): (
                        p.find(".//a:srgbClr", NS).get("val") if p.find(".//a:srgbClr", NS) is not None else None)
                        for p in ser.iterfind("c:dPt", NS)},
                })
            grouping = plot.find("c:grouping", NS)
            plots.append({"type": plot.tag.split("}")[1],
                          "grouping": grouping.get("val") if grouping is not None else None,
                          "series": series})
        return {"title": text(title) if title is not None else None, "plots": plots}

    workbook_rels = rels("xl/workbook.xml")
    sheets = []
    for sheet in xml("xl/workbook.xml").iterfind("m:sheets/m:sheet", NS):
        part = workbook_rels[sheet.get(R_ID)]
        ws = xml(part)
        cells = {}
        for c in ws.iter(f"{{{M}}}c"):
            v, f, kind = c.find("m:v", NS), c.find("m:f", NS), c.get("t", "n")
            value = None
            if v is not None:
                value = {"s": lambda: shared[int(v.text)], "b": lambda: v.text == "1",
                         "n": lambda: float(v.text)}.get(kind, lambda: v.text)()
            cell = {"value": value, **style(int(c.get("s", 0)))}
            if f is not None:
                cell["formula"] = f.text
            cells[c.get("r")] = cell
        view = ws.find("m:sheetViews/m:sheetView", NS)
        charts = []
        sheet_rels = rels(part)
        for drawing in ws.iterfind("m:drawing", NS):
            drawing_part = sheet_rels[drawing.get(R_ID)]
            drawing_rels = rels(drawing_part)
            for anchor in xml(drawing_part):
                frm = anchor.find("xdr:from", NS)
                ref = anchor.find(".//c:chart", NS)
                charts.append({"anchor": {"col": int(frm.find("xdr:col", NS).text),
                                          "row": int(frm.find("xdr:row", NS).text)},
                               **chart(drawing_rels[ref.get(R_ID)])})
        sheets.append({
            "name": sheet.get("name"),
            "state": sheet.get("state", "visible"),
            "show_gridlines": view is None or view.get("showGridLines", "1") != "0",
            "columns": [{"min": int(col.get("min")), "max": int(col.get("max")), "width": float(col.get("width"))}
                        for col in ws.iterfind("m:cols/m:col", NS)],
            "merged": [m.get("ref") for m in ws.iterfind("m:mergeCells/m:mergeCell", NS)],
            "cells": cells,
            "charts": charts,
        })
    return {"sheets": sheets}


def gen_reports(out: Path, scenario: dict, seed_dir: Path, work: Path) -> None:
    open_db(copy_db(seed_dir, work / "reports"))
    report = scenario["report"]
    CLOCK.set_local(scenario["now"])
    for month in report["months"]:
        year, mon = (int(x) for x in month.split("-"))
        last = (REAL_DATE(year, mon, 1) + datetime.timedelta(days=32)).replace(day=1) - datetime.timedelta(days=1)
        detailed = run(ReportService().generate_report(
            "detailed_csv_report.txt", REAL_DATETIME(year, mon, 1), REAL_DATETIME(year, mon, last.day, 23, 59, 59)))
        write_text(out / "expected/reports/detailed" / f"{month}.csv", detailed)
        for lang in report["languages"]:
            set_language(lang)
            config = ReportConfiguration(
                period=f"{mon:02d}.{year}", time_off_configs=report["time_off_configs"],
                excluded_tasks=report["excluded_tasks"], output_path=str(work / f"reports/{month}.{lang}.xlsx"))
            write_text(out / "expected/reports/matrix" / f"{month}.{lang}.csv",
                       run(AccountingMatrixService().generate_report(config)))
            run(ExcelReportService().generate_report(config))
            write_json(out / "expected/reports/excel" / f"{month}.{lang}.json", xlsx_to_data(Path(config.output_path)))
    # scripts/generate_report.py path: the shipped example YAML config.
    set_language("en")
    example = yaml.safe_load((ROOT / "config/matrix_report_example.yaml").read_text(encoding="utf-8"))
    write_text(out / "expected/reports/matrix/matrix_report_example.en.csv",
               run(AccountingMatrixService().generate_report(ReportConfiguration(**example))))
    close_db()


# --- UI stand-ins ------------------------------------------------------------------------


class Recorder:
    """Collects what the app shows the user, stamped with the frozen clock."""

    def __init__(self):
        self.items = []

    def add(self, kind, **data):
        self.items.append({"at": CLOCK.now().isoformat(), "kind": kind, **data})


class ScriptedMessageBox:
    """Stands in for QMessageBox's static dialogs: records each prompt, answers from `answer`."""
    Yes, No, Ok = QMessageBox.Yes, QMessageBox.No, QMessageBox.Ok
    recorder = Recorder()
    answer = QMessageBox.Yes

    @classmethod
    def _record(cls, kind, title, text):
        cls.recorder.add("message_box", box=kind, title=title, text=text)

    @classmethod
    def question(cls, parent, title, text, *args):
        cls._record("question", title, text)
        return cls.answer

    @classmethod
    def warning(cls, parent, title, text, *args):
        cls._record("warning", title, text)
        return cls.Ok

    @classmethod
    def information(cls, parent, title, text, *args):
        cls._record("information", title, text)
        return cls.Ok

    @classmethod
    def critical(cls, parent, title, text, *args):
        cls._record("critical", title, text)
        return cls.Ok


class ScriptedManualEntryDialog(ManualEntryDialog):
    """The real dialog with exec() replaced by filling the fields from a test case."""
    case: dict = {}

    def exec(self):
        c = self.case
        self.task_combo.setCurrentText(c["task"])
        self.start_time.setTime(QTime.fromString(c["start"], "HH:mm"))
        self.end_time.setTime(QTime.fromString(c["end"], "HH:mm"))
        self.notes_edit.setPlainText(c.get("notes", ""))
        ScriptedMessageBox.answer = ScriptedMessageBox.Yes if c.get("confirm_new_task", True) else ScriptedMessageBox.No
        self._validate_and_accept()
        return self.result()


class ScriptedInterruptionDialog:
    """Stands in for InterruptionDialog: records the prompt, answers with the event's dialog_choice."""
    recorder = Recorder()
    choice_for_next = None

    def __init__(self, elapsed_minutes, parent=None):
        self.recorder.add("interruption_dialog", elapsed_minutes=elapsed_minutes)
        self.choice = "ignore"

    def exec(self):
        if self.choice_for_next is None:
            raise AssertionError("dialog shown but the event has no dialog_choice")
        self.choice = self.choice_for_next


def install_ui_stubs() -> None:
    """Modal dialogs would block a headless run; these answer from the test case instead."""
    for module in (app.ui.history_window, app.ui.dialogs, app.ui.main_window):
        module.QMessageBox = ScriptedMessageBox
    app.ui.history_window.ManualEntryDialog = ScriptedManualEntryDialog
    app.ui.tray_icon.InterruptionDialog = ScriptedInterruptionDialog


# --- regulations/ and history/ (HistoryWindow, driven headless) ---------------------------


def qdate(day: REAL_DATE) -> QDate:
    return QDate(day.year, day.month, day.day)


def history_window_on(db_path: Path) -> HistoryWindow:
    set_language("en")
    open_db(db_path)
    window = HistoryWindow(LOOP)
    run(window._fetch_tasks())
    return window


def select_day(window: HistoryWindow, day: REAL_DATE) -> None:
    window.calendar.setSelectedDate(qdate(day))
    run(window._refresh_month_status(day.year, day.month))
    run(window._refresh_current_date_entries())


def day_view(window: HistoryWindow, day: REAL_DATE) -> dict:
    """What the history window shows for the selected day: table, summary, ArbZG/target warnings."""
    def cell(table, row, col):
        item = table.item(row, col)
        return item.text() if item else None

    entries = [[cell(window.table, r, c) for c in range(5)] for r in range(window.table.rowCount())]
    rows = list(range(window.summary_table.rowCount()))
    overtime = None
    if cell(window.summary_table, rows[-1], 0) == "Overtime":
        overtime = cell(window.summary_table, rows.pop(), 1)
    total_row = rows.pop()
    assert cell(window.summary_table, total_row, 0) == "Total"
    q = qdate(day)
    return {
        "weekday": day.strftime("%a"),
        "status": window.calendar.status_data.get(q, "work"),
        "holiday": window.calendar.holiday_names.get(q),
        "entries": entries,
        "summary": [[cell(window.summary_table, r, 0), cell(window.summary_table, r, 1)] for r in rows],
        "total": cell(window.summary_table, total_row, 1),
        "overtime": overtime,
        "limit_exceeded": window.summary_table.item(total_row, 0).foreground().color().name() == "#d32f2f",
        "violations": window.violations_label.text().split("\n") if not window.violations_label.isHidden() else [],
        "calendar_violations": window.month_violations.get(q, []),
    }


def gen_regulations(out: Path, scenario: dict, seed_dir: Path, work: Path) -> None:
    CLOCK.set_local(scenario["now"])
    window = history_window_on(copy_db(seed_dir, work / "regulations"))
    for month in scenario["report"]["months"]:
        year, mon = (int(x) for x in month.split("-"))
        days = {}
        day = REAL_DATE(year, mon, 1)
        while day.month == mon:
            select_day(window, day)
            days[day.isoformat()] = day_view(window, day)
            day += datetime.timedelta(days=1)
        write_json(out / "expected/regulations" / f"daily_{month}.json", days)
    window.deleteLater()
    close_db()


MANUAL_ENTRY_CASES = [
    {"name": "weekday_existing_task_case_insensitive", "date": "2026-03-02", "task": "meetings", "start": "17:00", "end": "18:00", "notes": "Follow-up"},
    {"name": "touching_previous_entry", "date": "2026-03-02", "task": "Software Development", "start": "16:30", "end": "17:00"},
    {"name": "saturday_allowed", "date": "2026-03-07", "task": "Software Development", "start": "14:00", "end": "15:00"},
    {"name": "sunday_rejected", "date": "2026-03-08", "task": "General Admin", "start": "10:00", "end": "11:00"},
    {"name": "holiday_rejected", "date": "2026-04-03", "task": "General Admin", "start": "13:00", "end": "14:00"},
    {"name": "overlap_rejected", "date": "2026-03-02", "task": "General Admin", "start": "11:00", "end": "12:30"},
    {"name": "end_before_start_rejected", "date": "2026-03-02", "task": "General Admin", "start": "19:00", "end": "18:30"},
    {"name": "end_in_future_rejected", "date": "2026-10-30", "task": "General Admin", "start": "16:00", "end": "18:00"},
    {"name": "new_task_confirmed", "date": "2026-03-12", "task": "Customer Workshop", "start": "17:00", "end": "18:30"},
    {"name": "new_task_declined", "date": "2026-03-12", "task": "Unplanned", "start": "19:00", "end": "19:30", "confirm_new_task": False},
    {"name": "archived_task_name", "date": "2026-03-13", "task": "Old Migration", "start": "17:00", "end": "18:00"},
    {"name": "work_on_vacation_day", "date": "2026-03-09", "task": "Software Development", "start": "17:30", "end": "18:00"},
]

DAY_STATUS_STEPS = [
    {"action": "cycle", "date": "2026-03-12"},
    {"action": "cycle", "date": "2026-03-12"},
    {"action": "cycle", "date": "2026-03-12"},
    {"action": "undo"},
    {"action": "cycle", "date": "2026-03-16", "answer": "no"},
    {"action": "cycle", "date": "2026-03-07"},
    {"action": "cycle", "date": "2026-04-06"},
    {"action": "cycle", "date": "2026-04-08"},
]


def gen_history(out: Path, scenario: dict, seed_dir: Path, work: Path) -> None:
    CLOCK.set_local(scenario["now"])

    def snapshot(db_path):
        return {t: table_rows(db_path, t) for t in ("tasks", "time_entries")}

    def changes(before, after):
        # Compare whole rows: SQLite reuses the highest id after a delete.
        return {f"{table}_{kind}": rows for table in before for kind, rows in (
            ("added", [r for r in after[table] if r not in before[table]]),
            ("removed", [r for r in before[table] if r not in after[table]]),
        )}

    db_path = copy_db(seed_dir, work / "history/manual")
    window = history_window_on(db_path)
    results = []
    for case in MANUAL_ENTRY_CASES:
        select_day(window, REAL_DATE.fromisoformat(case["date"]))
        ScriptedManualEntryDialog.case = case
        ScriptedMessageBox.recorder = Recorder()
        before = snapshot(db_path)
        window._open_manual_entry()
        results.append({"case": case, "messages": ScriptedMessageBox.recorder.items,
                        **changes(before, snapshot(db_path))})
    window.deleteLater()
    write_json(out / "expected/history/manual_entry.json", results)

    db_path = copy_db(seed_dir, work / "history/day_status")
    window = history_window_on(db_path)
    results = []
    for step in DAY_STATUS_STEPS:
        ScriptedMessageBox.recorder = Recorder()
        ScriptedMessageBox.answer = ScriptedMessageBox.No if step.get("answer") == "no" else ScriptedMessageBox.Yes
        before = snapshot(db_path)
        if step["action"] == "cycle":
            day = REAL_DATE.fromisoformat(step["date"])
            select_day(window, day)
            window._cycle_day_status(qdate(day))
        else:
            window._undo_last_change()
            day = REAL_DATE.fromisoformat(DAY_STATUS_STEPS[0]["date"])
            select_day(window, day)
        results.append({"step": step, "messages": ScriptedMessageBox.recorder.items,
                        "status_after": window.calendar.status_data.get(qdate(day), "work"),
                        **changes(before, snapshot(db_path))})
    window.deleteLater()
    close_db()
    write_json(out / "expected/history/day_status.json", results)


# --- backup/ ---------------------------------------------------------------------------

SHOULD_BACKUP_CASES = [
    {"now": "2026-03-10T10:00:00", "prefs": {"backup_enabled": False}},
    {"now": "2026-03-10T08:59:59", "prefs": {"backup_enabled": True}},
    {"now": "2026-03-10T09:00:00", "prefs": {"backup_enabled": True}},
    {"now": "2026-03-10T10:00:00", "prefs": {"backup_enabled": True, "backup_frequency_days": 1, "last_backup_date": "2026-03-10"}},
    {"now": "2026-03-10T10:00:00", "prefs": {"backup_enabled": True, "backup_frequency_days": 1, "last_backup_date": "2026-03-09"}},
    {"now": "2026-03-10T10:00:00", "prefs": {"backup_enabled": True, "backup_frequency_days": 7, "last_backup_date": "2026-03-04"}},
    {"now": "2026-03-10T10:00:00", "prefs": {"backup_enabled": True, "backup_frequency_days": 7, "last_backup_date": "2026-03-03"}},
    {"now": "2026-03-10T08:00:00", "prefs": {"backup_enabled": True, "backup_time": "9am"}},
    {"now": "2026-03-10T10:00:00", "prefs": {"backup_enabled": True, "backup_time": "9am"}},
    {"now": "2026-03-10T23:00:00", "prefs": {"backup_enabled": True, "backup_time": "23:30"}},
    {"now": "2026-03-10T10:00:00", "prefs": {"backup_enabled": True, "last_backup_date": "yesterday"}},
    {"now": "2026-03-10T10:00:00", "prefs": {"backup_enabled": True, "backup_frequency_days": 7, "last_backup_date": "2026-03-12"}},
]


def gen_backup(out: Path, scenario: dict, seed_dir: Path, work: Path) -> None:
    db_path = copy_db(seed_dir, work / "backup/db")
    open_db(db_path)
    CLOCK.set_local(scenario["now"])
    service = BackupService()
    backup_file = run(service.create_backup(str(work / "backup/files")))
    write_text(out / "expected/backup" / backup_file.name, backup_file.read_text(encoding="utf-8"))

    restored = run(service.restore_backup(backup_file))
    write_json(out / "expected/backup/restore_into_seed.json", {
        "backup_file": backup_file.name,
        "returned_counts": restored,
        "tables": {t: table_rows(db_path, t) for t in ("accounting", "tasks", "time_entries")},
        "user_prefs_json": json.loads((db_path.parent / "user_prefs.json").read_text(encoding="utf-8")),
    })

    decisions = []
    for case in SHOULD_BACKUP_CASES:
        CLOCK.set_local(case["now"])
        decisions.append({**case, "should_backup": service.should_backup(UserPreferences(**case["prefs"]))})

    rotation_dir = work / "backup/rotation"
    prefs = UserPreferences(backup_enabled=True, backup_frequency_days=2, backup_retention_count=3,
                            backup_time="09:00", backup_directory=str(rotation_dir))
    runs = []
    for day in range(1, 11):
        CLOCK.set_local(f"2026-03-{day:02d}T09:30:00")
        created = run(service.perform_scheduled_backup(prefs))
        runs.append({"now": CLOCK.now().isoformat(), "created": created.name if created else None,
                     "last_backup_date": prefs.last_backup_date})
    kept = [{k: v for k, v in b.items() if k != "path"} | {"date": b["date"].isoformat()}
            for b in service.list_backups(str(rotation_dir))]
    close_db()
    write_json(out / "expected/backup/schedule.json",
               {"should_backup": decisions, "scheduled_runs": runs, "kept_after_runs": kept})


# --- timer/ ----------------------------------------------------------------------------


class RecordingTray:
    def __init__(self, recorder):
        self.recorder = recorder

    def showMessage(self, title, body, *args):
        self.recorder.add("tray_message", title=title, body=body)


class RecordingSignal:
    def __init__(self, recorder, kind):
        self.recorder, self.kind = recorder, kind

    def emit(self, task):
        self.recorder.add(self.kind, task_id=task.id, name=task.name)


class AppHarness:
    """The SystemTrayApp and MainWindow attributes their handlers read, nothing else.

    Construction runs the app's startup steps: load preferences, load tasks (creating
    the default tasks on first run), the holiday/weekend notice, then recovery of
    entries left open by a crash.
    """

    def __init__(self, recorder):
        self.loop = LOOP
        self.lock_time = None
        self.user_prefs = run(UserRepository().get_preferences())
        self.tray_icon = RecordingTray(recorder)
        self.timer = self.timer_service = TimerService()
        self.task_created = RecordingSignal(recorder, "task_created")
        yaml_prefs = get_settings().preferences
        self.calendar = CalendarService(german_state=yaml_prefs.german_state,
                                        respect_holidays=yaml_prefs.respect_holidays,
                                        respect_weekends=yaml_prefs.respect_weekends)
        self.last_tick = None
        t = self.timer
        t.task_started.connect(lambda task_id: recorder.add("task_started", task_id=task_id))
        t.task_stopped.connect(lambda task_id, total: recorder.add("task_stopped", task_id=task_id, total_seconds=total))
        t.task_paused.connect(lambda task_id: recorder.add("task_paused", task_id=task_id))
        t.task_resumed.connect(lambda task_id: recorder.add("task_resumed", task_id=task_id))
        t.target_reached.connect(lambda hours: recorder.add("target_reached", hours=hours))
        t.limit_reached.connect(lambda hours: recorder.add("limit_reached", hours=hours))
        t.target_reached.connect(lambda hours: SystemTrayApp._on_target_reached(self, hours))
        t.limit_reached.connect(lambda hours: SystemTrayApp._on_limit_reached(self, hours))
        t.tick.connect(lambda text, seconds: setattr(self, "last_tick", text))
        run(SystemTrayApp._load_tasks(self))
        SystemTrayApp.check_today(self)
        run(SystemTrayApp._process_orphaned_entries(self))

    def _update_completer(self):
        pass


def run_timer_scenario(scenario: dict, defaults: dict, db_path: Path) -> dict:
    CLOCK.set_local(scenario["start"])
    open_db(db_path)
    run(seed_data({"tasks": scenario.get("tasks", defaults["default_tasks"]),
                   "time_entries": scenario.get("time_entries", []),
                   "preferences": scenario.get("preferences", {})}, scenario["start"]))
    recorder = ScriptedInterruptionDialog.recorder = ScriptedMessageBox.recorder = Recorder()
    tray = AppHarness(recorder)
    log = [{"event": {"type": "app_start"}, "at": scenario["start"], "observed": recorder.items}]
    for event in scenario["events"]:
        recorder.items = []
        at = CLOCK.now().isoformat()
        kind = event["type"]
        tray.last_tick = None
        if kind == "start":
            run(tray.timer.start_task(event["task_id"]))
        elif kind == "start_by_name":
            yes = event.get("restore_answer", "yes") == "yes"
            ScriptedMessageBox.answer = ScriptedMessageBox.Yes if yes else ScriptedMessageBox.No
            run(MainWindow._start_task_by_name(tray, event["name"]))
        elif kind == "stop":
            run(tray.timer.stop_task())
        elif kind == "advance":
            for _ in range(event["seconds"]):
                CLOCK.advance(1)
                if tray.timer.timer.isActive():  # QTimer fires once per second while running
                    tray.timer._on_tick()
        elif kind == "lock":
            SystemTrayApp._on_system_locked(tray)
        elif kind == "unlock":
            ScriptedInterruptionDialog.choice_for_next = event.get("dialog_choice")
            SystemTrayApp._on_system_unlocked(tray)
        elif kind == "restart":
            tray.timer.timer.stop()  # the process dies: in-memory state is gone
            tray = AppHarness(recorder)
        else:
            raise ValueError(f"unknown event {kind}")
        entry = {"event": event, "at": at, "observed": recorder.items}
        if tray.last_tick is not None:
            entry["last_tick"] = tray.last_tick
        log.append(entry)
    tray.timer.timer.stop()
    close_db()
    return {"name": scenario["name"], "description": scenario["description"], "log": log,
            "tasks": table_rows(db_path, "tasks"), "time_entries": table_rows(db_path, "time_entries")}


def gen_timer(out: Path, work: Path) -> None:
    spec = json.loads((INPUTS / "timer_scenarios.json").read_text(encoding="utf-8"))
    for scenario in spec["scenarios"]:
        db_dir = work / "timer" / scenario["name"]
        db_dir.mkdir(parents=True)
        result = run_timer_scenario(scenario, spec, db_dir / "timetracker.db")
        write_json(out / "expected/timer" / f"{scenario['name']}.json", result)


# --- Driver ----------------------------------------------------------------------------


def generate(out: Path) -> None:
    scenario = json.loads((INPUTS / "scenario.json").read_text(encoding="utf-8"))
    with tempfile.TemporaryDirectory(prefix="golden-work-") as tmp:
        work = Path(tmp)
        # Settings() and get_settings() read config/settings.yaml relative to the cwd.
        (work / "cwd/config").mkdir(parents=True)
        shutil.copy(ROOT / "config/settings.yaml", work / "cwd/config/settings.yaml")
        os.chdir(work / "cwd")
        install_ui_stubs()
        gen_calendar(out)
        gen_i18n(out)
        gen_settings(out, work)
        seed_dir = gen_seed(out, scenario)
        gen_db(out, scenario, work)
        gen_reports(out, scenario, seed_dir, work)
        gen_regulations(out, scenario, seed_dir, work)
        gen_history(out, scenario, seed_dir, work)
        gen_backup(out, scenario, seed_dir, work)
        gen_timer(out, work)
        os.chdir(ROOT)


def generated_files(base: Path) -> dict:
    files = {f"inputs/{name}": base / "inputs" / name for name in GENERATED_INPUTS if (base / "inputs" / name).exists()}
    files.update({p.relative_to(base).as_posix(): p for p in sorted((base / "expected").rglob("*")) if p.is_file()})
    return files


def comparable(path: Path) -> str:
    if path.suffix == ".sqlite":
        return sqlite_dump(path)
    return path.read_bytes().decode("utf-8")


def check() -> int:
    with tempfile.TemporaryDirectory(prefix="golden-check-") as tmp:
        fresh_root = Path(tmp)
        (fresh_root / "inputs").mkdir()
        generate(fresh_root)
        fresh, committed = generated_files(fresh_root), generated_files(GOLDEN)
        problems = 0
        for rel in sorted(set(fresh) | set(committed)):
            if rel not in committed:
                print(f"NEW (not committed): {rel}")
            elif rel not in fresh:
                print(f"STALE (no longer generated): {rel}")
            else:
                old, new = comparable(committed[rel]), comparable(fresh[rel])
                if old == new:
                    continue
                print(f"CHANGED: {rel}")
                diff = list(difflib.unified_diff(old.splitlines(), new.splitlines(), "committed", "generated", lineterm=""))
                print("\n".join(diff[:60]) + ("\n..." if len(diff) > 60 else ""))
            problems += 1
        print(f"golden check: {len(fresh)} files, {problems} differences")
        return 1 if problems else 0


def regenerate_in_place() -> int:
    shutil.rmtree(GOLDEN / "expected", ignore_errors=True)
    for name in GENERATED_INPUTS:
        (INPUTS / name).unlink(missing_ok=True)
    generate(GOLDEN)
    print(f"wrote {len(generated_files(GOLDEN))} files under {GOLDEN}")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true", help="diff a fresh generation against the committed files")
    args = parser.parse_args()
    return check() if args.check else regenerate_in_place()


if __name__ == "__main__":
    sys.exit(main())
