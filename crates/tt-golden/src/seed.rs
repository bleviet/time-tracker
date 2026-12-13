//! The seed database as the history window sees it in the fixtures: a migrated copy of
//! `seed.sqlite`, its `user_prefs.json`, English, and the frozen clock of `scenario.json`.

use std::path::PathBuf;

use chrono::{DateTime, NaiveDateTime, Utc};
use tt_core::history::HistoryContext;
use tt_core::i18n::Lang;
use tt_core::model::local_to_utc;
use tt_core::regulations::WorkRules;
use tt_store::{LEGACY_ZONE, Store, prefs};

use crate::Golden;
use crate::scratch::Scratch;

pub(crate) struct Seed {
    pub path: PathBuf,
    pub store: Store,
    pub context: HistoryContext,
}

impl Seed {
    pub(crate) fn open(golden: &Golden, scratch: &Scratch) -> Seed {
        let path = scratch.copy(&golden.input("seed.sqlite"));
        let store = Store::open(&path).expect("seed.sqlite opens");
        let prefs = prefs::load(&golden.input("user_prefs.json"), None)
            .expect("user_prefs.json loads")
            .prefs;
        Seed {
            path,
            store,
            context: HistoryContext {
                zone: LEGACY_ZONE,
                now: now(golden),
                rules: WorkRules::from_prefs(&prefs),
                lang: Lang::En,
            },
        }
    }
}

/// `scenario.json` `now`: Berlin wall-clock time.
pub(crate) fn now(golden: &Golden) -> DateTime<Utc> {
    let scenario: serde_json::Value = serde_json::from_slice(
        &std::fs::read(golden.input("scenario.json")).expect("scenario.json reads"),
    )
    .expect("scenario.json parses");
    let text = scenario["now"].as_str().expect("scenario.json has now");
    let local = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S").expect("now is ISO");
    local_to_utc(local, LEGACY_ZONE)
}

/// The frozen clock as the Python app's `datetime.now()` showed it.
pub(crate) fn local_now_text(ctx: &HistoryContext) -> String {
    ctx.now
        .with_timezone(&ctx.zone)
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string()
}
