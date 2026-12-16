//! Runs the Rust code against the golden fixtures in `tests/golden`.
//!
//! A category is a top-level folder of `tests/golden/expected/`. To add one, write a module
//! with a `check` function, register it in [`CATEGORIES`], and list its name in
//! `required.toml`. Each check compares every fixture of its folder with [`Check::output`]
//! or [`Check::value`]. A fixture under `expected-rust/` replaces the one under `expected/`.

mod backup;
mod calendar;
mod check;
mod compare;
mod db;
mod fixture;
pub mod history;
mod i18n;
mod regulations;
mod reports;
mod run;
mod scratch;
mod seed;
mod settings;
pub mod sqlite;
pub mod timer;
pub mod xlsx;

pub use check::{Check, Mismatch, Rule};
pub use fixture::{Fixture, Golden, Origin};
pub use run::{Category, Outcome, Report, Selection, required, run};

pub const CATEGORIES: &[Category] = &[
    Category {
        name: "backup",
        check: backup::check,
    },
    Category {
        name: "calendar",
        check: calendar::check,
    },
    Category {
        name: "db",
        check: db::check,
    },
    Category {
        name: "history",
        check: history::check,
    },
    Category {
        name: "i18n",
        check: i18n::check,
    },
    Category {
        name: "regulations",
        check: regulations::check,
    },
    Category {
        name: "reports",
        check: reports::check,
    },
    Category {
        name: "settings",
        check: settings::check,
    },
    Category {
        name: "timer",
        check: timer::check,
    },
];
