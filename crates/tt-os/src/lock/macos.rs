//! `com.apple.screenIsLocked`/`screenIsUnlocked` distributed notifications on a thread with its own
//! run loop, plus NSWorkspace sleep, wake and session switch notifications, which AppKit posts on
//! the main thread.

use super::{Monitor, Sink, from_mac_notification};
use block2::RcBlock;
use objc2_app_kit::{
    NSWorkspace, NSWorkspaceDidWakeNotification, NSWorkspaceSessionDidBecomeActiveNotification,
    NSWorkspaceSessionDidResignActiveNotification, NSWorkspaceWillSleepNotification,
};
use objc2_foundation::{
    NSDate, NSDistributedNotificationCenter, NSNotification, NSRunLoop, NSString,
};
use std::io;
use std::ptr::NonNull;
use std::time::Duration;

fn observer(sink: Sink) -> RcBlock<dyn Fn(NonNull<NSNotification>)> {
    RcBlock::new(move |n: NonNull<NSNotification>| {
        let name = unsafe { n.as_ref() }.name().to_string();
        if let Some(event) = from_mac_notification(&name) {
            sink.emit(event);
        }
    })
}

pub fn start(sink: Sink) -> io::Result<Monitor> {
    let workspace_sink = sink.clone();
    std::thread::Builder::new()
        .name("tt-os lock monitor".into())
        .spawn(move || unsafe {
            let center = NSDistributedNotificationCenter::defaultCenter();
            let block = observer(sink);
            for name in ["com.apple.screenIsLocked", "com.apple.screenIsUnlocked"] {
                let token = center.addObserverForName_object_queue_usingBlock(
                    Some(&NSString::from_str(name)),
                    None,
                    None,
                    &block,
                );
                // Observers stay registered for the life of the process.
                std::mem::forget(token);
            }
            NSRunLoop::currentRunLoop().run();
        })?;

    unsafe {
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        let block = observer(workspace_sink);
        for name in [
            NSWorkspaceWillSleepNotification,
            NSWorkspaceDidWakeNotification,
            NSWorkspaceSessionDidResignActiveNotification,
            NSWorkspaceSessionDidBecomeActiveNotification,
        ] {
            let token =
                center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block);
            std::mem::forget(token);
        }
    }

    Ok(Monitor {
        hooks: vec![
            "NSDistributedNotificationCenter: com.apple.screenIsLocked, com.apple.screenIsUnlocked".into(),
            "NSWorkspace: WillSleep, DidWake, SessionDidResignActive, SessionDidBecomeActive (main run loop)"
                .into(),
        ],
    })
}

pub fn park(duration: Duration) {
    let until = NSDate::dateWithTimeIntervalSinceNow(duration.as_secs_f64());
    NSRunLoop::currentRunLoop().runUntilDate(&until);
}
