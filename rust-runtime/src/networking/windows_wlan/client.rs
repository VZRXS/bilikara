// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Typed ownership for WLAN service buffers, handles and notification lifetimes.
use super::*;
use std::ffi::c_void;
use std::ptr::{NonNull, addr_of, null, null_mut};
use std::sync::mpsc::{self, Receiver, SyncSender};
use windows::Security::Authorization::AppCapabilityAccess::{
    AppCapability, AppCapabilityAccessStatus,
};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_NOT_SUPPORTED, ERROR_SERVICE_NOT_ACTIVE, HANDLE,
};
use windows_sys::Win32::NetworkManagement::Ndis::{NDIS_OBJECT_HEADER, NDIS_OBJECT_TYPE_DEFAULT};
use windows_sys::Win32::NetworkManagement::WiFi::*;
use windows_sys::core::GUID;

// Windows SDK 10.0.26100 wlanapi.h. windows-sys 0.61 stops at opcode 18.
// Unlike current_connection and WlanGetNetworkBssList, this opcode never
// requests identifiers or location. Do not retry via the old API on failure.
const REALTIME_QUALITY: WLAN_INTF_OPCODE = 19;

#[repr(C)]
struct LinkInfo {
    id: u8,
    frequency: u32,
    bandwidth: u32,
    rssi: i32,
    rates: WLAN_RATE_SET,
}

#[repr(C)]
struct ConnectionQuality {
    phy: DOT11_PHY_TYPE,
    quality: u32,
    rx_kbps: u32,
    tx_kbps: u32,
    mlo: i32,
    links: u32,
    first: LinkInfo,
}

fn pacing_opcode(build: Option<u32>) -> Option<WLAN_INTF_OPCODE> {
    (build? >= 26100).then_some(REALTIME_QUALITY)
}

fn realtime_link(tx_kbps: u32, frequency: u32, links: u32, mlo: i32) -> Option<(u32, u32)> {
    // SDK member name says MHz, Microsoft Learn documents kHz.
    let mhz = if frequency >= 1_000_000 {
        frequency / 1000
    } else {
        frequency
    };
    let tx = tx_kbps / 1000;
    (links == 1 && mlo == 0 && band(mhz).is_some() && tx > 0).then_some((mhz, tx))
}

fn status(code: u32) -> Result<(), SwitchError> {
    match code {
        0 => Ok(()),
        ERROR_ACCESS_DENIED => Err(SwitchError::Permission),
        ERROR_NOT_SUPPORTED | ERROR_SERVICE_NOT_ACTIVE => Err(SwitchError::Unsupported),
        _ => Err(SwitchError::Failed),
    }
}

// Starting in 24H2, even reading the current connection can raise a one-time
// location prompt. CheckAccess itself never requests consent. Older builds
// support these desktop WLAN calls without the wiFiControl capability.
fn check_wifi_access() -> Result<(), SwitchError> {
    if crate::networking::windows_version().is_some_and(|(_, _, build)| build < 26100) {
        return Ok(());
    }
    let access =
        AppCapability::Create(windows::core::h!("wiFiControl")).and_then(|cap| cap.CheckAccess());
    if access == Ok(AppCapabilityAccessStatus::Allowed) {
        Ok(())
    } else {
        Err(SwitchError::Permission)
    }
}

struct Buffer<T>(NonNull<T>);
impl<T> Buffer<T> {
    fn owned(ptr: *mut T) -> Result<Self, SwitchError> {
        NonNull::new(ptr).map(Self).ok_or(SwitchError::Failed)
    }
}
impl<T> Drop for Buffer<T> {
    fn drop(&mut self) {
        // SAFETY: these pointers come only from successful allocating WLAN queries.
        unsafe { WlanFreeMemory(self.0.as_ptr().cast()) }
    }
}

