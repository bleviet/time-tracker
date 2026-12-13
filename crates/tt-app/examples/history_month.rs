//! Prints what the history window shows for each day of a month, as the `regulations/`
//! fixtures write it, so a run on any database can be compared with the Python window or
//! with `tests/golden/derive_history_overlays.py`. Opens the database through the store,
//! which migrates it in place: pass a copy.
//!
//! cargo run -p tt-app --example history_month -- <db copy> <user_prefs.json> <YYYY-MM> <now, local YYYY-MM-DDTHH:MM:SS>

use chrono::{NaiveDate, NaiveDateTime};
use serde_json::{Map, Value, json};
use tt_app::history::{Model, context, day_panel, month_grid};
use tt_core::i18n::Lang;
use tt_core::model::local_to_utc;
use tt_store::{LEGACY_ZONE, Store, prefs};

type Error = Box<dyn std::error::Error>;

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [db, prefs_file, month, now] = args.as_slice() else {
        return Err("usage: history_month <db copy> <user_prefs.json> <YYYY-MM> <now>".into());
    };
    let first = NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d")?;
    let now = NaiveDateTime::parse_from_str(now, "%Y-%m-%dT%H:%M:%S")?;
    let store = Store::open(db)?;
    let prefs = prefs::load(prefs_file.as_ref(), None)?.prefs;
    let ctx = context(
        &prefs,
        LEGACY_ZONE,
        local_to_utc(now, LEGACY_ZONE),
        Lang::En,
    );
    let today = now.date();
    let model = Model::open(first, &store, &ctx)?;
    let grid = month_grid(model.first(), model.views(), today);
    let mut days = Map::new();
    for view in model.views() {
        let panel = day_panel(view, Lang::En);
        let cell = grid
            .iter()
            .find(|c| c.date == view.date)
            .ok_or("a day of the month is missing from the grid")?;
        days.insert(
            view.date.to_string(),
            json!({
                "weekday": panel.title.get(..3).unwrap_or_default(),
                "status": cell.status.code(),
                "holiday": cell.holiday,
                "entries": panel.rows.iter()
                    .map(|r| json!([r.task, r.start, r.end, r.duration, r.notes]))
                    .collect::<Vec<_>>(),
                "summary": panel.summary,
                "total": panel.total,
                "overtime": panel.overtime,
                "limit_exceeded": panel.over_limit,
                "violations": panel.warnings,
                "warning_mark": cell.warning,
            }),
        );
    }
    println!("{}", serde_json::to_string_pretty(&Value::Object(days))?);
    Ok(())
}
