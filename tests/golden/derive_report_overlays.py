"""Write the overlay files of PR 7 under expected-rust/reports/.

The values follow DEVIATIONS.md ("Counting time per day", "History window", "Reports", and
quirks 1 to 6, 10, 12, 17, 19, 20). This script computes them from the seed database, the
preferences file, the report configuration, and the calendar fixture with Python's own
sqlite3, zoneinfo, decimal, and csv, independent of the Rust code they check. The Excel
overlays are written directly in the shape `generate.py` `xlsx_to_data` reads from a workbook.

    uv run --no-sync python tests/golden/derive_report_overlays.py           # write the files
    uv run --no-sync python tests/golden/derive_report_overlays.py --check   # exit 1 if a file differs

PyYAML reads config/matrix_report_example.yaml; nothing else outside the standard library.
"""

import csv
import io
import json
import sqlite3
import sys
from datetime import date, datetime, timedelta
from decimal import ROUND_HALF_UP, Decimal
from pathlib import Path

import yaml

GOLDEN = Path(__file__).resolve().parent
ROOT = GOLDEN.parent.parent
sys.path.insert(0, str(GOLDEN))
from derive_history_overlays import BERLIN, TIME_OFF, local, pieces, read_json  # noqa: E402
from derive_store_overlays import kind  # noqa: E402

I18N = {lang: read_json(f"expected-rust/i18n/{lang}.json") for lang in ("en", "de")}

# QLocale(English) and QLocale(German) as the Python matrix report formats dates.
DAYS = {"en": ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
        "de": ["Mo.", "Di.", "Mi.", "Do.", "Fr.", "Sa.", "So."]}
MONTHS = {"en": ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
          "de": ["Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.", "Dez."]}
WEEKDAY_KEYS = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
MONTH_KEYS = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"]
CREDIT_ORDER = ["sickness", "vacation", "time_off"]  # who gets the credit first
STATUS_KEY = {"sickness": "status.sickness", "vacation": "status.vacation", "time_off": "status.time_off"}


def tr(lang, key, **args):
    text = I18N[lang].get(key, key)
    return text.format(**args) if args else text


# --- numbers and dates ------------------------------------------------------------------


def qlocale(value, lang):
    """QLocale::toString(value, 'f', 1): the exact binary value rounded half away from zero,
    grouped by thousands, with a minus sign kept when a negative value rounds to zero."""
    digits = Decimal(abs(value)).quantize(Decimal("0.1"), rounding=ROUND_HALF_UP)
    text = f"{digits:,.1f}"
    if lang == "de":
        text = text.replace(",", "\0").replace(".", ",").replace("\0", ".")
    return ("-" if value < 0 else "") + text


def matrix_date(d, lang):
    day, month = DAYS[lang][d.weekday()], MONTHS[lang][d.month - 1]
    if lang == "de":
        return f"{day}, {d.day:02d}. {month} {d.year % 100:02d}"
    return f"{day}, {month} {d.day:02d}, {d.year % 100:02d}"


def excel_date(d, lang):
    """`%a, %d. %b` with names from the i18n tables (quirk 6)."""
    return (f"{tr(lang, 'weekday.short.' + WEEKDAY_KEYS[d.weekday()])}, {d.day:02d}. "
            f"{tr(lang, 'month.short.' + MONTH_KEYS[d.month - 1])}")


def hms(seconds):
    hours, rest = divmod(seconds, 3600)
    return f"{hours:02d}:{rest // 60:02d}:{rest % 60:02d}"


def hours(seconds):
    return seconds / 3600


# --- inputs -------------------------------------------------------------------------------


