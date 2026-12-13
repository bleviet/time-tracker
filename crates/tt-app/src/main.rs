#![windows_subsystem = "windows"]

use std::process::ExitCode;

use tt_app::config::{Options, USAGE};

fn main() -> ExitCode {
    match Options::parse(std::env::args_os().skip(1)) {
        Ok(options) => tt_app::run(options),
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            ExitCode::from(2)
        }
    }
}
