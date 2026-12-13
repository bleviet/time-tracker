//! `tt-cli lockwatch [SECONDS]`: prints every lock event with its UTC time and source.

use std::process::ExitCode;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tt_os::lock::LockEvent;

pub fn run(args: &[String]) -> ExitCode {
    let seconds = match args {
        [] => None,
        [s] => match s.parse::<u64>() {
            Ok(n) => Some(n),
            Err(_) => return usage(),
        },
        _ => return usage(),
    };
    let previous = Mutex::new(None::<SystemTime>);
    let monitor = tt_os::lock::start(move |event| {
        let mut prev = previous.lock().unwrap_or_else(|e| e.into_inner());
        println!("{}", line(&event, *prev));
        *prev = Some(event.at);
    });
    let monitor = match monitor {
        Ok(m) => m,
        Err(e) => {
            eprintln!("lock monitor failed to start: {e}");
            return ExitCode::FAILURE;
        }
    };
    for hook in &monitor.hooks {
        println!("hooked: {hook}");
    }
    println!(
        "watching {}",
        seconds.map_or("until killed".into(), |s| format!("for {s} s"))
    );
    match seconds {
        Some(s) => tt_os::lock::park(Duration::from_secs(s)),
        None => loop {
            tt_os::lock::park(Duration::from_secs(3600));
        },
    }
    ExitCode::SUCCESS
}

fn usage() -> ExitCode {
    eprintln!("usage: tt-cli lockwatch [SECONDS]");
    ExitCode::from(2)
}

/// `12:34:56.789012Z Locked source=WM_WTSSESSION_CHANGE at_unix_us=... (+10.002 s)`
fn line(event: &LockEvent, previous: Option<SystemTime>) -> String {
    let us = event
        .at
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros();
    let day_us = us % 86_400_000_000;
    let (h, m, s, frac) = (
        day_us / 3_600_000_000,
        day_us / 60_000_000 % 60,
        day_us / 1_000_000 % 60,
        day_us % 1_000_000,
    );
    let gap = previous
        .and_then(|p| event.at.duration_since(p).ok())
        .map_or(String::new(), |d| format!(" (+{:.3} s)", d.as_secs_f64()));
    format!(
        "{h:02}:{m:02}:{s:02}.{frac:06}Z {:?} source={} at_unix_us={us}{gap}",
        event.kind, event.source
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tt_os::lock::LockKind;

    #[test]
    fn line_shows_utc_time_kind_source_and_gap() {
        // 2026-12-13T09:05:07.25Z
        let at = UNIX_EPOCH + Duration::from_micros(1_797_152_707_250_000);
        let event = LockEvent {
            kind: LockKind::Unlocked,
            at,
            source: "WM_WTSSESSION_CHANGE",
        };
        let prev = at - Duration::from_millis(10_002);
        assert_eq!(
            line(&event, Some(prev)),
            "09:05:07.250000Z Unlocked source=WM_WTSSESSION_CHANGE at_unix_us=1797152707250000 (+10.002 s)"
        );
        assert!(!line(&event, None).contains("(+"));
    }
}