def database(path=GOLDEN / "inputs/seed.sqlite"):
    con = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    con.row_factory = sqlite3.Row
    try:
        tasks = [dict(t) for t in con.execute("SELECT * FROM tasks ORDER BY id")]
        entries = [dict(e) for e in con.execute("SELECT * FROM time_entries ORDER BY id")]
        profiles = {a["id"]: {"name": a["name"], "attributes": json.loads(a["attributes"])}
                    for a in con.execute("SELECT * FROM accounting WHERE is_active = 1")}
    finally:
        con.close()
    for t in tasks:
        t["kind"] = kind(t["name"])
        t["archived"] = not t["is_active"]
        t["profile"] = profiles.get(t["accounting_id"])
    return tasks, entries


def find_task(tasks, name):
    """Unicode case folding; an active task first, then the lowest id."""
    found = [t for t in tasks if t["name"].casefold() == name.casefold()]
    return min(found, key=lambda t: (t["archived"], t["id"]), default=None)


def german_date(value):
    return value if isinstance(value, date) else datetime.strptime(value, "%d.%m.%Y").date()


def options(config, tasks):
    excluded = {t["id"] for name in config.get("excluded_tasks", []) for t in tasks
                if t["name"].casefold() == name.casefold()}
    time_off = []
    for c in config.get("time_off_configs", []):
        task = find_task(tasks, c["task_name"])
        kind_ = task["kind"] if task and task["kind"] in TIME_OFF else "time_off"
        time_off.append({"name": c["task_name"], "kind": kind_, "seconds": round(c.get("daily_hours", 8.0) * 3600),
                         "days": [german_date(d) for d in c.get("days", [])]})
    return excluded, time_off


def period(text):
    if "-" in text:
        year, month = text.split("-")
    else:
        month, year = text.split(".")
    return int(year), int(month)


# --- the report model ---------------------------------------------------------------------


def profile_key(profile):
    return None if profile is None else (profile["name"], tuple(sorted(profile["attributes"].items())))