pub(super) struct Client {
    handle: HANDLE,
    sink: Option<Box<Sink>>,
}
struct Sink {
    link: Link,
    connecting: bool,
    sender: SyncSender<bool>,
}
unsafe extern "system" fn callback(data: *mut L2_NOTIFICATION_DATA, context: *mut c_void) {
    // SAFETY: WLAN supplies data for this callback; Client::drop drains all
    // callbacks before dropping the boxed sink. Never keep WLAN's data pointer.
    let (Some(data), Some(sink)) = (unsafe { data.as_ref() }, unsafe {
        context.cast::<Sink>().as_ref()
    }) else {
        return;
    };
    if data.NotificationSource == WLAN_NOTIFICATION_SOURCE_ACM
        && same_guid(&data.InterfaceGuid, &sink.link.interface)
    {
        let code = data.NotificationCode as i32;
        let success = if sink.connecting {
            if (code != wlan_notification_acm_connection_complete
                && code != wlan_notification_acm_connection_attempt_fail)
                || data.pData.is_null()
                || (data.dwDataSize as usize)
                    < std::mem::offset_of!(WLAN_CONNECTION_NOTIFICATION_DATA, dwFlags)
            {
                return;
            }
            // SAFETY: only read the fixed prefix through wlanReasonCode. The
            // service owns this possibly variable-length allocation during the callback.
            let (profile, ssid, reason) = unsafe {
                let notice = data.pData.cast::<WLAN_CONNECTION_NOTIFICATION_DATA>();
                (
                    addr_of!((*notice).strProfileName).read_unaligned(),
                    addr_of!((*notice).dot11Ssid).read_unaligned(),
                    addr_of!((*notice).wlanReasonCode).read_unaligned(),
                )
            };
            if !profile.starts_with(&sink.link.profile)
                || ssid.ucSSID.get(..ssid.uSSIDLength as usize) != Some(&sink.link.ssid)
            {
                return;
            }
            code == wlan_notification_acm_connection_complete && reason == WLAN_REASON_CODE_SUCCESS
        } else if code == wlan_notification_acm_scan_complete {
            true
        } else if code == wlan_notification_acm_scan_fail {
            false
        } else {
            return;
        };
        let _ = sink.sender.try_send(success);
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: the handle is exclusively owned. Close discards pending notices
        // and waits for active callbacks. No callback runs a WLAN function.
        unsafe {
            WlanCloseHandle(self.handle, null());
        }
    }
}
impl Client {
    pub fn open() -> Result<Self, SwitchError> {
        let mut handle = null_mut();
        let mut version = 0;
        // SAFETY: two writable output slots and the documented client version.
        status(unsafe { WlanOpenHandle(2, null(), &mut version, &mut handle) })?;
        Ok(Self { handle, sink: None })
    }
    pub(super) fn pacing_link(&self, interface: GUID) -> Option<(u32, u32)> {
        let opcode = pacing_opcode(crate::networking::windows_version().map(|v| v.2))?;
        let mut raw = null_mut();
        let mut size = 0;
        // SAFETY: The output pointer and length are valid for the call.
        status(unsafe {
            WlanQueryInterface(
                self.handle,
                &interface,
                opcode,
                null(),
                &mut size,
                &mut raw,
                null_mut(),
            )
        })
        .ok()?;
        let buffer = Buffer::owned(raw.cast::<ConnectionQuality>()).ok()?;
        if (size as usize) < size_of::<ConnectionQuality>() {
            return None;
        }
        // SAFETY: fixed SDK header and first link fit in this WLAN allocation.
        // No trailing links or identifiers are accessed.
        let q = unsafe { buffer.0.as_ref() };
        realtime_link(q.tx_kbps, q.first.frequency, q.links, q.mlo)
    }
    pub fn connected(&self) -> Result<Link, SwitchError> {
        let mut raw = null_mut();
        // SAFETY: raw receives the WLAN-allocated interface list.
        status(unsafe { WlanEnumInterfaces(self.handle, null(), &mut raw) })?;
        let list = Buffer::owned(raw)?;
        // SAFETY: the WLAN list contains dwNumberOfItems consecutive entries.
        let entries = unsafe {
            let ptr = list.0.as_ptr();
            let count = (*ptr).dwNumberOfItems as usize;
            if count > 1024 {
                return Err(SwitchError::Failed);
            }
            std::slice::from_raw_parts(
                addr_of!((*ptr).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>(),
                count,
            )
        };
        for entry in entries
            .iter()
            .filter(|e| e.isState == wlan_interface_state_connected)
        {
            match self.link(entry.InterfaceGuid) {
                Ok(link) => return Ok(link),
                Err(SwitchError::Permission) => return Err(SwitchError::Permission),
                Err(_) => continue,
            }
        }
        Err(SwitchError::Unsupported)
    }
    pub fn link(&self, interface: GUID) -> Result<Link, SwitchError> {
        check_wifi_access()?;
        let mut raw = null_mut();
        let mut size = 0;
        // SAFETY: this opcode returns a WLAN_CONNECTION_ATTRIBUTES allocation.
        status(unsafe {
            WlanQueryInterface(
                self.handle,
                &interface,
                wlan_intf_opcode_current_connection,
                null(),
                &mut size,
                &mut raw,
                null_mut(),
            )
        })?;
        let buffer = Buffer::owned(raw.cast::<WLAN_CONNECTION_ATTRIBUTES>())?;
        if (size as usize) < size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
            return Err(SwitchError::Failed);
        }
        // SAFETY: type and length checked above. Copy while the buffer is live.
        let data = unsafe { buffer.0.as_ref() };
        let a = &data.wlanAssociationAttributes;
        if data.isState != wlan_interface_state_connected
            || a.dot11BssType != dot11_BSS_type_infrastructure
        {
            return Err(SwitchError::Unsupported);
        }
        let len = a.dot11Ssid.uSSIDLength as usize;
        let ssid = a
            .dot11Ssid
            .ucSSID
            .get(..len)
            .filter(|s| !s.is_empty())
            .ok_or(SwitchError::Failed)?
            .to_vec();
        let end = data
            .strProfileName
            .iter()
            .position(|v| *v == 0)
            .ok_or(SwitchError::Failed)?;
        let profile = data.strProfileName[..=end].to_vec();
        Ok(Link {
            interface,
            ssid,
            profile,
            bssid: a.dot11Bssid,
            secure: data.wlanSecurityAttributes.bSecurityEnabled != 0,
        })
    }
    fn notifications(
        &mut self,
        link: &Link,
        connecting: bool,
    ) -> Result<Receiver<bool>, SwitchError> {
        let (sender, rx) = mpsc::sync_channel(64);
        let sink = Box::new(Sink {
            link: link.clone(),
            connecting,
            sender,
        });
        // SAFETY: the sink address is stable until this client closes.
        status(unsafe {
            WlanRegisterNotification(
                self.handle,
                WLAN_NOTIFICATION_SOURCE_ACM,
                0,
                Some(callback),
                (&*sink as *const Sink).cast(),
                null(),
                null_mut(),
            )
        })?;
        self.sink = Some(sink);
        Ok(rx)
    }
    pub fn scan(&mut self, link: &Link, deadline: Instant) -> Result<Vec<Radio>, SwitchError> {
        if Instant::now() >= deadline {
            return Err(SwitchError::Failed);
        }
        let rx = self.notifications(link, false)?;
        // SAFETY: interface is from the service. No custom probe data is sent.
        status(unsafe { WlanScan(self.handle, &link.interface, null(), null(), null()) })?;
        let scan_end = deadline.min(Instant::now() + Duration::from_secs(4));
        if rx.recv_timeout(scan_end.saturating_duration_since(Instant::now())) == Ok(false) {
            return Err(SwitchError::Failed);
        }
        self.bss(link)
    }
    pub fn bss(&self, link: &Link) -> Result<Vec<Radio>, SwitchError> {
        let ssid = link.native_ssid();
        let mut raw = null_mut();
        // SAFETY: filter by the connected SSID, BSS type and security class.
        status(unsafe {
            WlanGetNetworkBssList(
                self.handle,
                &link.interface,
                &ssid,
                dot11_BSS_type_infrastructure,
                i32::from(link.secure),
                null(),
                &mut raw,
            )
        })?;
        let buffer = Buffer::owned(raw)?;
        // SAFETY: validate the flexible array against its allocation size before
        // accessing entries. Packet information elements are never parsed.
        let entries = unsafe {
            let ptr = buffer.0.as_ptr();
            let count = (*ptr).dwNumberOfItems as usize;
            let available = ((*ptr).dwTotalSize as usize)
                .saturating_sub(std::mem::offset_of!(WLAN_BSS_LIST, wlanBssEntries));
            if count > 4096 || count > available / size_of::<WLAN_BSS_ENTRY>() {
                return Err(SwitchError::Failed);
            }
            std::slice::from_raw_parts(
                addr_of!((*ptr).wlanBssEntries).cast::<WLAN_BSS_ENTRY>(),
                count,
            )
        };
        Ok(radios(entries, link))
    }
    pub fn associate(
        &mut self,
        original: &Link,
        target: [u8; 6],
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<(), SwitchError> {
        if Instant::now() >= deadline || cancel.is_cancelled() {
            return Err(SwitchError::Failed);
        }
        let rx = self.notifications(original, true)?;
        let mut ssid = original.native_ssid();
        let mut desired = DOT11_BSSID_LIST {
            Header: NDIS_OBJECT_HEADER {
                Type: NDIS_OBJECT_TYPE_DEFAULT as u8,
                Revision: DOT11_BSSID_LIST_REVISION_1 as u8,
                Size: size_of::<DOT11_BSSID_LIST>() as u16,
            },
            uNumOfEntries: 1,
            uTotalNumOfEntries: 1,
            BSSIDs: target,
        };
        let parameters = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: original.profile.as_ptr(),
            pDot11Ssid: &mut ssid,
            pDesiredBssidList: &mut desired,
            dot11BssType: dot11_BSS_type_infrastructure,
            dwFlags: 0,
        };
        // SAFETY: profile is NUL terminated; both single-entry buffers remain
        // valid through the API call. WLAN copies the asynchronous request.
        status(unsafe { WlanConnect(self.handle, &original.interface, &parameters, null()) })?;
        verify_connection(original, target, deadline, cancel, &rx, || {
            self.link(original.interface)
        })
    }
}

