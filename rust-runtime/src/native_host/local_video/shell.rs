// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What the shell of a phone may ask of the library. In-process only: these
//! commands have no HTTP route there, and the page cannot name a grant.
use super::{
    Library, Reason, close_unused,
    desktop::{Kind, Object},
    readers, source, worker,
};
use crate::native_host::{HostContext, with_app};
use serde_json::Value;
use std::sync::{Arc, Mutex, Weak, atomic::Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Tree,
    Files,
}

#[derive(Clone)]
pub struct Picked {
    pub token: String,
    pub document: source::Document,
}

/// Keeps no Host alive. `offer` blocks; do not call it on a main thread.
#[derive(Clone, Default)]
pub struct LocalVideos(pub(in crate::native_host) Weak<HostContext>);

impl LocalVideos {
    /// Preflight one selection without adding it to the library.
    pub fn offer(&self, kind: Selection, picked: Picked) -> Result<Value, &'static str> {
        let failed = super::offers::code("unavailable");
        let context = self.0.upgrade().ok_or(failed)?;
        if !source::installed() || context.stop.load(Ordering::Acquire) {
            return Err(failed);
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map_err(|_| failed)?;
        let kind = match kind {
            Selection::Tree => Kind::Tree,
            Selection::Files => Kind::Files,
        };
        let input = super::offers::Input::Document(picked);
        let result = runtime.block_on(super::offers::offer(context, kind, input));
        // A trial that the system still holds must not hold the shell too.
        runtime.shutdown_background();
        result.map_err(|error| super::offers::code(&error.code))
    }

    pub fn retire_offers(&self) {
        if self
            .0
            .upgrade()
            .is_some_and(|ctx| !ctx.stop.load(Ordering::Acquire))
        {
            super::offers::retire();
        }
    }

    /// After every selection, taken or not: gives back grants without a source.
    pub fn settle(&self) {
        if self.0.upgrade().is_some() {
            close_unused();
        }
    }

    /// Whether a save would overwrite a known video. Unreadable records say
    /// yes: a refused save can be repeated, a lost video cannot.
    pub fn original(&self, identity: &str) -> bool {
        source::installed()
            && self.0.upgrade().is_some()
            && with_app(|app| {
                let library = app.local_library()?;
                Ok(library.damaged || library.knows(Object::document(identity)))
            })
            .unwrap_or(true)
    }

    /// Returns at once. In the background no original is read, except for the current and next song
    /// of a cast.
    pub fn foreground(&self, on: bool) {
        if !source::set_foreground(on) || !source::installed() {
            return;
        }
        static CHECKS: readers::Budget = readers::Budget::new();
        static CHECK: Mutex<Option<readers::Reader>> = Mutex::new(None);
        let videos = self.clone();
        // Replacing the previous check ends it, also while a storage hangs.
        *CHECK.lock().unwrap_or_else(|p| p.into_inner()) = on
            .then(|| {
                CHECKS
                    .spawn("local-video-return", move |cancel| videos.check(&cancel))
                    .ok()
            })
            .flatten();
    }

    /// A grant can end, or its storage come back, while the app is away.
    fn check(&self, cancel: &source::Cancel) {
        let Some(context) = self.0.upgrade() else {
            return;
        };
        let (dir, stop) = (context.directory.clone(), context.stop.clone());
        drop(context);
        let Ok(sources) = with_app(|app| Ok(app.local_library()?.answered())) else {
            return;
        };
        let mut changed = Vec::new();
        for (root_id, grant, known) in sources {
            if cancel.load(Ordering::Acquire) || stop.load(Ordering::Acquire) {
                return;
            }
            if !source::foreground() {
                break;
            }
            let now = grant.check().err();
            if now != known && !matches!(now, Some(Reason::ReadFailed)) {
                changed.push(root_id);
            }
        }
        if changed.is_empty() {
            return;
        }
        let _ = with_app(|app| {
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            let library: &mut Library = app.local_library()?;
            let known = library.ids();
            changed.retain(|id| known.contains(id));
            worker::ensure(library, dir, Arc::clone(&stop))?;
            library.schedule(&changed, &super::id()?)?;
            Ok(())
        });
    }
}
