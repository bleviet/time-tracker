//! The tray icon: `tray-icon` on Windows and macOS, `ksni` (StatusNotifierItem over D-Bus)
//! on Linux. The shell hands it a [`TrayView`] after every message; it changes only what
//! differs from the last one. Its events reach the shell through a [`Sink`].

use std::sync::Arc;

use crate::commands::{Command, MenuEntry};
use crate::view::{Notice, TrayIcon};

#[cfg(target_os = "linux")]
#[path = "sni.rs"]
mod native;
#[cfg(any(windows, target_os = "macos"))]
#[path = "menu_tray.rs"]
mod native;

#[derive(Clone, Debug, PartialEq)]
pub struct TrayView {
    pub icon: TrayIcon,
    pub tooltip: String,
    pub menu: Vec<MenuEntry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// A left click on the icon.
    Activated,
    Command(Command),
}

/// Called on whatever thread the tray library calls back on.
pub type Sink = Arc<dyn Fn(TrayEvent) + Send + Sync>;

/// The app's tray icon, or none when the desktop has no tray (a Linux desktop without a
/// StatusNotifierItem host).
pub struct Tray {
    native: Option<native::Native>,
    shown: Option<TrayView>,
}

impl Tray {
    pub fn none() -> Tray {
        Tray {
            native: None,
            shown: None,
        }
    }

    pub fn start(view: TrayView, title: &str, sink: Sink) -> Result<Tray, String> {
        let native = native::Native::new(&view, title, sink)?;
        Ok(Tray {
            native: Some(native),
            shown: Some(view),
        })
    }

    pub fn is_shown(&self) -> bool {
        self.native.is_some()
    }

    pub fn update(&mut self, view: TrayView) {
        let Some(native) = &self.native else { return };
        let old = self.shown.as_ref();
        if old.map(|v| v.icon) != Some(view.icon) {
            native.set_icon(view.icon);
        }
        if old.map(|v| &v.tooltip) != Some(&view.tooltip) {
            native.set_tooltip(&view.tooltip);
        }
        if old.map(|v| &v.menu) != Some(&view.menu) {
            native.set_menu(&view.menu);
        }
        self.shown = Some(view);
    }

    /// Opens the tray menu at the mouse. Windows only: elsewhere the menu belongs to the icon.
    pub fn open_menu(&self) {
        #[cfg(windows)]
        if let (Some(native), Some(view)) = (&self.native, &self.shown) {
            native.open_menu(&view.menu);
        }
    }

    /// Shows `notice` as an OS notification. Returns false when this desktop cannot.
    pub fn notify(&self, notice: &Notice) -> bool {
        native::notify(self.native.as_ref(), notice)
    }
}

/// The icon as RGBA, `size` by `size` pixels, drawn by `build.rs`.
pub fn rgba(icon: TrayIcon, size: u32) -> &'static [u8] {
    macro_rules! drawn {
        ($variant:literal, $size:literal) => {
            include_bytes!(concat!(
                env!("OUT_DIR"),
                "/tray-",
                $variant,
                "-",
                $size,
                ".rgba"
            ))
        };
    }
    match (icon, size) {
        (TrayIcon::Idle, 64) => drawn!("idle", "64"),
        (TrayIcon::Running, 64) => drawn!("running", "64"),
        (TrayIcon::Paused, 64) => drawn!("paused", "64"),
        (TrayIcon::Idle, _) => drawn!("idle", "32"),
        (TrayIcon::Running, _) => drawn!("running", "32"),
        (TrayIcon::Paused, _) => drawn!("paused", "32"),
    }
}
