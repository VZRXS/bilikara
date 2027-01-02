// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Files of iCloud Drive and other cloud folders whose content is not on this
//! Mac. They look like ordinary files, and the first read fetches them. A scan
//! would download every film of a folder that somebody only wanted to add.

/// SF_DATALESS of sys/stat.h. The crate does not have it.
const DATALESS: u32 = 0x4000_0000;

// sys/resource.h, also missing there.
const VFS_MATERIALIZE_DATALESS_FILES: libc::c_int = 3;
const SCOPE_THREAD: libc::c_int = 1;
const OFF: libc::c_int = 1;

unsafe extern "C" {
    fn setiopolicy_np(kind: libc::c_int, scope: libc::c_int, policy: libc::c_int) -> libc::c_int;
    #[cfg(test)]
    fn getiopolicy_np(kind: libc::c_int, scope: libc::c_int) -> libc::c_int;
}

pub(super) fn evicted(flags: u32) -> bool {
    flags & DATALESS != 0
}

/// From now on this thread gets EDEADLK instead of a download, also for a file
/// that is evicted between the look at its flags and the read.
pub(in crate::native_host::local_video) fn never_fetch() {
    // SAFETY: plain values that concern the calling thread alone.
    unsafe { setiopolicy_np(VFS_MATERIALIZE_DATALESS_FILES, SCOPE_THREAD, OFF) };
}

#[test]
fn readers_never_fetch_what_is_only_in_the_cloud() {
    use crate::native_host::local_video::{Reason, readers::Budget};
    assert!(evicted(DATALESS | libc::UF_HIDDEN));
    assert!(!evicted(libc::UF_HIDDEN));
    static READS: Budget = Budget::new();
    let (send, policy) = std::sync::mpsc::sync_channel(1);
    let reader = READS
        .spawn("fixture-cloud", move |_| {
            // SAFETY: reads the policy of this thread.
            let now = unsafe { getiopolicy_np(VFS_MATERIALIZE_DATALESS_FILES, SCOPE_THREAD) };
            send.send(now).unwrap();
        })
        .unwrap();
    assert_eq!(policy.recv().unwrap(), OFF);
    drop(reader);
    let refused = std::io::Error::from_raw_os_error(libc::EDEADLK);
    assert_eq!(Reason::read(refused), Reason::NotDownloaded);
}
