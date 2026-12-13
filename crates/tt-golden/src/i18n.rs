use serde_json::{Map, Value};
use tt_core::i18n::{Lang, tr};

use crate::Check;

/// Every key of each fixture table looks up to the same text through `tr`.
pub fn check(check: &mut Check) {
    for lang in Lang::ALL {
        let rel = format!("i18n/{}.json", lang.code());
        let expected = check
            .golden()
            .fixture(&rel)
            .map_or(Value::Null, |f| f.json());
        let actual: Map<String, Value> = expected
            .as_object()
            .into_iter()
            .flatten()
            .map(|(key, _)| (key.clone(), Value::from(tr(lang, key))))
            .collect();
        check.value(&rel, &Value::Object(actual));
    }
}
