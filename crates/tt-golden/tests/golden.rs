//! `cargo test -p tt-golden --test golden [-- <filter>...]`
//!
//! Without a filter, runs the categories in `required.toml` and prints the others as pending.
//! With a filter, runs every category whose name contains it, required or not.

use std::process::ExitCode;

use tt_golden::{CATEGORIES, Golden, Selection, required, run};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let golden = Golden::repo();
    if args.iter().any(|a| a == "--list") {
        golden
            .categories()
            .iter()
            .for_each(|name| println!("{name}: test"));
        return ExitCode::SUCCESS;
    }
    let filters: Vec<String> = args.into_iter().filter(|a| !a.starts_with('-')).collect();
    let required = required();
    let selection = if filters.is_empty() {
        Selection::Required(&required)
    } else {
        Selection::Matching(&filters)
    };
    let report = run(&golden, CATEGORIES, selection);
    print!("{report}");
    if report.passed() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