def build(year, month, lang, tasks, entries, prefs, holidays, now, excluded, time_off):
    first = date(year, month, 1)
    dates = [first + timedelta(days=i) for i in range(31) if (first + timedelta(days=i)).month == month]
    by_task = {t["id"]: t for t in tasks}

    # Seconds per task per day, from the day parts of every entry.
    seconds = {t["id"]: {d: 0 for d in dates} for t in tasks}
    parts = []
    for d in dates:
        for part_start, _end, _running, secs, e in pieces(d, entries, now):
            seconds[e["task_id"]][d] += secs
            parts.append((d, part_start, secs, e))
    in_month = {tid: sum(per_day.values()) for tid, per_day in seconds.items()}

    def bucket(t):
        if t["id"] in excluded or t["kind"] == "pause":
            return "not_counted"
        return "time_off" if t["kind"] in TIME_OFF else "work"

    days = []
    for d in dates:
        work = sum(seconds[t["id"]][d] for t in tasks if bucket(t) == "work")
        off = {k: sum(seconds[t["id"]][d] for t in tasks if bucket(t) == "time_off" and t["kind"] == k)
               for k in CREDIT_ORDER}
        for c in time_off:
            if d in c["days"]:
                off[c["kind"]] += c["seconds"]
        weekend = prefs["respect_weekends"] and d.weekday() >= 5
        holiday = holidays.get(d.isoformat())
        working = not weekend and not (prefs["respect_holidays"] and holiday)
        target = round(prefs["work_hours_per_day"] * 3600) if working else 0
        left, credited = target, {}
        for k in CREDIT_ORDER:
            credited[k] = min(off[k], left)
            left -= credited[k]
        days.append({"date": d, "work": work, "off": off, "credited": credited, "target": target,
                     "holiday": holiday[lang] if holiday else None,
                     "is_holiday": holiday is not None, "is_weekend": d.weekday() >= 5})

    def listed(t):
        return not t["archived"] or in_month[t["id"]] > 0

    def rows_by_profile(which):
        rows = {}
        for t in tasks:
            if bucket(t) != which or not listed(t):
                continue
            row = rows.setdefault(profile_key(t["profile"]), {"names": set(), "profile": t["profile"],
                                                              "cells": [0] * len(dates)})
            row["names"].add(t["name"])
            row["cells"] = [a + seconds[t["id"]][d] for a, d in zip(row["cells"], dates)]
        with_profile = sorted((r for k, r in rows.items() if k is not None), key=lambda r: r["profile"]["name"])
        return with_profile + [r for k, r in rows.items() if k is None]

    counted = rows_by_profile("work")
    off_names = {t["name"] for t in tasks if bucket(t) == "time_off" and listed(t)} | {c["name"] for c in time_off}
    counted.append({"names": off_names, "profile": None, "cells": [sum(day["credited"].values()) for day in days]})
    not_counted = rows_by_profile("not_counted")
    for row in counted + not_counted:
        row["names"] = ", ".join(sorted(row["names"]))
    counted = [r for r in counted if sum(r["cells"]) > 0]
    not_counted = [r for r in not_counted if sum(r["cells"]) > 0]

    # Dashboard slices: the lowest task id with time first, configured time off after.
    order = {}
    for t in tasks:
        if bucket(t) == "not_counted" or in_month[t["id"]] <= 0:
            continue
        if bucket(t) == "work":
            label = t["profile"]["name"] if t["profile"] else tr(lang, "report.dashboard.no_accounting")
        else:
            label = tr(lang, STATUS_KEY[t["kind"]])
        order.setdefault(label, None)
    for k in ["vacation", "sickness", "time_off"]:
        if any(c["kind"] == k for c in time_off):
            order.setdefault(tr(lang, STATUS_KEY[k]), None)
    values = dict.fromkeys(order, 0)
    for d_index, day in enumerate(days):
        for t in tasks:
            if bucket(t) == "work":
                label = t["profile"]["name"] if t["profile"] else tr(lang, "report.dashboard.no_accounting")
                values[label] = values.get(label, 0) + seconds[t["id"]][day["date"]]
        for k in CREDIT_ORDER:
            if day["credited"][k]:
                values[tr(lang, STATUS_KEY[k])] = values.get(tr(lang, STATUS_KEY[k]), 0) + day["credited"][k]
    slices = [(label, values[label]) for label in order if values[label] > 0]

    lines = []
    for t in tasks:
        if t["id"] in excluded or in_month[t["id"]] <= 0:
            continue
        own = sorted((p for p in parts if p[3]["task_id"] == t["id"]), key=lambda p: (p[1], p[3]["id"]), reverse=True)
        for d, part_start, secs, e in own:
            lines.append({"task": t, "start": part_start.astimezone(BERLIN).strftime("%Y-%m-%d %H:%M:%S"),
                          "seconds": secs, "notes": e["notes"] or ""})

    return {"year": year, "month": month, "lang": lang, "dates": dates, "days": days, "counted": counted,
            "not_counted": not_counted, "slices": slices, "lines": lines,
            "time_off_series": any(day["credited"]["time_off"] for day in days), "by_task": by_task}


def total(day):
    return day["work"] + sum(day["credited"].values())


def day_info(day, lang):
    """The holiday, else the credited time off of most weight; uncredited time off flagged."""
    kinds = [k for k in CREDIT_ORDER if day["off"][k] > 0]
    flag = tr(lang, "report.time_off_not_counted", status=tr(lang, STATUS_KEY[kinds[0]])) if kinds else None
    if day["is_holiday"]:
        text = f"{tr(lang, 'status.holiday')}: {day['holiday']}"
        return f"{text} ({flag})" if flag and day["target"] == 0 else text
    if kinds and day["target"] > 0:
        return tr(lang, STATUS_KEY[kinds[0]])
    return flag or ""


def credited_kind(day):
    return next((k for k in CREDIT_ORDER if day["credited"][k] > 0), None)


# --- matrix CSV ---------------------------------------------------------------------------


