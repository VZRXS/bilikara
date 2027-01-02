// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Tells the Host when the app leaves the screen and comes back.
//!
//! iOS suspends an app soon after it leaves. It grants a little extra time on
//! request, which bridges a short look at another app, and it takes the
//! sockets of a suspended one, so the Host checks its port on the way back.
use bilikara_runtime::native_host::lifecycle::{Lifecycle, Phase};
use block2::RcBlock;
use objc2_foundation::{MainThreadMarker, NSNotification, NSNotificationCenter, NSString};
use objc2_ui_kit::{
    UIApplication, UIApplicationState, UIBackgroundTaskIdentifier, UIBackgroundTaskInvalid,
};
use std::{cell::Cell, ptr::NonNull};

thread_local! {
    static EXTRA_TIME: Cell<Option<UIBackgroundTaskIdentifier>> = const { Cell::new(None) };
}

pub(crate) fn starts_in_background() -> bool {
    MainThreadMarker::new().is_none_or(|mtm| {
        UIApplication::sharedApplication(mtm).applicationState() == UIApplicationState::Background
    })
}

pub(crate) fn install(host: Lifecycle) {
    for (name, phase) in [
        ("UIApplicationDidBecomeActiveNotification", Phase::Active),
        ("UIApplicationWillResignActiveNotification", Phase::Inactive),
        (
            "UIApplicationDidEnterBackgroundNotification",
            Phase::Background,
        ),
        (
            "UIApplicationWillEnterForegroundNotification",
            Phase::Foreground,
        ),
    ] {
        let host = host.clone();
        let entered = RcBlock::new(move |_: NonNull<NSNotification>| entered(&host, phase));
        // UIKit posts these on the main thread. Without a queue the block runs
        // inside the post, before UIKit lets the app be suspended. The center
        // keeps the observer for the life of the app.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(&NSString::from_str(name)),
                None,
                None,
                &entered,
            );
        }
    }
}

fn entered(host: &Lifecycle, phase: Phase) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = UIApplication::sharedApplication(mtm);
    let mut seconds = None;
    match phase {
        Phase::Background => {
            // Notify the split queue and retire browsing before asking for
            // extra time. Prepared songs keep their existing audio handoff.
            crate::ios_local_video::background(true);
            give_back(&app);
            let late = host.clone();
            let over = RcBlock::new(move || {
                late.enter(Phase::TimeOver, None);
                if let Some(mtm) = MainThreadMarker::new() {
                    give_back(&UIApplication::sharedApplication(mtm));
                }
            });
            let task = app.beginBackgroundTaskWithName_expirationHandler(
                Some(&NSString::from_str("bilikara Host")),
                Some(&over),
            );
            if task != unsafe { UIBackgroundTaskInvalid } {
                EXTRA_TIME.set(Some(task));
                seconds = Some(app.backgroundTimeRemaining());
            }
        }
        Phase::Foreground => {
            give_back(&app);
            crate::ios_local_video::background(false);
        }
        Phase::Active => {
            crate::ios_local_video::background(false);
            crate::ios_local_video::reconcile_picker();
        }
        Phase::Inactive => {
            crate::ios_platform::dim_screen(None);
        }
        _ => {}
    }
    host.enter(phase, seconds);
}

/// The system ends an app that keeps its extra time past the deadline.
fn give_back(app: &UIApplication) {
    if let Some(task) = EXTRA_TIME.take() {
        app.endBackgroundTask(task);
    }
}
