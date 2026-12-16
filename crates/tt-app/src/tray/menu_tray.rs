//! `tray-icon` on Windows and macOS. Its menu and click events arrive on the main thread
//! from the event loop Slint runs; they go to the [`Sink`] all the same.

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use super::{Sink, TrayEvent, TrayView, rgba};
use crate::commands::{Command, MenuEntry};
use crate::view::{self, Notice};

pub struct Native {
    icon: TrayIcon,
    /// The icon's number in `Shell_NotifyIconW` calls, once a balloon found it.
    #[cfg(windows)]
    uid: std::cell::Cell<Option<u32>>,
}

const SIZE: u32 = 32;

fn icon(variant: view::TrayIcon) -> Option<Icon> {
    Icon::from_rgba(rgba(variant, SIZE).to_vec(), SIZE, SIZE).ok()
}

/// A literal `&` would underline the next letter as a mnemonic.
fn label(text: &str) -> String {
    text.replace('&', "&&")
}

fn menu(entries: &[MenuEntry]) -> Menu {
    let menu = Menu::new();
    for entry in entries {
        let added = match entry {
            MenuEntry::Item {
                label: text,
                command,
                checked: None,
            } => menu.append(&MenuItem::with_id(command.id(), label(text), true, None)),
            MenuEntry::Item {
                label: text,
                command,
                checked: Some(checked),
            } => menu.append(&CheckMenuItem::with_id(
                command.id(),
                label(text),
                true,
                *checked,
                None,
            )),
            MenuEntry::Separator => menu.append(&PredefinedMenuItem::separator()),
        };
        if let Err(e) = added {
            eprintln!("tray menu: {e}");
        }
    }
    menu
}

impl Native {
    pub fn new(view: &TrayView, title: &str, sink: Sink) -> Result<Native, String> {
        let on_menu = sink.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if let Some(command) = Command::parse(event.id().as_ref()) {
                on_menu(TrayEvent::Command(command));
            }
        }));
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                sink(TrayEvent::Activated);
            }
        }));
        let mut builder = TrayIconBuilder::new()
            .with_tooltip(&view.tooltip)
            .with_title(title)
            .with_menu(Box::new(menu(&view.menu)))
            .with_menu_on_left_click(false);
        if let Some(icon) = icon(view.icon) {
            builder = builder.with_icon(icon);
        }
        let icon = builder.build().map_err(|e| e.to_string())?;
        Ok(Native {
            icon,
            #[cfg(windows)]
            uid: Default::default(),
        })
    }

    pub fn set_icon(&self, variant: view::TrayIcon) {
        if let Err(e) = self.icon.set_icon(icon(variant)) {
            eprintln!("tray icon: {e}");
        }
    }

    pub fn set_tooltip(&self, tooltip: &str) {
        if let Err(e) = self.icon.set_tooltip(Some(tooltip)) {
            eprintln!("tray tooltip: {e}");
        }
    }

    pub fn set_menu(&self, entries: &[MenuEntry]) {
        self.icon.set_menu(Some(Box::new(menu(entries))));
    }

    /// Opens a menu of `entries` at the mouse. Its choices arrive like the icon's.
    #[cfg(windows)]
    pub fn open_menu(&self, entries: &[MenuEntry]) {
        use tray_icon::menu::ContextMenu;

        let menu = menu(entries);
        let hwnd = self.icon.window_handle() as isize;
        // After this message: the call returns only once the menu closes, and the app takes no
        // other message until then.
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            // SAFETY: the window is the tray icon's, which lives as long as the event loop.
            unsafe { menu.show_context_menu_for_hwnd(hwnd, None) };
        });
    }
}

#[cfg(windows)]
pub fn notify(native: Option<&Native>, notice: &Notice) -> bool {
    use windows_sys::Win32::UI::Shell::{
        NIF_INFO, NIIF_INFO, NIIF_WARNING, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
    };

    fn copy(dst: &mut [u16], text: &str) {
        let wide: Vec<u16> = text.encode_utf16().take(dst.len() - 1).collect();
        dst[..wide.len()].copy_from_slice(&wide);
        dst[wide.len()] = 0;
    }

    let Some(native) = native else { return false };
    // A balloon on the app's own notification icon, as Qt's showMessage shows it. Windows 10
    // and 11 turn it into a toast.
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = native.icon.window_handle() as _;
    data.uFlags = NIF_INFO;
    data.dwInfoFlags = if notice.warning {
        NIIF_WARNING
    } else {
        NIIF_INFO
    };
    copy(&mut data.szInfoTitle, &notice.title);
    copy(&mut data.szInfo, &notice.body);
    // tray-icon keeps the icon's number to itself; it draws it from a per-process counter it
    // also numbers other things with. Its window holds this one icon only, so the first
    // number Windows accepts for the window is the icon's.
    let known = native.uid.get();
    for uid in known.into_iter().chain(1..=16) {
        data.uID = uid;
        if unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } != 0 {
            native.uid.set(Some(uid));
            return true;
        }
    }
    eprintln!("tray balloon: {}", std::io::Error::last_os_error());
    false
}

#[cfg(target_os = "macos")]
pub fn notify(_native: Option<&Native>, _notice: &Notice) -> bool {
    false
}
