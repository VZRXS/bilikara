// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Volume identity is independent of the process-local mount number.
//! On Darwin the high half of the UUID fits alongside the 64-bit inode.
use super::*;

pub(super) type Volume = [u8; 16];

#[cfg(target_os = "linux")]
mod fat;

pub(super) fn on_file(file: &File, _device: u64) -> Volume {
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: a borrowed descriptor and an output sized for statfs.
    if unsafe { libc::fstatfs(file.as_raw_fd(), stat.as_mut_ptr()) } != 0 {
        return [0; 16];
    }
    // SAFETY: fstatfs succeeded.
    let stat = unsafe { stat.assume_init_ref() };
    let volume = extract(stat);
    #[cfg(target_os = "linux")]
    let volume = fat::identify(volume, stat.f_type as u32, _device, file.as_raw_fd(), c"");
    volume
}

pub(super) fn on_path(path: &Path, _device: u64) -> Volume {
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return [0; 16];
    };
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: the path is NUL terminated and stat is a full output buffer.
    if unsafe { libc::statfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return [0; 16];
    }
    // SAFETY: statfs succeeded.
    let stat = unsafe { stat.assume_init_ref() };
    let volume = extract(stat);
    #[cfg(target_os = "linux")]
    let volume = fat::identify(volume, stat.f_type as u32, _device, libc::AT_FDCWD, &path);
    volume
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn extract(stat: &libc::statfs) -> Volume {
    let mut id = [0; 16];
    // Linux fsid_t is two 32-bit words. libc keeps their fields private.
    if std::mem::size_of_val(&stat.f_fsid) == 8 {
        // SAFETY: the initialized field has exactly eight bytes, no padding.
        unsafe {
            std::ptr::copy_nonoverlapping(
                std::ptr::addr_of!(stat.f_fsid).cast::<u8>(),
                id.as_mut_ptr(),
                8,
            );
        }
    }
    id
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn extract(stat: &libc::statfs) -> Volume {
    if !stat.f_mntonname.contains(&0) {
        return [0; 16];
    }
    let mut list = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: 0,
        volattr: libc::ATTR_VOL_INFO | libc::ATTR_VOL_UUID,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    // Volume attributes are queried on the mount point, not a file beneath it.
    // getattrlist returns a length prefix followed by the packed 16-byte UUID.
    let mut output = [0u32; 5];
    // SAFETY: checked NUL-terminated mount point, valid attribute list and
    // a four-byte-aligned buffer of the exact requested size.
    let status = unsafe {
        libc::getattrlist(
            stat.f_mntonname.as_ptr(),
            std::ptr::addr_of_mut!(list).cast(),
            output.as_mut_ptr().cast(),
            std::mem::size_of_val(&output),
            libc::FSOPT_NOFOLLOW,
        )
    };
    let mut id = [0; 16];
    if status == 0 && output[0] == 20 {
        for (bytes, word) in id.chunks_exact_mut(4).zip(&output[1..]) {
            bytes.copy_from_slice(&word.to_ne_bytes());
        }
    }
    id
}

pub(super) fn key(volume: Volume, inode: u64, device: u64) -> Object {
    #[cfg(all(test, target_os = "linux"))]
    let (volume, inode) =
        TEST_MOUNT.with_borrow(|map| map.get(&inode).copied().unwrap_or((volume, inode)));
    let mut id = u128::from(inode).to_le_bytes();
    if volume == [0; 16] {
        // No stable identifier: separate simultaneous mounts in RAM, but
        // always require the previous relative binding and version on reuse.
        #[cfg(target_os = "linux")]
        let device = fat::untagged_device(device);
        id[8..].copy_from_slice(&device.to_le_bytes());
    } else {
        id[8..].copy_from_slice(&volume[8..]);
    }
    Object {
        volume: u64::from_le_bytes(volume[..8].try_into().unwrap()),
        id,
    }
}

// Keep the volume root's inode fixed. Children can be renumbered even
// when the kernel reuses the mount ID. Handles and timestamps stay real.
#[cfg(all(test, target_os = "linux"))]
thread_local! {
    static TEST_MOUNT: std::cell::RefCell<std::collections::HashMap<u64, (Volume,u64)>> = std::cell::RefCell::default();
}

#[cfg(all(test, target_os = "linux"))]
pub(in crate::native_host::local_video) fn with_test_mount<T>(
    paths: &[&Path],
    magic: u32,
    serial: u64,
    mount: u32,
    inode_offset: u64,
    run: impl FnOnce() -> T,
) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_MOUNT.with_borrow_mut(|m| m.clear());
        }
    }
    let _reset = Reset;
    TEST_MOUNT.with_borrow_mut(|m| {
        for (i, path) in paths.iter().enumerate() {
            let inode = std::fs::symlink_metadata(path).unwrap().ino();
            let id = if i == 0 {
                1
            } else {
                inode.wrapping_add(inode_offset)
            };
            m.insert(inode, (fat::identity(magic, serial, mount), id));
        }
    });
    run()
}
