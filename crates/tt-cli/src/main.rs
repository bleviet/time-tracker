use std::process::ExitCode;

mod backup;
mod day;
mod db;
mod holidays;
mod lockwatch;
mod report;
mod timer;

fn usage() -> String {
    format!(
        "usage:\n  {}\n  lockwatch [SECONDS]  print screen lock and sleep events (default: until killed)\n  {}\n  {}\n  {}\n  {}\n  {}",
        holidays::USAGE,
        db::USAGE,
        backup::USAGE,
        day::USAGE,
        report::USAGE,
        timer::USAGE
    )
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.split_first() {
        Some((command, rest)) if command == "holidays" => holidays::run(rest),
        Some((command, rest)) if command == "lockwatch" => return lockwatch::run(rest),
        Some((command, rest)) if command == "db" => db::run(rest),
        Some((command, rest)) if command == "backup" => backup::run(rest),
        Some((command, rest)) if command == "day" => day::run(rest),
        Some((command, rest)) if command == "report" => report::run(rest),
        Some((command, rest)) if command == "timer" => timer::run(rest),
        _ => Err(usage()),
    };
    match result {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
    }
}