def matrix_csv(r, prefs):
    lang, cols = r["lang"], prefs["accounting_columns"]
    out = io.StringIO()
    w = csv.writer(out, delimiter=";", lineterminator="\n")
    num = lambda seconds: qlocale(hours(seconds), lang)  # noqa: E731
    header = [tr(lang, "report.col_task"), tr(lang, "report.col_profile"), *cols, tr(lang, "report.col_total")]
    header += [matrix_date(d, lang) for d in r["dates"]]
    w.writerow(header)
    w.writerow([tr(lang, "report.row_info"), *[""] * (len(cols) + 2), *[day_info(day, lang) for day in r["days"]]])

    def write_rows(rows):
        for row in rows:
            profile = row["profile"] or {"name": "", "attributes": {}}
            w.writerow([row["names"], profile["name"], *[profile["attributes"].get(c, "") for c in cols],
                        num(sum(row["cells"])), *[num(s) if s > 0 else "" for s in row["cells"]]])

    write_rows(r["counted"])
    padding = [""] * (1 + len(cols))
    w.writerow([])
    totals = [total(day) for day in r["days"]]
    w.writerow([tr(lang, "report.row_total"), *padding, num(sum(totals)), *[num(s) if s > 0 else "" for s in totals]])
    targets = [day["target"] for day in r["days"]]
    w.writerow([tr(lang, "report.row_target"), *padding, num(sum(targets)), *[num(s) for s in targets]])
    overtime = [t - g for t, g in zip(totals, targets)]
    w.writerow([tr(lang, "report.row_overtime"), *padding, num(sum(overtime)), *[num(s) for s in overtime]])
    if prefs["enable_german_compliance"]:
        limit = round(prefs["max_daily_hours"] * 3600)
        notes = [f"> {prefs['max_daily_hours']}h!" if day["work"] > limit else "" for day in r["days"]]
        if any(notes):
            w.writerow([tr(lang, "report.row_compliance"), *padding, "", *notes])
    if r["not_counted"]:
        w.writerow([])
        w.writerow([])
        w.writerow([tr(lang, "report.not_counted_title")])
        w.writerow([])
        w.writerow(header)
        write_rows(r["not_counted"])
    return out.getvalue()


# --- detailed CSV -------------------------------------------------------------------------


def detailed_csv(r, prefs):
    cols = prefs["accounting_columns"]
    header = ["Accounting Profile", *cols, "Task", "Start Date", "Duration", "Hours", "Notes"]
    minimal, quoted = io.StringIO(), io.StringIO()
    csv.writer(minimal, lineterminator="\n").writerow(header)
    every = csv.writer(quoted, quoting=csv.QUOTE_ALL, lineterminator="\n")
    for line in r["lines"]:
        profile = line["task"]["profile"] or {"name": "", "attributes": {}}
        every.writerow([profile["name"], *[profile["attributes"].get(c, "") for c in cols], line["task"]["name"],
                        line["start"], hms(line["seconds"]), repr(round(hours(line["seconds"]), 2)), line["notes"]])
    total_row = [""] * len(header)
    total_row[0] = "Total"
    total_row[header.index("Hours")] = repr(round(hours(sum(line["seconds"] for line in r["lines"])), 2))
    tail = io.StringIO()
    csv.writer(tail, lineterminator="\n").writerow(total_row)
    return minimal.getvalue() + quoted.getvalue() + tail.getvalue().removesuffix("\n")


# --- Excel, in the xlsx_to_data shape -----------------------------------------------------

WIDTH_PAD = 0.7109375  # what a set_column width becomes in the file
HEADER = {"bold": True, "fill": "FF4472C4", "font_color": "FFFFFFFF"}
HEADER_WEEKEND = {"bold": True, "fill": "FFE0E0E0", "font_color": "FF333333"}
HEADER_HOLIDAY = {"bold": True, "fill": "FF1976D2", "font_color": "FFFFFFFF"}
INFO_FILLS = {"normal": "FFE2EFDA", "weekend": "FFF5F5F5", "holiday": "FFBBDEFB",
              "vacation": "FFC8E6C9", "time_off": "FFC8E6C9", "sickness": "FFFFCDD2"}
