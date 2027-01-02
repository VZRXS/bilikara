// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! When a running split may read its original. The queue decides and the
//! reader waits between two reads: everything done so far stays, with its
//! staging files and its slot. A reader that waits because the App left the
//! screen gives its original back first. The next read opens it again through
//! the ordinary grant and accepts only the same, unchanged file.
use super::{
    Reason,
    input::Input,
    source::{self, Admission, Purpose, Source},
};
use crate::experimental_libav::local_video::{LocalError, LocalInput, OriginalReads, ReadAt};
use std::{
    cell::Cell,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::Duration,
};

const POLL: Duration = Duration::from_millis(40);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Step {
    /// While the App is on screen.
    #[default]
    Visible,
    /// Also without the App on screen: the songs of a running cast.
    Always,
    /// Playback comes first for a moment. The original stays open.
    Hold,
    /// Not now. The original is given back.
    Leave,
}

#[derive(Default)]
pub(crate) struct Pace {
    step: AtomicU8,
    /// The current song or the next one.
    needed: AtomicBool,
}

std::thread_local! {
    /// On the reader of a split: whether its access may outlive a departure.
    static SPLIT: Cell<Option<bool>> = const { Cell::new(None) };
}

/// For the call that runs on this thread, fixed when it is admitted.
pub(super) fn admission() -> Admission {
    match SPLIT.get() {
        Some(crosses) => Admission::new(Purpose::Split, crosses, source::departures()),
        // A reader that began before a departure does not become a new one.
        None => Admission::new(
            Purpose::Browse,
            false,
            super::readers::begun().unwrap_or_else(source::departures),
        ),
    }
}

impl Pace {
    pub(crate) fn set(&self, step: Step, needed: bool) {
        self.needed.store(needed, Ordering::Release);
        self.step.store(step as u8, Ordering::Release);
    }

    pub(crate) fn held(&self) -> bool {
        self.step.load(Ordering::Acquire) == Step::Hold as u8 || self.left()
    }

    /// Asks the screen itself. The queue hears of a departure a moment later.
    fn left(&self) -> bool {
        let step = self.step.load(Ordering::Acquire);
        step == Step::Leave as u8 || step != Step::Always as u8 && !source::foreground()
    }
}

/// The original of one split, on its own reader thread only.
pub(crate) struct Original<'a> {
    input: &'a Input,
    pace: &'a Pace,
    cancel: &'a AtomicBool,
    before_read: &'a (dyn Fn() + Sync),
    open: Mutex<Option<(Source, Admission)>>,
    refused: Mutex<Option<Reason>>,
}

impl<'a> Original<'a> {
    pub(crate) fn new(
        input: &'a Input,
        pace: &'a Pace,
        cancel: &'a AtomicBool,
        before_read: &'a (dyn Fn() + Sync),
    ) -> Self {
        Self {
            input,
            pace,
            cancel,
            before_read,
            open: Mutex::new(None),
            refused: Mutex::new(None),
        }
    }

    /// Waits for the turn, then runs with an open and accepted original.
    pub(crate) fn turn<T>(
        &self,
        job: impl FnOnce(&Source) -> Result<T, Reason>,
    ) -> Result<T, Reason> {
        let mut open = self.open.lock().unwrap_or_else(|p| p.into_inner());
        // Its song and its grant come before every right to go on.
        let ended =
            || self.cancel.load(Ordering::Acquire) || self.input.revoked.load(Ordering::Acquire);
        loop {
            while self.pace.held() && !ended() {
                if self.pace.left() {
                    // The file closes before its access ends, for good.
                    open.take();
                }
                std::thread::sleep(POLL);
            }
            if ended() {
                return Err(Reason::Forbidden);
            }
            // Opened for a later song before the App left: not valid any more.
            if open
                .as_ref()
                .is_some_and(|(_, admitted)| !admitted.stands())
            {
                open.take();
            }
            if open.is_none() {
                SPLIT.set(Some(self.pace.needed.load(Ordering::Acquire)));
                let admitted = admission();
                let file = self.input.open()?;
                // Bounds and rights of every descriptor, not only of the first.
                #[cfg(windows)]
                let _read = super::readers::source_io()?;
                LocalInput::new(&file, file.offset(), file.length())
                    .map_err(super::media::error)?;
                *open = Some((file, admitted));
                // The system may take its time. The turn can be over by now.
                continue;
            }
            break;
        }
        (self.before_read)();
        job(&open.as_ref().expect("opened above").0)
    }

    /// The handle in use and a fresh walk of the grant, before publication.
    pub(crate) fn recheck(&self) -> Result<(), Reason> {
        self.turn(|file| self.input.recheck(file))
    }

    pub(crate) fn length(&self) -> u64 {
        self.input.length()
    }

    /// Why an original could not be opened again. libav only knows that a
    /// read failed.
    pub(crate) fn refused(&self) -> Option<Reason> {
        self.refused
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
    }
}

impl Drop for Original<'_> {
    fn drop(&mut self) {
        SPLIT.set(None);
    }
}

impl OriginalReads for Original<'_> {
    fn read(&self, read: ReadAt<'_>) -> Result<usize, LocalError> {
        let mut answer = Err(LocalError::Read);
        let turn = self.turn(|file| {
            // Only the source callback. The same reader also writes,
            // reopens, assembles and removes the staged tracks.
            #[cfg(windows)]
            let _read = super::readers::source_io()?;
            answer = read(file, file.offset());
            Ok(())
        });
        if let Err(reason) = turn {
            *self.refused.lock().unwrap_or_else(|p| p.into_inner()) = Some(reason);
        }
        answer
    }
}
