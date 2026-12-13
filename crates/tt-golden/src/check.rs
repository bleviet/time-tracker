use std::collections::BTreeSet;
use std::fmt;

use serde_json::Value;

use crate::compare::{bytes_diff, json_diff};
use crate::fixture::{Golden, Origin};

/// How `tests/golden/README.md` "How to compare" says to compare a fixture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// CSV, text, and backup files: app output, compared byte for byte.
    Bytes,
    /// Other JSON: compared as parsed values, floats within a relative 1e-9.
    Json,
}

impl Rule {
    pub fn for_fixture(rel: &str) -> Rule {
        let backup_file = rel.starts_with("backup/timetracker_backup_");
        if rel.ends_with(".json") && !backup_file {
            Rule::Json
        } else {
            Rule::Bytes
        }
    }
}

/// A fixture the Rust result does not match.
#[derive(Clone, Debug)]
pub struct Mismatch {
    pub rel: String,
    /// `None` when no fixture exists at `rel`.
    pub origin: Option<Origin>,
    pub lines: Vec<String>,
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.origin {
            Some(origin) => writeln!(f, "FAIL {} (from {origin})", self.rel)?,
            None => writeln!(f, "FAIL {}", self.rel)?,
        }
        self.lines
            .iter()
            .try_for_each(|line| writeln!(f, "    {line}"))
    }
}

/// Collects the comparisons one category makes.
pub struct Check<'g> {
    golden: &'g Golden,
    pub(crate) checked: BTreeSet<String>,
    pub(crate) mismatches: Vec<Mismatch>,
}

impl<'g> Check<'g> {
    pub fn new(golden: &'g Golden) -> Check<'g> {
        Check {
            golden,
            checked: BTreeSet::new(),
            mismatches: Vec::new(),
        }
    }

    pub fn golden(&self) -> &'g Golden {
        self.golden
    }

    /// Compares what the Rust code writes for fixture `rel`, by that fixture's [`Rule`].
    pub fn output(&mut self, rel: &str, actual: &[u8]) {
        self.compare(rel, |rule, expected| match rule {
            Rule::Bytes if expected == actual => Vec::new(),
            Rule::Bytes => bytes_diff(&expected, actual),
            Rule::Json => match serde_json::from_slice::<Value>(actual) {
                Ok(actual) => json_diff(&parse(&expected), &actual),
                Err(e) => vec![format!("the Rust output is not JSON: {e}")],
            },
        });
    }

    /// Compares a JSON-shaped Rust result with fixture `rel`.
    pub fn value(&mut self, rel: &str, actual: &Value) {
        self.compare(rel, |rule, expected| match rule {
            Rule::Json => json_diff(&parse(&expected), actual),
            Rule::Bytes => vec![
                "this fixture is compared as bytes: pass the written bytes to Check::output"
                    .to_owned(),
            ],
        });
    }

    fn compare(&mut self, rel: &str, diff: impl FnOnce(Rule, Vec<u8>) -> Vec<String>) {
        self.checked.insert(rel.to_owned());
        let (origin, lines) = match self.golden.fixture(rel) {
            Some(fixture) => (
                Some(fixture.origin),
                diff(Rule::for_fixture(rel), fixture.bytes()),
            ),
            None => (
                None,
                vec!["no such fixture in expected/ or expected-rust/".to_owned()],
            ),
        };
        if !lines.is_empty() {
            self.mismatches.push(Mismatch {
                rel: rel.to_owned(),
                origin,
                lines,
            });
        }
    }
}

fn parse(expected: &[u8]) -> Value {
    serde_json::from_slice(expected).unwrap_or_else(|e| panic!("fixture is not JSON: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::tests::Tree;
    use serde_json::json;

    #[test]
    fn rule_follows_the_readme() {
        assert_eq!(
            Rule::for_fixture("reports/matrix/2026-03.en.csv"),
            Rule::Bytes
        );
        assert_eq!(
            Rule::for_fixture("reports/detailed/2026-03.csv"),
            Rule::Bytes
        );
        assert_eq!(
            Rule::for_fixture("backup/timetracker_backup_2026-10-30_170000.json"),
            Rule::Bytes
        );
        assert_eq!(
            Rule::for_fixture("backup/restore_into_seed.json"),
            Rule::Json
        );
        assert_eq!(
            Rule::for_fixture("reports/excel/2026-03.de.json"),
            Rule::Json
        );
    }

    #[test]
    fn json_fixture_ignores_formatting() {
        let tree = Tree::new("check-json");
        tree.write(
            "expected/settings/a.json",
            "{\n \"x\": 1.5,\n \"y\": [1]\n}\n",
        );
        let golden = tree.golden();
        let mut check = Check::new(&golden);
        check.output("settings/a.json", br#"{"y":[1],"x":1.5}"#);
        check.value("settings/a.json", &json!({"x": 1.5, "y": [1]}));
        assert!(check.mismatches.is_empty(), "{:?}", check.mismatches);
        check.value("settings/a.json", &json!({"x": 1.5, "y": [2]}));
        assert_eq!(check.mismatches[0].lines, ["/y/0: expected 1, got 2"]);
    }

    #[test]
    fn byte_fixture_catches_formatting() {
        let tree = Tree::new("check-bytes");
        tree.write(
            "expected/backup/timetracker_backup_x.json",
            "{\n \"a\": 1\n}\n",
        );
        let golden = tree.golden();
        let mut check = Check::new(&golden);
        check.output("backup/timetracker_backup_x.json", b"{\"a\": 1}\n");
        assert_eq!(check.mismatches.len(), 1);
        assert_eq!(check.mismatches[0].origin, Some(Origin::Python));
        check.value("backup/timetracker_backup_x.json", &json!({"a": 1}));
        assert_eq!(check.mismatches.len(), 2);
    }

    #[test]
    fn overlay_is_the_expected_value() {
        let tree = Tree::new("check-overlay");
        tree.write("expected/reports/a.csv", "old\n")
            .write("expected-rust/reports/a.csv", "new\n");
        let golden = tree.golden();
        let mut check = Check::new(&golden);
        check.output("reports/a.csv", b"new\n");
        assert!(check.mismatches.is_empty());
        check.output("reports/a.csv", b"old\n");
        let mismatch = &check.mismatches[0];
        assert_eq!(mismatch.origin, Some(Origin::Overlay));
        assert!(
            mismatch
                .to_string()
                .starts_with("FAIL reports/a.csv (from expected-rust/)\n")
        );
        assert!(
            mismatch.lines.contains(&"-new".to_owned())
                && mismatch.lines.contains(&"+old".to_owned())
        );
    }

    #[test]
    fn missing_fixture_is_a_mismatch() {
        let tree = Tree::new("check-missing");
        let golden = tree.golden();
        let mut check = Check::new(&golden);
        check.value("timer/nope.json", &json!(1));
        assert_eq!(check.mismatches[0].origin, None);
        assert!(check.checked.contains("timer/nope.json"));
    }
}