NUM = {"num_format": "0.0"}
FOOTER_FILLS = {"total": "FFFFF2CC", "target": "FFDDEBF7", "overtime": "FFFCE4D6"}


def column_letter(col):
    letters = ""
    col += 1
    while col:
        col, rest = divmod(col - 1, 26)
        letters = chr(65 + rest) + letters
    return letters


def ref(row, col):
    return f"{column_letter(col)}{row + 1}"


def day_type(day):
    return "holiday" if day["is_holiday"] else "weekend" if day["is_weekend"] else "normal"


def data_sheet(r, prefs):
    lang, cols, dates, days = r["lang"], prefs["accounting_columns"], r["dates"], r["days"]
    cells = {}

    def put(row, col, value, style):
        cells[ref(row, col)] = {"value": None if value == "" else value, **style}

    first_date = len(cols) + 3
    headers = [tr(lang, "report.col_task"), tr(lang, "report.col_profile"), *cols, tr(lang, "report.col_total")]
    headers += [excel_date(d, lang) for d in dates]

    def header_row(row):
        for col, text in enumerate(headers):
            kind_ = day_type(days[col - first_date]) if col >= first_date else "normal"
            put(row, col, text, {"normal": HEADER, "weekend": HEADER_WEEKEND, "holiday": HEADER_HOLIDAY}[kind_])

    def hours_cell(row, col, seconds, day):
        fill = {"normal": {}, "weekend": {"fill": "FFF5F5F5"}, "holiday": {"fill": "FFBBDEFB"}}[day_type(day)]
        put(row, col, hours(seconds) if seconds > 0 else "", {**fill, **(NUM if seconds > 0 else {})})

    def task_rows(row, rows):
        for item in rows:
            row += 1
            profile = item["profile"] or {"name": "", "attributes": {}}
            put(row, 0, item["names"], {})
            put(row, 1, profile["name"], {})
            for i, c in enumerate(cols):
                put(row, 2 + i, profile["attributes"].get(c, ""), {})
            put(row, 2 + len(cols), hours(sum(item["cells"])), NUM)
            for i, seconds in enumerate(item["cells"]):
                hours_cell(row, first_date + i, seconds, days[i])
        return row

    header_row(0)
    put(1, 0, tr(lang, "report.row_info"), {"bold": True, "fill": INFO_FILLS["normal"]})
    for col in range(1, len(cols) + 3):
        put(1, col, "", {"fill": INFO_FILLS["normal"], "font_size": 9.0})
    for i, day in enumerate(days):
        look = day_type(day) if day["is_holiday"] else credited_kind(day) or day_type(day)
        put(1, first_date + i, day_info(day, lang), {"fill": INFO_FILLS[look], "font_size": 9.0})
    row = task_rows(1, r["counted"])

    totals = [total(day) for day in days]
    targets = [day["target"] for day in days]
    footer = [("total", "report.row_total", totals, False),
              ("target", "report.row_target", targets, True),
              ("overtime", "report.row_overtime", [t - g for t, g in zip(totals, targets)], True)]
    row += 1
    for name, key, values, zeros in footer:
        row += 1
        put(row, 0, tr(lang, key), {"bold": True, "fill": FOOTER_FILLS["total"]})
        for col in range(1, len(cols) + 2):
            put(row, col, "", {"fill": FOOTER_FILLS[name], **NUM})
        put(row, len(cols) + 2, hours(sum(values)), {"fill": FOOTER_FILLS[name], **NUM})
        for i, seconds in enumerate(values):
            fill = {"normal": FOOTER_FILLS[name], "weekend": "FFE0E0E0", "holiday": "FFBBDEFB"}[day_type(days[i])]
            put(row, first_date + i, hours(seconds) if zeros or seconds > 0 else "", {"fill": fill, **NUM})
    if r["not_counted"]:
        row += 3
        put(row, 0, tr(lang, "report.not_counted_title"), HEADER)
        row += 1
        header_row(row)
        task_rows(row, r["not_counted"])

    # Python's set_column(2, 1 + len(cols), 15) with no columns: xlsxwriter swapped the
    # empty range to (1, 2), so the profile column ended 15 wide.
    widths = [(1, 1, 30), (2, 2, 20 if cols else 15)]
    if cols:
        widths.append((3, 2 + len(cols), 15))
    widths += [(3 + len(cols), 3 + len(cols), 10), (first_date + 1, first_date + len(dates), 12)]
    return {"name": "Data", "state": "visible", "show_gridlines": True,
            "columns": [{"min": a, "max": b, "width": w + WIDTH_PAD} for a, b, w in widths],
            "merged": [], "cells": cells, "charts": []}


