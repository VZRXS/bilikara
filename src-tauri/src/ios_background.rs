// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The phone's speaker for a song that goes on in the background.
//!
//! The Host decides when and what (`native_output/background.rs`); this only
//! hands sound to the system. Starting the queue activates the app's playback
//! session, which together with the `audio` background mode keeps it running.
use bilikara_runtime::native_host::background::{BLOCK, OpenSpeaker, Speaker};
use std::ffi::c_void;

unsafe extern "C" {
    fn bk_apple_audio_open(unconfirmed: *mut *mut c_void) -> *mut c_void;
    fn bk_apple_audio_space(audio: *mut c_void) -> bool;
    fn bk_apple_audio_push(audio: *mut c_void, samples: *const f32, frames: u32) -> bool;
    fn bk_apple_audio_start(audio: *mut c_void) -> bool;
    fn bk_apple_audio_pause(audio: *mut c_void) -> bool;
    fn bk_apple_audio_close(audio: *mut c_void) -> bool;
}

/// Stays on the thread that opened it.
struct Queue(*mut c_void);
impl Speaker for Queue {
    fn space(&self) -> bool {
        unsafe { bk_apple_audio_space(self.0) }
    }
    fn push(&mut self, samples: &[f32]) -> bool {
        samples.len().is_multiple_of(2)
            && samples.len() <= BLOCK * 2
            && unsafe { bk_apple_audio_push(self.0, samples.as_ptr(), (samples.len() / 2) as u32) }
    }
    fn start(&mut self) -> bool {
        unsafe { bk_apple_audio_start(self.0) }
    }
    fn pause(&mut self) {
        unsafe { bk_apple_audio_pause(self.0) };
    }
}
impl Drop for Queue {
    fn drop(&mut self) {
        close(self.0);
    }
}
/// A queue that cannot be disposed yet keeps its storage: the system may
/// still call back into it.
fn close(queue: *mut c_void) {
    for _ in 0..5 {
        if unsafe { bk_apple_audio_close(queue) } {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    eprintln!("[cast] a background sound queue could not be closed");
}

pub(crate) fn speaker() -> OpenSpeaker {
    Box::new(|| {
        let mut unconfirmed = std::ptr::null_mut();
        let queue = unsafe { bk_apple_audio_open(&mut unconfirmed) };
        if !unconfirmed.is_null() {
            close(unconfirmed);
        }
        (!queue.is_null()).then(|| Box::new(Queue(queue)) as Box<dyn Speaker>)
    })
}
