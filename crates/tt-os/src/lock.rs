//! Screen lock and sleep monitor: one [`LockEvent`] stream on Windows, Linux and macOS.

use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockKind {
    Locked,
    Unlocked,
    Sleep,
    Wake,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockEvent {
    pub kind: LockKind,
    /// UTC wall-clock instant at which the OS notification reached this process.
    pub at: SystemTime,
    /// OS mechanism that reported it, for logs (e.g. `WM_WTSSESSION_CHANGE`).
    pub source: &'static str,
}

/// What the running monitor attached to, one line per OS hook.
#[derive(Debug)]
pub struct Monitor {
    pub hooks: Vec<String>,
}

/// Starts the platform monitor on background threads that live until the process exits.
///
/// `on_event` runs on a monitor thread. One OS lock often fires several notifications (on
/// GNOME: login1 `Lock`, `LockedHint` and `ActiveChanged`), so repeats are dropped: `Locked`
/// and `Unlocked` alternate, and so do `Sleep` and `Wake`.
pub fn start(on_event: impl Fn(LockEvent) + Send + Sync + 'static) -> io::Result<Monitor> {
    imp::start(Sink::new(on_event))
}

/// Blocks the calling thread for `duration`. On macOS it runs the thread's run loop, which
/// AppKit needs to deliver NSWorkspace notifications when called on the main thread.
pub fn park(duration: Duration) {
    imp::park(duration)
}

/// Shared by every monitor thread: stamps the event, drops repeats, calls back.
#[derive(Clone)]
pub(crate) struct Sink {
    last: Arc<Mutex<Last>>,
    on_event: Arc<dyn Fn(LockEvent) + Send + Sync>,
}

#[derive(Default)]
struct Last {
    lock: Option<LockKind>,
    power: Option<LockKind>,
}

impl Sink {
    pub(crate) fn new(on_event: impl Fn(LockEvent) + Send + Sync + 'static) -> Self {
        Sink {
            last: Arc::default(),
            on_event: Arc::new(on_event),
        }
    }

    pub(crate) fn emit(&self, (kind, source): (LockKind, &'static str)) {
        let at = SystemTime::now();
        {
            let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
            let slot = match kind {
                LockKind::Locked | LockKind::Unlocked => &mut last.lock,
                LockKind::Sleep | LockKind::Wake => &mut last.power,
            };
            if slot.replace(kind) == Some(kind) {
                return;
            }
        }
        (self.on_event)(LockEvent { kind, at, source });
    }
}

/// Window messages, parsed on every OS so the mapping is tested everywhere.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod win {
    use super::LockKind;

    const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
    const WM_POWERBROADCAST: u32 = 0x0218;
    const WTS_SESSION_LOCK: usize = 0x7;
    const WTS_SESSION_UNLOCK: usize = 0x8;
    const PBT_APMSUSPEND: usize = 0x4;
    const PBT_APMRESUMESUSPEND: usize = 0x7;
    const PBT_APMRESUMEAUTOMATIC: usize = 0x12;

    /// Maps a window message to an event, as `windows_monitor.py` does, plus
    /// `PBT_APMRESUMEAUTOMATIC`, which Windows sends on every resume, even without user input.
    pub(crate) fn from_window_message(msg: u32, wparam: usize) -> Option<(LockKind, &'static str)> {
        let kind = match (msg, wparam) {
            (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK) => LockKind::Locked,
            (WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK) => LockKind::Unlocked,
            (WM_POWERBROADCAST, PBT_APMSUSPEND) => LockKind::Sleep,
            (WM_POWERBROADCAST, PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC) => LockKind::Wake,
            _ => return None,
        };
        let source = if msg == WM_WTSSESSION_CHANGE {
            "WM_WTSSESSION_CHANGE"
        } else {
            "WM_POWERBROADCAST"
        };
        Some((kind, source))
    }
}

/// Maps a macOS notification name to an event. The NSWorkspace constants' values are their names.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn from_mac_notification(name: &str) -> Option<(LockKind, &'static str)> {
    Some(match name {
        "com.apple.screenIsLocked" => (LockKind::Locked, "com.apple.screenIsLocked"),
        "com.apple.screenIsUnlocked" => (LockKind::Unlocked, "com.apple.screenIsUnlocked"),
        // Fast user switching: another user's session took the screen.
        "NSWorkspaceSessionDidResignActiveNotification" => {
            (LockKind::Locked, "NSWorkspaceSessionDidResignActive")
        }
        "NSWorkspaceSessionDidBecomeActiveNotification" => {
            (LockKind::Unlocked, "NSWorkspaceSessionDidBecomeActive")
        }
        "NSWorkspaceWillSleepNotification" => (LockKind::Sleep, "NSWorkspaceWillSleep"),
        "NSWorkspaceDidWakeNotification" => (LockKind::Wake, "NSWorkspaceDidWake"),
        _ => return None,
    })
}

