//! Window placement and the winit settings Slint has no property for.

use std::cell::Cell;

use slint::winit_030::WinitWindowAccessor as _;
use slint::winit_030::winit::window::WindowAttributes;
use slint::{LogicalPosition, WindowPosition};

use crate::platform;

/// Distance from the screen's edges, as in the Python app.
const MARGIN: f32 = 20.0;

thread_local! {
    static TOOL_WINDOW: Cell<bool> = const { Cell::new(false) };
}

/// Creates a window that the taskbar does not list, as Python's `Qt.Tool` did. Slint asks
/// [`window_attributes`] for the attributes while `create` runs.
pub fn tool_window<T>(create: impl FnOnce() -> T) -> T {
    TOOL_WINDOW.with(|flag| flag.set(true));
    let window = create();
    TOOL_WINDOW.with(|flag| flag.set(false));
    window
}

/// The hook the backend calls for every new window.
pub fn window_attributes(attributes: WindowAttributes) -> WindowAttributes {
    if !TOOL_WINDOW.with(Cell::get) {
        return attributes;
    }
    #[cfg(windows)]
    {
        use slint::winit_030::winit::platform::windows::{
            CornerPreference, WindowAttributesExtWindows as _,
        };
        // The software renderer's pixels reach the screen without alpha on Windows, so the
        // timer window's rounded corners come from the window manager.
        attributes
            .with_skip_taskbar(true)
            .with_corner_preference(CornerPreference::Round)
    }
    #[cfg(not(windows))]
    attributes
}

/// Cuts the corners of `window` to `radius` logical pixels, as soon as its native window
/// exists. The software renderer's pixels reach the screen without alpha on macOS, where
/// transparent corners would be black. Hiding keeps the native window, so once is enough.
#[cfg(target_os = "macos")]
pub fn round_corners<T: slint::ComponentHandle + 'static>(window: &T, radius: f32) {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};

    let weak = window.as_weak();
    let rounding = slint::spawn_local(async move {
        let Some(window) = weak.upgrade() else {
            return;
        };
        let Ok(native) = window.window().winit_window().await else {
            return;
        };
        let Ok(handle) = native.window_handle() else {
            return;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return;
        };
        // SAFETY: winit hands out its live NSView, `native` keeps it alive, and Slint runs
        // this future on the main thread.
        let view: &objc2_app_kit::NSView = unsafe { handle.ns_view.cast().as_ref() };
        if let Some(layer) = view.layer() {
            layer.setCornerRadius(radius.into());
            layer.setMasksToBounds(true);
        }
        // The shadow follows the window's shape, which just changed.
        if let Some(window) = view.window() {
            window.invalidateShadow();
        }
    });
    if let Err(e) = rounding {
        eprintln!("timer window corners: {e}");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    BottomRight,
    Center,
}

/// Where a window of logical `width` by `height` goes. Without a known work area the window
/// manager decides.
pub fn place(window: &slint::Window, width: f32, height: f32, place: Place) {
    let Some((left, top, right, bottom)) = platform::work_area() else {
        return;
    };
    let (x, y) = match place {
        Place::BottomRight => (right - width - MARGIN, bottom - height - MARGIN),
        Place::Center => (
            left + (right - left - width) / 2.0,
            top + (bottom - top - height) / 2.0,
        ),
    };
    window.set_position(WindowPosition::Logical(LogicalPosition::new(
        x.max(left),
        y.max(top),
    )));
}

/// A rectangle in physical pixels: left, top, width, height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// How much of a window must lie on one monitor for the user to grab it with the mouse.
const GRAB_WIDTH: u32 = 60;
const GRAB_HEIGHT: u32 = 20;

/// Whether the user can still see and grab `window` on one of `monitors`.
///
/// The timer window has no frame and no taskbar button, so a window left on a monitor that
/// was unplugged (a USB-C dock, say) cannot be found or dragged back. Unknown geometry (no
/// monitors reported) counts as reachable, so the app never moves a window on a guess.
pub fn reachable(window: Rect, monitors: &[Rect]) -> bool {
    if monitors.is_empty() {
        return true;
    }
    let need_w = GRAB_WIDTH.min(window.width).max(1);
    let need_h = GRAB_HEIGHT.min(window.height).max(1);
    monitors.iter().any(|m| {
        let left = i64::from(window.x).max(i64::from(m.x));
        let top = i64::from(window.y).max(i64::from(m.y));
        let right = (i64::from(window.x) + i64::from(window.width))
            .min(i64::from(m.x) + i64::from(m.width));
        let bottom = (i64::from(window.y) + i64::from(window.height))
            .min(i64::from(m.y) + i64::from(m.height));
        right - left >= i64::from(need_w) && bottom - top >= i64::from(need_h)
    })
}

