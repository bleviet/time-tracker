//! Linux: a StatusNotifierItem through `ksni`, and notifications through a running
//! `org.freedesktop.Notifications` service, which is what Qt's showMessage uses on Linux.
//! Both talk to the session bus from their own threads, so a slow or missing bus never
//! blocks the UI.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{CheckmarkItem, StandardItem};

use super::{Sink, TrayEvent, TrayView, rgba};
use crate::commands::MenuEntry;
use crate::view::{self, Notice};

pub struct Native {
    handle: Handle<Sni>,
}

struct Sni {
    view: TrayView,
    title: String,
    sink: Sink,
}

/// A literal `_` would mark the next letter as the access key.
fn label(text: &str) -> String {
    text.replace('_', "__")
}

/// ARGB32 in network byte order, from RGBA.
fn argb(variant: view::TrayIcon, size: u32) -> ksni::Icon {
    let data = rgba(variant, size)
        .chunks_exact(4)
        .flat_map(|p| [p[3], p[0], p[1], p[2]])
        .collect();
    ksni::Icon {
        width: size as i32,
        height: size as i32,
        data,
    }
}

impl ksni::Tray for Sni {
    fn id(&self) -> String {
        "timetracker".into()
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![argb(self.view.icon, 32), argb(self.view.icon, 64)]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.view.tooltip.clone(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        (self.sink)(TrayEvent::Activated);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        self.view
            .menu
            .iter()
            .map(|entry| match entry {
                MenuEntry::Separator => ksni::MenuItem::Separator,
                MenuEntry::Item {
                    label: text,
                    command,
                    checked: None,
                } => {
                    let command = *command;
                    StandardItem {
                        label: label(text),
                        activate: Box::new(move |tray: &mut Sni| {
                            (tray.sink)(TrayEvent::Command(command))
                        }),
                        ..Default::default()
                    }
                    .into()
                }
                MenuEntry::Item {
                    label: text,
                    command,
                    checked: Some(checked),
                } => {
                    let command = *command;
                    CheckmarkItem {
                        label: label(text),
                        checked: *checked,
                        activate: Box::new(move |tray: &mut Sni| {
                            (tray.sink)(TrayEvent::Command(command))
                        }),
                        ..Default::default()
                    }
                    .into()
                }
            })
            .collect()
    }
}

impl Native {
    pub fn new(view: &TrayView, title: &str, sink: Sink) -> Result<Native, String> {
        let handle = Sni {
            view: view.clone(),
            title: title.to_owned(),
            sink,
        }
        .spawn()
        .map_err(|e| e.to_string())?;
        Ok(Native { handle })
    }

    fn change(&self, f: impl FnOnce(&mut TrayView) + Send) {
        let _ = self.handle.update(|tray: &mut Sni| f(&mut tray.view));
    }

    pub fn set_icon(&self, variant: view::TrayIcon) {
        self.change(move |v| v.icon = variant);
    }

    pub fn set_tooltip(&self, tooltip: &str) {
        let tooltip = tooltip.to_owned();
        self.change(move |v| v.tooltip = tooltip);
    }

    pub fn set_menu(&self, entries: &[MenuEntry]) {
        let entries = entries.to_vec();
        self.change(move |v| v.menu = entries);
    }
}

/// Queues `notice` for the notification thread. Works without a tray too.
pub fn notify(_native: Option<&Native>, notice: &Notice) -> bool {
    static QUEUE: OnceLock<Option<Sender<Notice>>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (tx, rx) = channel::<Notice>();
        std::thread::Builder::new()
            .name("notifications".into())
            .spawn(move || {
                let bus = match zbus::blocking::Connection::session() {
                    Ok(bus) => bus,
                    Err(e) => return eprintln!("notifications: no session bus: {e}"),
                };
                for notice in rx {
                    // Only a running notification service: starting one is not worth a
                    // message, and a failed start shows its own error (Xfce's notifyd
                    // under WSLg did).
                    let running = zbus::blocking::fdo::DBusProxy::new(&bus)
                        .ok()
                        .zip(zbus::names::BusName::try_from("org.freedesktop.Notifications").ok())
                        .and_then(|(dbus, name)| dbus.name_has_owner(name).ok())
                        .unwrap_or(false);
                    if !running {
                        eprintln!("{}: {}", notice.title, notice.body);
                        continue;
                    }
                    let hints: HashMap<&str, zbus::zvariant::Value> = HashMap::from([(
                        "urgency",
                        zbus::zvariant::Value::U8(u8::from(notice.warning) + 1),
                    )]);
                    let sent = bus.call_method(
                        Some("org.freedesktop.Notifications"),
                        "/org/freedesktop/Notifications",
                        Some("org.freedesktop.Notifications"),
                        "Notify",
                        &(
                            "Time Tracker",
                            0u32,
                            "",
                            notice.title.as_str(),
                            notice.body.as_str(),
                            Vec::<&str>::new(),
                            hints,
                            -1i32,
                        ),
                    );
                    if let Err(e) = sent {
                        eprintln!("notifications: {e}");
                    }
                }
            })
            .ok()
            .map(|_| tx)
    });
    queue
        .as_ref()
        .is_some_and(|tx| tx.send(notice.clone()).is_ok())
}
