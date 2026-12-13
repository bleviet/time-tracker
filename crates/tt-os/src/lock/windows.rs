//! Hidden top-level window registered for WTS session notifications, as `windows_monitor.py` does.
//! Top-level, not message-only: `WM_POWERBROADCAST` only reaches top-level windows.

use super::win::from_window_message;
use super::{Monitor, Sink};
use std::cell::OnceCell;
use std::io;
use std::sync::mpsc;
use std::time::Duration;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, RegisterClassW, WNDCLASSW,
};

/// Window class of the hidden window; `scripts/fake-lock.ps1` finds it by this name.
pub const WINDOW_CLASS: &str = "TimeTrackerLockMonitor";

thread_local! {
    // The window lives on its monitor thread, so its wndproc reads that thread's sink.
    static SINK: OnceCell<Sink> = const { OnceCell::new() };
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if let Some(event) = from_window_message(msg, wparam) {
        SINK.with(|s| s.get().map(|sink| sink.emit(event)));
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Creates the window on the calling thread and registers it. Runs on the monitor thread.
fn create_window() -> io::Result<HWND> {
    let class: Vec<u16> = WINDOW_CLASS.encode_utf16().chain([0]).collect();
    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = hinstance;
        wc.lpszClassName = class.as_ptr();
        // Fails harmlessly when a second monitor in this process registered the class already.
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        if WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(hwnd)
    }
}

pub fn start(sink: Sink) -> io::Result<Monitor> {
    let (ready_tx, ready_rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("tt-os lock monitor".into())
        .spawn(move || {
            SINK.with(|s| s.set(sink).ok());
            let hwnd = create_window();
            let ok = hwnd.is_ok();
            let _ = ready_tx.send(hwnd.map(|h| h as usize));
            if !ok {
                return;
            }
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    DispatchMessageW(&msg);
                }
            }
        })?;
    let hwnd = ready_rx
        .recv()
        .map_err(|_| io::Error::other("lock monitor thread died"))??;
    Ok(Monitor {
        hooks: vec![format!(
            "hidden window {WINDOW_CLASS} hwnd={hwnd:#x}: WTSRegisterSessionNotification(NOTIFY_FOR_THIS_SESSION), WM_POWERBROADCAST"
        )],
    })
}

pub fn park(duration: Duration) {
    std::thread::sleep(duration)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::LockKind::{self, *};
    use crate::lock::live::{channel_monitor, latency, report};
    use std::time::SystemTime;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GetWindowThreadProcessId, PostMessageW,
    };

    /// The monitor window this process created, found the way `scripts/fake-lock.ps1` does.
    fn own_window() -> HWND {
        let class: Vec<u16> = WINDOW_CLASS.encode_utf16().chain([0]).collect();
        let mut after: HWND = std::ptr::null_mut();
        loop {
            after = unsafe {
                FindWindowExW(
                    std::ptr::null_mut(),
                    after,
                    class.as_ptr(),
                    std::ptr::null(),
                )
            };
            assert!(!after.is_null(), "no {WINDOW_CLASS} window in this process");
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(after, &mut pid) };
            if pid == std::process::id() {
                return after;
            }
        }
    }

    /// Posts the messages Windows sends on lock, unlock, suspend and resume, and times post -> callback.
    /// Run: `cargo test -p tt-os -- --ignored --nocapture live_window`.
    #[test]
    #[ignore = "creates a window and registers for session notifications"]
    fn live_window_messages_reach_the_callback() {
        let (monitor, rx) = channel_monitor();
        println!("{:#?}", monitor.hooks);
        let hwnd = own_window();
        let steps: [(u32, usize, LockKind); 4] = [
            (0x02B1, 7, Locked),
            (0x0218, 0x4, Sleep),
            (0x0218, 0x12, Wake),
            (0x02B1, 8, Unlocked),
        ];
        let mut ms = Vec::new();
        for _ in 0..25 {
            for (msg, wparam, want) in steps {
                let sent = SystemTime::now();
                assert_ne!(unsafe { PostMessageW(hwnd, msg, wparam, 0) }, 0);
                let (kind, lat) = latency(&rx, sent);
                assert_eq!(kind, want);
                ms.push(lat);
            }
        }
        assert!(report("windows PostMessage -> callback", ms) < 100.0);
    }
}