fn verify_connection(
    original: &Link,
    target: [u8; 6],
    deadline: Instant,
    cancel: &CancellationToken,
    rx: &Receiver<bool>,
    actual: impl FnOnce() -> Result<Link, SwitchError>,
) -> Result<(), SwitchError> {
    while !cancel.is_cancelled() && Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left.min(Duration::from_millis(200))) {
            Ok(true) if !cancel.is_cancelled() => {
                let link = actual()?;
                return if original.same_profile(&link) && link.bssid == target {
                    Ok(())
                } else {
                    Err(SwitchError::Failed)
                };
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            _ => return Err(SwitchError::Failed),
        }
    }
    Err(SwitchError::Failed)
}

fn radios(entries: &[WLAN_BSS_ENTRY], link: &Link) -> Vec<Radio> {
    let mut rows = std::collections::BTreeMap::new();
    for e in entries {
        if e.dot11Ssid.ucSSID.get(..e.dot11Ssid.uSSIDLength as usize) != Some(link.ssid.as_slice())
            || e.dot11BssType != dot11_BSS_type_infrastructure
            || !valid_bssid(e.dot11Bssid)
        {
            continue;
        }
        let radio = Radio {
            bssid: e.dot11Bssid,
            rssi: e.lRssi,
            frequency: e.ulChCenterFrequency / 1000,
        };
        rows.entry(e.dot11Bssid)
            .and_modify(|r: &mut Radio| {
                if radio.rssi > r.rssi {
                    *r = radio;
                }
            })
            .or_insert(radio);
    }
    rows.into_values().collect()
}

#[cfg(test)]
mod tests;