def dashboard_sheets(r):
    lang, days = r["lang"], r["days"]
    grand = sum(total(day) for day in days)
    worked_days = sum(1 for day in days if total(day) > 0) or 1
    title = {"bold": True, "font_color": "FF203764", "font_size": 20.0}
    card = {"align": "center", "bold": True, "fill": "FFF2F2F2", "font_color": "FF666666"}
    value = {"align": "center", "bold": True, "fill": "FFFFFFFF", "font_color": "FF203764", "font_size": 18.0,
             "num_format": "#,##0.0"}
    cells = {"B2": {"value": tr(lang, "report.dashboard.title", period=f"{r['month']:02d}.{r['year']}"), **title}}
    cells.update({f"{c}2": {"value": None, **title} for c in "CDEFGH"})
    cells.update({"B4": {"value": tr(lang, "report.dashboard.total_hours"), **card}, "C4": {"value": None, **card},
                  "B5": {"value": hours(grand), **value}, "C5": {"value": None, **value},
                  "E4": {"value": tr(lang, "report.dashboard.avg_hours_day"), **card}, "F4": {"value": None, **card},
                  "E5": {"value": hours(grand) / worked_days, **value}, "F5": {"value": None, **value}})

    hidden = {"A1": {"value": tr(lang, "report.dashboard.category")}, "B1": {"value": tr(lang, "report.dashboard.hours")}}
    slice_total = sum(seconds for _, seconds in r["slices"])
    for i, (label, seconds) in enumerate(r["slices"], start=2):
        hidden[f"A{i}"] = {"value": f"{label} ({seconds / slice_total * 100:.2f}%)"}
        hidden[f"B{i}"] = {"value": round(hours(seconds), 2)}
    series_keys = ["work", "vacation", "sickness"] + (["time_off"] if r["time_off_series"] else [])
    for col, key in zip("DEFGH", ["report.dashboard.day"] + [f"report.dashboard.legend.{k}" for k in series_keys]):
        hidden[f"{col}1"] = {"value": tr(lang, key)}
    for i, day in enumerate(days, start=2):
        hidden[f"D{i}"] = {"value": f"{tr(lang, 'weekday.short.' + WEEKDAY_KEYS[day['date'].weekday()])}\n{day['date'].day}"}
        values = [day["work"]] + [day["credited"][k] for k in series_keys[1:]]
        for col, seconds in zip("EFGH", values):
            hidden[f"{col}{i}"] = {"value": round(hours(seconds), 2)}

    n, m = len(r["slices"]), len(days)
    colors = {"work": "4472C4", "vacation": "4CAF50", "sickness": "C62828", "time_off": None}
    point_fills = {}
    for i, (label, _) in enumerate(r["slices"]):
        if label == tr(lang, "status.vacation"):
            point_fills[str(i)] = "4CAF50"
        elif label == tr(lang, "status.sickness"):
            point_fills[str(i)] = "C62828"
    donut = {"anchor": {"col": 1, "row": 7}, "title": tr(lang, "report.dashboard.work_distribution"),
             "plots": [{"type": "doughnutChart", "grouping": None, "series": [{
                 "name": tr(lang, "report.dashboard.hours_by_category"),
                 "categories": f"Hidden_Chart_Data!$A$2:$A${n + 1}", "values": f"Hidden_Chart_Data!$B$2:$B${n + 1}",
                 "fill": None, "point_fills": point_fills}]}]}
    bars = {"anchor": {"col": 1, "row": 27}, "title": tr(lang, "report.dashboard.daily_trend"),
            "plots": [{"type": "barChart", "grouping": "stacked", "series": [{
                "name": tr(lang, f"report.dashboard.legend.{k}"),
                "categories": f"Hidden_Chart_Data!$D$2:$D${m + 1}",
                "values": f"Hidden_Chart_Data!${col}$2:${col}${m + 1}",
                "fill": colors[k], "point_fills": {}} for k, col in zip(series_keys, "EFGH")]}]}
    dash_widths = [(1, 1, 2), (2, 3, 16), (4, 4, 4), (5, 6, 16), (7, 7, 4), (8, 8, 20)]
    dashboard = {"name": "Dashboard", "state": "visible", "show_gridlines": False,
                 "columns": [{"min": a, "max": b, "width": w + WIDTH_PAD} for a, b, w in dash_widths],
                 "merged": ["B2:H2", "B4:C4", "B5:C5", "E4:F4", "E5:F5"], "cells": cells,
                 "charts": [donut, bars] if n else [bars]}  # an Excel chart needs a series
    chart_data = {"name": "Hidden_Chart_Data", "state": "hidden", "show_gridlines": True, "columns": [],
                  "merged": [], "cells": hidden, "charts": []}
    return [dashboard, chart_data]