#[cfg(windows)]
use self::windows as imp;

#[cfg(target_os = "linux")]
use self::linux as imp;

#[cfg(target_os = "macos")]
use self::macos as imp;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod imp {
    use super::*;
    pub fn start(_sink: Sink) -> io::Result<Monitor> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no lock monitor for this OS",
        ))
    }
    pub fn park(duration: Duration) {
        std::thread::sleep(duration)
    }
}

/// Live-test helpers: collect events, and print latency stats in milliseconds.
#[cfg(all(test, any(windows, target_os = "linux")))]
pub(crate) mod live {
    use super::*;
    use std::sync::mpsc;

    pub fn channel_monitor() -> (Monitor, mpsc::Receiver<LockEvent>) {
        let (tx, rx) = mpsc::channel();
        let monitor = start(move |e| {
            let _ = tx.send(e);
        })
        .expect("monitor starts");
        (monitor, rx)
    }

    /// Waits for the next event and returns its kind and ms since `sent`.
    pub fn latency(rx: &mpsc::Receiver<LockEvent>, sent: SystemTime) -> (LockKind, f64) {
        let e = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("event within 2 s");
        (
            e.kind,
            e.at.duration_since(sent)
                .expect("event after send")
                .as_secs_f64()
                * 1000.0,
        )
    }

    pub fn report(name: &str, mut ms: Vec<f64>) -> f64 {
        ms.sort_by(f64::total_cmp);
        let p = |q: f64| ms[((ms.len() as f64 * q).ceil() as usize).clamp(1, ms.len()) - 1];
        println!(
            "{name}: n={} min {:.3} median {:.3} p90 {:.3} max {:.3} ms",
            ms.len(),
            ms[0],
            p(0.5),
            p(0.9),
            ms[ms.len() - 1]
        );
        p(0.9)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn window_messages_map_like_the_python_monitor() {
        let cases = [
            (
                0x02B1,
                0x7,
                Some((LockKind::Locked, "WM_WTSSESSION_CHANGE")),
            ),
            (
                0x02B1,
                0x8,
                Some((LockKind::Unlocked, "WM_WTSSESSION_CHANGE")),
            ),
            (0x0218, 0x4, Some((LockKind::Sleep, "WM_POWERBROADCAST"))),
            (0x0218, 0x7, Some((LockKind::Wake, "WM_POWERBROADCAST"))),
            (0x0218, 0x12, Some((LockKind::Wake, "WM_POWERBROADCAST"))),
            // WTS_SESSION_LOGON, PBT_POWERSETTINGCHANGE, WM_TIMER: not lock events.
            (0x02B1, 0x5, None),
            (0x0218, 0x8013, None),
            (0x0113, 0x7, None),
        ];
        for (msg, wparam, want) in cases {
            assert_eq!(
                win::from_window_message(msg, wparam),
                want,
                "msg={msg:#x} wparam={wparam:#x}"
            );
        }
    }

    #[test]
    fn mac_notifications_map_to_kinds() {
        let kind = |n| from_mac_notification(n).map(|(k, _)| k);
        assert_eq!(kind("com.apple.screenIsLocked"), Some(LockKind::Locked));
        assert_eq!(kind("com.apple.screenIsUnlocked"), Some(LockKind::Unlocked));
        assert_eq!(
            kind("NSWorkspaceSessionDidResignActiveNotification"),
            Some(LockKind::Locked)
        );
        assert_eq!(
            kind("NSWorkspaceSessionDidBecomeActiveNotification"),
            Some(LockKind::Unlocked)
        );
        assert_eq!(
            kind("NSWorkspaceWillSleepNotification"),
            Some(LockKind::Sleep)
        );
        assert_eq!(kind("NSWorkspaceDidWakeNotification"), Some(LockKind::Wake));
        assert_eq!(kind("NSWorkspaceScreensDidSleepNotification"), None);
    }

    #[test]
    fn sink_drops_repeats_per_axis() {
        let (tx, rx) = mpsc::channel();
        let sink = Sink::new(move |e: LockEvent| tx.send(e.kind).unwrap());
        for kind in [
            LockKind::Locked,
            LockKind::Locked, // LockedHint after Lock
            LockKind::Sleep,
            LockKind::Locked, // ActiveChanged while asleep
            LockKind::Wake,
            LockKind::Wake, // RESUMEAUTOMATIC then RESUMESUSPEND
            LockKind::Unlocked,
            LockKind::Locked,
        ] {
            sink.emit((kind, "test"));
        }
        let got: Vec<_> = rx.try_iter().collect();
        use LockKind::*;
        assert_eq!(got, [Locked, Sleep, Wake, Unlocked, Locked]);
    }
}
