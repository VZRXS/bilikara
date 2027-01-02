// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! iOS Host only. No grant store or web-supplied path in the shell.
mod activity;
mod bridge;
mod files;
mod native;
mod policy;
mod unix;

use activity::Event;
use bilikara_runtime::native_host::{LocalVideos, local_source};
use files::Files;
use native::Apple;
use std::{
    path::Path,
    sync::{Arc, OnceLock},
};

pub(crate) use bridge::{busy, document, receive, reconcile_picker, replace_view};
static FILES: OnceLock<Arc<Files<Apple>>> = OnceLock::new();
static VIDEOS: OnceLock<LocalVideos> = OnceLock::new();

pub(crate) fn configure(directory: &Path) {
    let files = Arc::new(Files {
        system: Apple::new(directory),
        activity: Arc::default(),
    });
    if local_source::configure(files.clone()) {
        // Restore can dispatch a scan before UIKit observers are installed.
        // Pausing only touches the process-wide switch. The return check will
        // use the live Host handle supplied to ready().
        files.activity.report(
            Event::Background(crate::ios_lifecycle::starts_in_background()),
            |on| LocalVideos::default().foreground(on),
        );
        let _ = FILES.set(files);
    }
}

pub(crate) fn ready(videos: LocalVideos) {
    if let Some(files) = FILES.get() {
        // The Host now owns the storage lock and has made its media directory.
        // A transient failure is retried before any new private write or open.
        files.system.exclude_cache();
        let _ = VIDEOS.set(videos);
    }
}

pub(crate) fn installed() -> bool {
    VIDEOS.get().is_some()
}

fn report(event: Event) {
    if let (Some(files), Some(videos)) = (FILES.get(), VIDEOS.get()) {
        files.activity.report(event, |on| videos.foreground(on));
    }
}

pub(crate) fn background(on: bool) {
    report(Event::Background(on));
}

pub(crate) fn remote(on: bool) {
    report(Event::Remote(on));
}
