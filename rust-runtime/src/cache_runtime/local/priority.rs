// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Scoped to a single reader. Only that thread changes its own priority,
//! including when a later prefetch moves up midway through libav I/O.

#[cfg(windows)]
pub(super) fn lower() -> impl Fn() + Sync {
    use windows_sys::Win32::System::Threading::*;
    // Background mode can starve even staging writes on a busy volume.
    // A later prefetch may become next while a system call is in flight, so
    // leave I/O priority alone for the entire lifetime of this reader.
    // SAFETY: use only the calling thread's pseudo-handle.
    let lowered = unsafe {
        GetThreadPriority(GetCurrentThread()) == THREAD_PRIORITY_NORMAL
            && SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) != 0
    };
    move || {
        if lowered {
            unsafe {
                SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_NORMAL);
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    // ioprio.h: zero selects the calling thread for IOPRIO_WHO_PROCESS.
    // Increasing nice instead would require privileges to undo later.
    const WHO_THREAD: libc::c_int = 1;
    const BEST_EFFORT: libc::c_int = 2 << 13;
    pub(super) const BACKGROUND: libc::c_int = BEST_EFFORT | 7;

    pub(super) fn get() -> libc::c_int {
        // SAFETY: no pointers, only the calling thread is queried.
        unsafe { libc::syscall(libc::SYS_ioprio_get, WHO_THREAD, 0) as libc::c_int }
    }

    pub(super) fn set(priority: libc::c_int) -> bool {
        // SAFETY: no pointers, only the calling thread is changed.
        unsafe { libc::syscall(libc::SYS_ioprio_set, WHO_THREAD, 0, priority) == 0 }
    }
}

#[cfg(target_os = "linux")]
pub(super) fn lower() -> impl Fn() + Sync {
    let previous = linux::get();
    // Leave privileged real-time classes, idle and unknown classes alone.
    let lowered = matches!(previous >> 13, 0 | 2) && linux::set(linux::BACKGROUND);
    move || {
        if lowered {
            linux::set(previous);
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) fn lower() -> impl Fn() + Sync {
    // SAFETY: PRIO_DARWIN_THREAD with zero targets this thread only.
    let lowered =
        unsafe { libc::setpriority(libc::PRIO_DARWIN_THREAD, 0, libc::PRIO_DARWIN_BG) == 0 };
    move || {
        if lowered {
            unsafe {
                libc::setpriority(libc::PRIO_DARWIN_THREAD, 0, 0);
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(super) fn lower() -> impl Fn() + Sync {
    || {}
}

#[cfg(all(test, windows))]
pub(super) fn io_priority() -> i32 {
    use windows_sys::Wdk::System::Threading::{NtQueryInformationThread, ThreadIoPriority};
    use windows_sys::Win32::System::Threading::GetCurrentThread;
    let mut level = -1_i32;
    // SAFETY: ThreadIoPriority returns one 32-bit IO_PRIORITY_HINT. The
    // pseudo-handle and stack slot are used only by this synchronous call.
    let status = unsafe {
        NtQueryInformationThread(
            GetCurrentThread(),
            ThreadIoPriority,
            (&raw mut level).cast(),
            size_of::<i32>() as u32,
            std::ptr::null_mut(),
        )
    };
    if status < 0 { -1 } else { level }
}

#[cfg(all(test, target_os = "linux"))]
pub(super) fn io_priority() -> i32 {
    linux::get()
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn promotion_restores_the_readers_original_io_priority_without_privilege() {
    std::thread::spawn(|| {
        let before = linux::get();
        let restore = lower();
        let background = linux::get();
        restore();
        assert_eq!(linux::get(), before);
        if matches!(before >> 13, 0 | 2) {
            assert_eq!(background, linux::BACKGROUND);
        }
    })
    .join()
    .unwrap();
}
