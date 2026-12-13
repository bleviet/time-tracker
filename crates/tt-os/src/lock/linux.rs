//! logind on the system bus, ScreenSaver `ActiveChanged` on the session bus, over zbus.

use super::{LockKind, Monitor, Sink};
use std::collections::HashMap;
use std::io;
use std::time::Duration;
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type;
use zbus::zvariant::OwnedValue;
use zbus::{MatchRule, Message};

const LOGIN1_SESSION: &str = "org.freedesktop.login1.Session";
const LOGIN1_MANAGER: &str = "org.freedesktop.login1.Manager";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const SCREENSAVERS: [&str; 2] = ["org.freedesktop.ScreenSaver", "org.gnome.ScreenSaver"];

/// Maps a D-Bus signal to an event. Signals from any login1 session count, as in `linux_monitor.py`.
pub(crate) fn from_signal(msg: &Message) -> Option<(LockKind, &'static str)> {
    let header = msg.header();
    if header.message_type() != Type::Signal {
        return None;
    }
    let interface = header.interface()?.as_str();
    let member = header.member()?.as_str();
    match (interface, member) {
        (LOGIN1_SESSION, "Lock") => Some((LockKind::Locked, "login1.Session.Lock")),
        (LOGIN1_SESSION, "Unlock") => Some((LockKind::Unlocked, "login1.Session.Unlock")),
        (LOGIN1_MANAGER, "PrepareForSleep") => {
            let sleeping: bool = msg.body().deserialize().ok()?;
            let kind = if sleeping {
                LockKind::Sleep
            } else {
                LockKind::Wake
            };
            Some((kind, "login1.Manager.PrepareForSleep"))
        }
        (PROPERTIES, "PropertiesChanged") => {
            let (iface, changed, _): (String, HashMap<String, OwnedValue>, Vec<String>) =
                msg.body().deserialize().ok()?;
            if iface != LOGIN1_SESSION {
                return None;
            }
            let locked: bool = changed.get("LockedHint")?.try_into().ok()?;
            let kind = if locked {
                LockKind::Locked
            } else {
                LockKind::Unlocked
            };
            Some((kind, "login1.Session.LockedHint"))
        }
        (_, "ActiveChanged") if SCREENSAVERS.contains(&interface) => {
            let active: bool = msg.body().deserialize().ok()?;
            let kind = if active {
                LockKind::Locked
            } else {
                LockKind::Unlocked
            };
            Some((kind, "ScreenSaver.ActiveChanged"))
        }
        _ => None,
    }
}

fn signal_rule(interface: &'static str, member: &'static str) -> zbus::Result<MatchRule<'static>> {
    Ok(MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(interface)?
        .member(member)?
        .build())
}

/// Subscribes before returning, so no signal sent after `start` returns is missed.
fn listen(conn: &Connection, rule: MatchRule<'static>, sink: &Sink) -> zbus::Result<()> {
    let messages = MessageIterator::for_match_rule(rule, conn, None)?;
    let sink = sink.clone();
    std::thread::Builder::new()
        .name("tt-os lock monitor".into())
        .spawn(move || {
            for msg in messages.flatten() {
                if let Some(event) = from_signal(&msg) {
                    sink.emit(event);
                }
            }
        })?;
    Ok(())
}

fn hook_system(sink: &Sink) -> zbus::Result<()> {
    let conn = Connection::system()?;
    listen(&conn, signal_rule(LOGIN1_SESSION, "Lock")?, sink)?;
    listen(&conn, signal_rule(LOGIN1_SESSION, "Unlock")?, sink)?;
    listen(&conn, signal_rule(LOGIN1_MANAGER, "PrepareForSleep")?, sink)?;
    let hint = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(PROPERTIES)?
        .member("PropertiesChanged")?
        .arg(0, LOGIN1_SESSION)?
        .build();
    listen(&conn, hint, sink)
}

fn hook_session(sink: &Sink) -> zbus::Result<()> {
    let conn = Connection::session()?;
    for iface in SCREENSAVERS {
        listen(&conn, signal_rule(iface, "ActiveChanged")?, sink)?;
    }
    Ok(())
}

pub fn start(sink: Sink) -> io::Result<Monitor> {
    let system = hook_system(&sink);
    let session = hook_session(&sink);
    if let (Err(sys), Err(ses)) = (&system, &session) {
        return Err(io::Error::other(format!(
            "no D-Bus: system bus: {sys}; session bus: {ses}"
        )));
    }
    let line = |bus: &str, what: &str, r: zbus::Result<()>| match r {
        Ok(()) => format!("{bus} bus: {what}"),
        Err(e) => format!("{bus} bus unavailable: {e}"),
    };
    Ok(Monitor {
        hooks: vec![
            line(
                "system",
                "login1 Lock, Unlock, LockedHint, PrepareForSleep",
                system,
            ),
            line(
                "session",
                "org.freedesktop/org.gnome ScreenSaver ActiveChanged",
                session,
            ),
        ],
    })
}

