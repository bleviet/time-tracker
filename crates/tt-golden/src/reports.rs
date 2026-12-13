//! `reports/`: the matrix CSV, the detailed CSV, and the Excel workbook of the seed database,
//! with the report configuration of `scenario.json`, as `generate.py` `gen_reports` ran them.
//! The Excel workbook is compared through [`crate::xlsx::xlsx_to_data`].

use tt_core::i18n::Lang;
use tt_core::model::Preferences;
use tt_core::reports::{
    ReportConfig, ReportData, ReportInput, ReportOptions, YearMonth, detailed_csv, excel,
    matrix_csv,
};
use tt_store::{LEGACY_ZONE, ReportRows, Store, prefs, read_report_config};

use crate::Check;
use crate::scratch::Scratch;
use crate::seed::Seed;
use crate::xlsx::xlsx_to_data;

pub fn check(check: &mut Check) {
    let golden = check.golden();
    let scratch = Scratch::new("reports");
    let seed = Seed::open(golden, &scratch);
    let prefs = prefs::load(&golden.input("user_prefs.json"), None)
        .expect("user_prefs.json loads")
        .prefs;
    let scenario: serde_json::Value = serde_json::from_slice(
        &std::fs::read(golden.input("scenario.json")).expect("scenario.json reads"),
    )
    .expect("scenario.json parses");
    let scenario: ReportConfig =
        serde_json::from_value(scenario["report"].clone()).expect("the report configuration");
    let example = read_report_config(&golden.repo_file("config/matrix_report_example.yaml"))
        .expect("config/matrix_report_example.yaml reads");
    let report = Report {
        store: &seed.store,
        prefs: &prefs,
        now: seed.context.now,
    };

    for fixture in golden.fixtures("reports") {
        let rel = fixture.rel.as_str();
        let (folder, name) = rel
            .strip_prefix("reports/")
            .and_then(|rest| rest.split_once('/'))
            .unwrap_or_else(|| panic!("{rel} is not reports/<kind>/<file>"));
        let (stem, extension) = name.rsplit_once('.').expect("a file extension");
        let (period, lang) = stem.split_once('.').unwrap_or((stem, "en"));
        let lang = Lang::from_code(lang);
        match (folder, extension) {
            ("matrix", "csv") if period == "matrix_report_example" => {
                let month = example.period.expect("the example names its period");
                let data = report.build(month, lang, &example);
                check.output(rel, matrix_csv(&data).as_bytes());
            }
            ("matrix", "csv") => {
                let data = report.build(month(period), lang, &scenario);
                check.output(rel, matrix_csv(&data).as_bytes());
            }
            ("excel", "json") => {
                let data = report.build(month(period), lang, &scenario);
                let workbook = excel(&data).expect("the workbook writes");
                check.value(rel, &xlsx_to_data(&workbook).expect("the workbook reads"));
            }
            // The Python detailed report took no configuration.
            ("detailed", "csv") => {
                let data = report.build(month(period), lang, &ReportConfig::default());
                check.output(rel, detailed_csv(&data).as_bytes());
            }
            _ => panic!("{rel}: no report writes this file"),
        }
    }
}

fn month(text: &str) -> YearMonth {
    text.parse().unwrap_or_else(|e| panic!("{e}"))
}

struct Report<'a> {
    store: &'a Store,
    prefs: &'a Preferences,
    now: chrono::DateTime<chrono::Utc>,
}

impl Report<'_> {
    fn build(&self, period: YearMonth, lang: Lang, config: &ReportConfig) -> ReportData {
        let ReportRows {
            tasks,
            entries,
            accountings,
        } = self
            .store
            .report_rows(period, LEGACY_ZONE)
            .expect("the seed reads");
        let options: ReportOptions = config.options(&tasks);
        ReportData::build(&ReportInput {
            period,
            tasks: &tasks,
            entries: &entries,
            accountings: &accountings,
            prefs: self.prefs,
            options: &options,
            zone: LEGACY_ZONE,
            now: self.now,
            lang,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tt_core::reports::ReportOptions;

    /// The seed has two account columns, so this case is not in the fixtures.
    #[test]
    fn without_account_columns_the_profile_column_is_15_wide() {
        let prefs = Preferences::default();
        assert!(prefs.accounting_columns.is_empty());
        let data = ReportData::build(&ReportInput {
            period: YearMonth::new(2026, 4).unwrap(),
            tasks: &[],
            entries: &[],
            accountings: &[],
            prefs: &prefs,
            options: &ReportOptions::default(),
            zone: LEGACY_ZONE,
            now: chrono::DateTime::from_timestamp(1_780_000_000, 0).unwrap(),
            lang: Lang::En,
        });
        let book = xlsx_to_data(&excel(&data).unwrap()).unwrap();
        let widths: Vec<(u64, u64, f64)> = book["sheets"][0]["columns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                let n = |k: &str| c[k].as_u64().unwrap();
                (n("min"), n("max"), c["width"].as_f64().unwrap())
            })
            .collect();
        assert_eq!(
            widths,
            [
                (1, 1, 30.7109375),
                (2, 2, 15.7109375),
                (3, 3, 10.7109375),
                (4, 33, 12.7109375)
            ]
        );
    }
}