def excel(r, prefs):
    return {"sheets": [data_sheet(r, prefs), *dashboard_sheets(r)]}


# --- files --------------------------------------------------------------------------------


def report_overlays():
    tasks, entries = database()
    prefs = read_json("inputs/user_prefs.json")
    holidays = {h["date"]: {"en": h["name_en"], "de": h["name_de"]}
                for h in read_json(f"expected/calendar/{prefs['german_state']}.json")["holidays"]}
    scenario = read_json("inputs/scenario.json")
    now = local(scenario["now"])
    excluded, time_off = options(scenario["report"], tasks)
    out = {}
    for month_text in scenario["report"]["months"]:
        year, month = period(month_text)
        plain = build(year, month, "en", tasks, entries, prefs, holidays, now, set(), [])
        out[f"reports/detailed/{month_text}.csv"] = detailed_csv(plain, prefs)
        for lang in scenario["report"]["languages"]:
            r = build(year, month, lang, tasks, entries, prefs, holidays, now, excluded, time_off)
            out[f"reports/matrix/{month_text}.{lang}.csv"] = matrix_csv(r, prefs)
            out[f"reports/excel/{month_text}.{lang}.json"] = text(excel(r, prefs))
    example = yaml.safe_load((ROOT / "config/matrix_report_example.yaml").read_text(encoding="utf-8"))
    excluded, time_off = options(example, tasks)
    year, month = period(example["period"])
    r = build(year, month, "en", tasks, entries, prefs, holidays, now, excluded, time_off)
    out["reports/matrix/matrix_report_example.en.csv"] = matrix_csv(r, prefs)
    return out


def text(data):
    return json.dumps(data, indent=1, sort_keys=True, ensure_ascii=False) + "\n"


def main():
    check = "--check" in sys.argv[1:]
    differ = []
    for rel, content in report_overlays().items():
        path = GOLDEN / "expected-rust" / rel
        if check:
            if not path.is_file() or path.read_text(encoding="utf-8") != content:
                differ.append(rel)
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            with open(path, "w", encoding="utf-8", newline="") as f:
                f.write(content)
    for rel in differ:
        print(f"differs: expected-rust/{rel}")
    return 1 if differ else 0


if __name__ == "__main__":
    sys.exit(main())
