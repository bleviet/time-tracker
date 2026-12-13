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
        use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows as _;
        attributes.with_skip_taskbar(true)
    }
    #[cfg(not(windows))]
    attributes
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