/// Moves `window` to `place` on the primary screen when no connected monitor shows enough of
/// it. Returns whether it moved. Where the OS does not report window positions (Wayland),
/// nothing moves.
pub fn keep_reachable(window: &slint::Window, width: f32, height: f32, place: Place) -> bool {
    let geometry = window
        .with_winit_window(|w| {
            let position = w.outer_position().ok()?;
            let size = w.outer_size();
            let monitors: Vec<Rect> = w
                .available_monitors()
                .map(|m| Rect {
                    x: m.position().x,
                    y: m.position().y,
                    width: m.size().width,
                    height: m.size().height,
                })
                .collect();
            Some((
                Rect {
                    x: position.x,
                    y: position.y,
                    width: size.width,
                    height: size.height,
                },
                monitors,
            ))
        })
        .flatten();
    match geometry {
        Some((rect, monitors)) if !reachable(rect, &monitors) => {
            self::place(window, width, height, place);
            true
        }
        _ => false,
    }
}

/// Whether the window's middle lies in the lower half of the work area.
pub fn in_lower_half(window: &slint::Window) -> bool {
    let Some((_, top, _, bottom)) = platform::work_area() else {
        return false;
    };
    let scale = window.scale_factor();
    let position = window.position().to_logical(scale);
    let height = window.size().to_logical(scale).height;
    position.y + height / 2.0 > (top + bottom) / 2.0
}

/// Starts moving the window with the mouse, while its button is still down.
pub fn drag(window: &slint::Window) {
    window.with_winit_window(|w| {
        let _ = w.drag_window();
    });
}

/// Brings the window to the front with keyboard focus, out of the minimized state.
pub fn raise(window: &slint::Window) {
    window.with_winit_window(|w| {
        w.set_minimized(false);
        w.focus_window();
    });
}

/// Minimizes the window: the way to put it away when there is no tray to bring it back.
pub fn minimize(window: &slint::Window) {
    window.with_winit_window(|w| w.set_minimized(true));
}

#[cfg(test)]
mod tests {
    use super::{Rect, reachable};

    const LAPTOP: Rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    /// An external monitor left of the laptop, as Windows arranges a docked screen.
    const EXTERNAL: Rect = Rect {
        x: -2560,
        y: -360,
        width: 2560,
        height: 1440,
    };

    fn timer_at(x: i32, y: i32) -> Rect {
        Rect {
            x,
            y,
            width: 560,
            height: 56,
        }
    }

    #[test]
    fn a_window_left_on_an_unplugged_monitor_is_unreachable() {
        let on_external = timer_at(-700, 900);
        assert!(reachable(on_external, &[LAPTOP, EXTERNAL]));
        // The dock is unplugged: only the laptop screen is left.
        assert!(!reachable(on_external, &[LAPTOP]));
    }

    #[test]
    fn a_window_on_a_connected_monitor_stays_put() {
        assert!(reachable(timer_at(1340, 1004), &[LAPTOP]));
        assert!(reachable(timer_at(-700, 900), &[LAPTOP, EXTERNAL]));
    }

    #[test]
    fn a_sliver_too_small_to_grab_is_unreachable() {
        // 10 px of the window peek in at the right edge of the laptop screen.
        assert!(!reachable(timer_at(-550, 500), &[LAPTOP]));
        // 60 px wide is enough to grab it.
        assert!(reachable(timer_at(-500, 500), &[LAPTOP]));
        // Only 5 px tall at the bottom edge: not enough.
        assert!(!reachable(timer_at(100, 1075), &[LAPTOP]));
    }

    #[test]
    fn a_window_spanning_two_monitors_needs_a_grab_area_on_one() {
        let across = timer_at(-300, 1060);
        // 20 px tall on the laptop, enough on the external screen too.
        assert!(reachable(across, &[LAPTOP, EXTERNAL]));
    }

    #[test]
    fn without_monitor_information_nothing_moves() {
        assert!(reachable(timer_at(-99_999, -99_999), &[]));
    }

    /// Windows and macOS show the software renderer's pixels without their alpha, so a
    /// transparent pixel comes out black there.
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn the_timer_window_has_no_transparent_pixels_where_the_system_drops_alpha() {
        use std::rc::Rc;

        use slint::platform::software_renderer::{
            MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
        };
        use slint::platform::{Platform, WindowAdapter};
        use slint::{ComponentHandle as _, PhysicalSize, PlatformError};

        struct Offscreen(Rc<MinimalSoftwareWindow>);
        impl Platform for Offscreen {
            fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
                Ok(self.0.clone())
            }
        }

        let adapter = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(Offscreen(adapter.clone()))).unwrap();
        let window = crate::TimerWindow::new().unwrap();
        window.show().unwrap();
        let width = window.get_bar_width() as u32;
        let height = window.get_bar_height() as u32;
        adapter.set_size(PhysicalSize::new(width, height));

        let mut pixels = vec![PremultipliedRgbaColor::default(); (width * height) as usize];
        assert!(adapter.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, width as usize);
        }));

        let see_through = pixels.iter().filter(|p| p.alpha != 255).count();
        assert_eq!(see_through, 0);
    }
}
