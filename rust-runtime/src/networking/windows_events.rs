// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The monitor thread owns registration and drains callbacks before it exits.
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::NetworkManagement::IpHelper::{
    CancelMibChangeNotify2, MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE, NotifyIpInterfaceChange,
};
use windows_sys::Win32::Networking::WinSock::AF_INET;

pub(crate) struct Registration(HANDLE);
pub(crate) fn subscribe() -> Option<Registration> {
    let mut handle = null_mut();
    // SAFETY: no context is borrowed; on success only the monitor owns the handle.
    let status =
        unsafe { NotifyIpInterfaceChange(AF_INET, Some(changed), null(), false, &mut handle) };
    if status == 0 && !handle.is_null() {
        Some(Registration(handle))
    } else {
        None
    }
}
unsafe extern "system" fn changed(
    _: *const c_void,
    _: *const MIB_IPINTERFACE_ROW,
    _: MIB_NOTIFICATION_TYPE,
) {
    crate::native_host::windows_network_changed();
}
impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: runs on the monitor thread, outside the callback and its locks.
        unsafe {
            CancelMibChangeNotify2(self.0);
        }
    }
}

#[cfg(test)]
#[test]
fn register_and_release_ipv4_interface_notification() {
    drop(subscribe().expect("IPv4 interface notifications"));
    drop(subscribe().expect("registration works after cancellation"));
}