pub fn park(duration: Duration) {
    std::thread::sleep(duration)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    macro_rules! signal {
        ($iface:expr, $member:expr, $body:expr) => {
            Message::signal("/org/example", $iface, $member)
                .unwrap()
                .build($body)
                .unwrap()
        };
    }

    fn kind(msg: &Message) -> Option<LockKind> {
        from_signal(msg).map(|(k, _)| k)
    }

    #[test]
    fn login1_session_lock_and_unlock() {
        assert_eq!(
            kind(&signal!(LOGIN1_SESSION, "Lock", &())),
            Some(LockKind::Locked)
        );
        assert_eq!(
            kind(&signal!(LOGIN1_SESSION, "Unlock", &())),
            Some(LockKind::Unlocked)
        );
    }

    #[test]
    fn prepare_for_sleep_carries_the_direction() {
        assert_eq!(
            kind(&signal!(LOGIN1_MANAGER, "PrepareForSleep", &true)),
            Some(LockKind::Sleep)
        );
        assert_eq!(
            kind(&signal!(LOGIN1_MANAGER, "PrepareForSleep", &false)),
            Some(LockKind::Wake)
        );
    }

    #[test]
    fn screensaver_active_changed_on_both_interfaces() {
        for iface in SCREENSAVERS {
            assert_eq!(
                kind(&signal!(iface, "ActiveChanged", &true)),
                Some(LockKind::Locked)
            );
            assert_eq!(
                kind(&signal!(iface, "ActiveChanged", &false)),
                Some(LockKind::Unlocked)
            );
        }
        assert_eq!(
            kind(&signal!("org.kde.Other", "ActiveChanged", &true)),
            None
        );
    }

    #[test]
    fn locked_hint_only_from_login1_session_properties() {
        let changed = |iface: &str, key: &str, value: bool| {
            let props: HashMap<&str, Value> = HashMap::from([(key, Value::from(value))]);
            signal!(
                PROPERTIES,
                "PropertiesChanged",
                &(iface, props, Vec::<&str>::new())
            )
        };
        assert_eq!(
            kind(&changed(LOGIN1_SESSION, "LockedHint", true)),
            Some(LockKind::Locked)
        );
        assert_eq!(
            kind(&changed(LOGIN1_SESSION, "LockedHint", false)),
            Some(LockKind::Unlocked)
        );
        assert_eq!(kind(&changed(LOGIN1_SESSION, "IdleHint", true)), None);
        assert_eq!(
            kind(&changed("org.example.Other", "LockedHint", true)),
            None
        );
    }

    #[test]
    fn malformed_bodies_are_ignored() {
        assert_eq!(
            kind(&signal!(LOGIN1_MANAGER, "PrepareForSleep", &"yes")),
            None
        );
        assert_eq!(kind(&signal!(SCREENSAVERS[0], "ActiveChanged", &())), None);
    }

    /// Emits each listened signal from this process and times emit -> callback.
    /// Run: `cargo test -p tt-os -- --ignored --nocapture live_dbus`.
    #[test]
    #[ignore = "needs a D-Bus system and session bus"]
    fn live_dbus_signals_reach_the_callback() {
        use crate::lock::live::{channel_monitor, latency, report};
        use LockKind::*;
        use std::time::SystemTime;
        let (monitor, rx) = channel_monitor();
        println!("{:#?}", monitor.hooks);
        let system = Connection::system().unwrap();
        let session = Connection::session().unwrap();
        let session_path = "/org/freedesktop/login1/session/_1";
        let hint = |locked: bool| {
            let props: HashMap<&str, Value> = HashMap::from([("LockedHint", Value::from(locked))]);
            (LOGIN1_SESSION, props, Vec::<&str>::new())
        };
        let mut ms = Vec::new();
        let mut check = |want: LockKind, send: &dyn Fn() -> zbus::Result<()>| {
            let sent = SystemTime::now();
            send().unwrap();
            let (kind, lat) = latency(&rx, sent);
            assert_eq!(kind, want);
            ms.push(lat);
        };
        for _ in 0..10 {
            check(Locked, &|| {
                system.emit_signal(None::<&str>, session_path, LOGIN1_SESSION, "Lock", &())
            });
            check(Unlocked, &|| {
                system.emit_signal(None::<&str>, session_path, LOGIN1_SESSION, "Unlock", &())
            });
            check(Locked, &|| {
                system.emit_signal(
                    None::<&str>,
                    session_path,
                    PROPERTIES,
                    "PropertiesChanged",
                    &hint(true),
                )
            });
            check(Unlocked, &|| {
                system.emit_signal(
                    None::<&str>,
                    session_path,
                    PROPERTIES,
                    "PropertiesChanged",
                    &hint(false),
                )
            });
            for (path, iface) in [
                ("/org/freedesktop/ScreenSaver", SCREENSAVERS[0]),
                ("/org/gnome/ScreenSaver", SCREENSAVERS[1]),
            ] {
                check(Locked, &|| {
                    session.emit_signal(None::<&str>, path, iface, "ActiveChanged", &true)
                });
                check(Unlocked, &|| {
                    session.emit_signal(None::<&str>, path, iface, "ActiveChanged", &false)
                });
            }
            let manager = "/org/freedesktop/login1";
            check(Sleep, &|| {
                system.emit_signal(
                    None::<&str>,
                    manager,
                    LOGIN1_MANAGER,
                    "PrepareForSleep",
                    &true,
                )
            });
            check(Wake, &|| {
                system.emit_signal(
                    None::<&str>,
                    manager,
                    LOGIN1_MANAGER,
                    "PrepareForSleep",
                    &false,
                )
            });
        }
        assert!(report("linux D-Bus emit -> callback", ms) < 100.0);
    }
}
