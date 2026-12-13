use std::collections::BTreeSet;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};

use serde::Deserialize;

use crate::check::{Check, Mismatch};
use crate::fixture::Golden;

/// A fixture category (a top-level folder of `expected/`) and the code that checks it.
pub struct Category {
    pub name: &'static str,
    pub check: fn(&mut Check),
}

#[derive(Debug)]
pub enum Outcome {
    Pass {
        files: usize,
    },
    Fail(Vec<Mismatch>),
    /// Not in `required.toml` and not asked for: the Rust code does not exist yet.
    Pending,
}

/// The categories that must pass, from `crates/tt-golden/required.toml`.
pub fn required() -> Vec<String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Required {
        categories: Vec<String>,
    }
    let file: Required = toml::from_str(include_str!("../required.toml")).expect("required.toml");
    file.categories
}

/// Which categories to run: the required ones, or the ones whose name contains a filter.
pub enum Selection<'a> {
    Required(&'a [String]),
    Matching(&'a [String]),
}

pub struct Report {
    pub outcomes: Vec<(String, Outcome)>,
    pub overlay_files: usize,
    pub overlay_problems: Vec<String>,
}

impl Report {
    pub fn passed(&self) -> bool {
        self.overlay_problems.is_empty()
            && !self
                .outcomes
                .iter()
                .any(|(_, o)| matches!(o, Outcome::Fail(_)))
    }

    /// One line: every category with its outcome, then the overlay state.
    pub fn summary(&self) -> String {
        let categories: Vec<String> = self
            .outcomes
            .iter()
            .map(|(name, outcome)| match outcome {
                Outcome::Pass { files } => format!("{name}: pass ({})", count(*files, "file")),
                Outcome::Fail(m) => format!("{name}: FAIL ({} failing)", count(m.len(), "file")),
                Outcome::Pending => format!("{name}: pending"),
            })
            .collect();
        let categories = if categories.is_empty() {
            "no category matches the filter".to_owned()
        } else {
            categories.join(", ")
        };
        let overlay = match self.overlay_problems.len() {
            0 => format!(
                "{}, all in DEVIATIONS.md",
                count(self.overlay_files, "file")
            ),
            n => format!("FAIL ({})", count(n, "problem")),
        };
        format!("golden: {categories}; overlay: {overlay}")
    }
}

fn count(n: usize, noun: &str) -> String {
    match n {
        1 => format!("1 {noun}"),
        _ => format!("{n} {noun}s"),
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (_, outcome) in &self.outcomes {
            if let Outcome::Fail(mismatches) = outcome {
                mismatches.iter().try_for_each(|m| write!(f, "{m}"))?;
            }
        }
        for problem in &self.overlay_problems {
            writeln!(f, "FAIL overlay: {problem}")?;
        }
        writeln!(f, "{}", self.summary())
    }
}

pub fn run(golden: &Golden, categories: &[Category], selection: Selection) -> Report {
    let mut names: BTreeSet<String> = golden.categories().into_iter().collect();
    if let Selection::Required(required) = selection {
        names.extend(required.iter().cloned());
    }
    let outcomes = names
        .into_iter()
        .filter_map(|name| {
            let outcome = match selection {
                Selection::Required(required) if required.contains(&name) => {
                    run_one(golden, categories, &name)
                }
                Selection::Required(_) => Outcome::Pending,
                Selection::Matching(filters)
                    if filters.iter().any(|f| name.contains(f.as_str())) =>
                {
                    run_one(golden, categories, &name)
                }
                Selection::Matching(_) => return None,
            };
            Some((name, outcome))
        })
        .collect();
    Report {
        outcomes,
        overlay_files: golden.overlay_count(),
        overlay_problems: golden.overlay_problems(),
    }
}

fn run_one(golden: &Golden, categories: &[Category], name: &str) -> Outcome {
    let fail = |line: String| {
        Outcome::Fail(vec![Mismatch {
            rel: format!("{name}/"),
            origin: None,
            lines: vec![line],
        }])
    };
    let Some(category) = categories.iter().find(|c| c.name == name) else {
        return fail(
            "no check for this category is registered in tt_golden::CATEGORIES".to_owned(),
        );
    };
    let fixtures = golden.fixtures(name);
    if fixtures.is_empty() {
        return fail("no fixtures in expected/ or expected-rust/".to_owned());
    }
    let mut check = Check::new(golden);
    if catch_unwind(AssertUnwindSafe(|| (category.check)(&mut check))).is_err() {
        return fail("the check panicked; the panic message is printed above".to_owned());
    }
    let mut mismatches = check.mismatches;
    for fixture in fixtures.iter().filter(|f| !check.checked.contains(&f.rel)) {
        mismatches.push(Mismatch {
            rel: fixture.rel.clone(),
            origin: Some(fixture.origin),
            lines: vec!["not checked: the category's check never compared this fixture".to_owned()],
        });
    }
    if mismatches.is_empty() {
        Outcome::Pass {
            files: fixtures.len(),
        }
    } else {
        Outcome::Fail(mismatches)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::tests::Tree;
    use serde_json::json;

    fn tree(name: &str) -> Tree {
        let tree = Tree::new(name);
        tree.write("expected/alpha/a.json", "1")
            .write("expected/alpha/b.json", "2")
            .write("expected/beta/c.json", "3");
        tree
    }

    fn checks_both(check: &mut Check) {
        check.value("alpha/a.json", &json!(1));
        check.value("alpha/b.json", &json!(2));
    }

    fn checks_one(check: &mut Check) {
        check.value("alpha/a.json", &json!(1));
    }

    fn panics(_: &mut Check) {
        panic!("not implemented");
    }

    fn outcome<'r>(report: &'r Report, name: &str) -> &'r Outcome {
        &report.outcomes.iter().find(|(n, _)| n == name).unwrap().1
    }

    #[test]
    fn required_category_passes_and_others_are_pending() {
        let tree = tree("run-pass");
        let required = ["alpha".to_owned()];
        let categories = [Category {
            name: "alpha",
            check: checks_both,
        }];
        let report = run(&tree.golden(), &categories, Selection::Required(&required));
        assert!(report.passed());
        assert_eq!(
            report.summary(),
            "golden: alpha: pass (2 files), beta: pending; overlay: 0 files, all in DEVIATIONS.md"
        );
    }

    #[test]
    fn unchecked_fixture_fails_the_category() {
        let tree = tree("run-unchecked");
        let required = ["alpha".to_owned()];
        let categories = [Category {
            name: "alpha",
            check: checks_one,
        }];
        let report = run(&tree.golden(), &categories, Selection::Required(&required));
        assert!(!report.passed());
        let Outcome::Fail(mismatches) = outcome(&report, "alpha") else {
            panic!()
        };
        assert_eq!(
            mismatches
                .iter()
                .map(|m| m.rel.as_str())
                .collect::<Vec<_>>(),
            ["alpha/b.json"]
        );
    }

    #[test]
    fn required_category_without_check_fails() {
        let tree = tree("run-unregistered");
        let required = ["beta".to_owned(), "gamma".to_owned()];
        let report = run(&tree.golden(), &[], Selection::Required(&required));
        assert!(matches!(outcome(&report, "beta"), Outcome::Fail(_)));
        assert!(matches!(outcome(&report, "gamma"), Outcome::Fail(_)));
        assert!(report.to_string().contains("FAIL beta/\n"));
    }

    #[test]
    fn panicking_check_fails_only_its_category() {
        let tree = tree("run-panic");
        let required = ["alpha".to_owned(), "beta".to_owned()];
        let categories = [
            Category {
                name: "alpha",
                check: checks_both,
            },
            Category {
                name: "beta",
                check: panics,
            },
        ];
        let report = run(&tree.golden(), &categories, Selection::Required(&required));
        assert!(matches!(
            outcome(&report, "alpha"),
            Outcome::Pass { files: 2 }
        ));
        assert!(matches!(outcome(&report, "beta"), Outcome::Fail(_)));
    }

    #[test]
    fn filter_runs_pending_categories_and_hides_the_rest() {
        let tree = tree("run-filter");
        let categories = [Category {
            name: "alpha",
            check: checks_one,
        }];
        let report = run(
            &tree.golden(),
            &categories,
            Selection::Matching(&["alp".to_owned()]),
        );
        assert_eq!(report.outcomes.len(), 1);
        assert!(matches!(outcome(&report, "alpha"), Outcome::Fail(_)));
    }

    #[test]
    fn unlisted_overlay_fails_the_run() {
        let tree = tree("run-overlay");
        tree.write("expected-rust/beta/c.json", "4");
        let report = run(&tree.golden(), &[], Selection::Required(&[]));
        assert!(!report.passed());
        assert!(report.summary().ends_with("overlay: FAIL (1 problem)"));
    }

    #[test]
    fn required_toml_parses() {
        assert!(required().contains(&"i18n".to_owned()));
    }
}
