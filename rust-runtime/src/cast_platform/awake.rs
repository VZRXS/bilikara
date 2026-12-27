// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A computer that casts shows and plays nothing itself, so its system takes it
//! for idle and sleeps, and the receiver loses the song. The request lives as long
//! as the connection. The screen may still go dark. Phones have their own leases.

#[cfg(windows)]
mod system {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
        System::{
            Power::{
                PowerClearRequest, PowerCreateRequest, PowerRequestSystemRequired, PowerSetRequest,
            },
            Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0},
        },
    };

    pub struct Request(isize);
    impl Request {
        pub fn new(reason: &str) -> Option<Self> {
            let mut text: Vec<u16> = reason.encode_utf16().chain(Some(0)).collect();
            let context = REASON_CONTEXT {
                Version: 0,
                Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
                Reason: REASON_CONTEXT_0 {
                    SimpleReasonString: text.as_mut_ptr(),
                },
            };
            // SAFETY: the context and its text are read during the call only; the
            // handle belongs to this value, which closes it once.
            unsafe {
                let handle = PowerCreateRequest(&context);
                if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                    return None;
                }
                let request = Self(handle as isize);
                (PowerSetRequest(handle, PowerRequestSystemRequired) != 0).then_some(request)
            }
        }
    }
    impl Drop for Request {
        fn drop(&mut self) {
            // SAFETY: see `new`. Clearing a request that was not set does nothing.
            unsafe {
                PowerClearRequest(self.0 as HANDLE, PowerRequestSystemRequired);
                CloseHandle(self.0 as HANDLE);
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use std::ffi::{CString, c_char, c_void};

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPMAssertionCreateWithName(
            kind: *const c_void,
            level: u32,
            name: *const c_void,
            id: *mut u32,
        ) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(
            allocator: *const c_void,
            text: *const c_char,
            encoding: u32,
        ) -> *const c_void;
        fn CFRelease(value: *const c_void);
    }
    const UTF8: u32 = 0x0800_0100;
    const ON: u32 = 255;

    struct Text(*const c_void);
    impl Text {
        fn new(text: &str) -> Option<Self> {
            let text = CString::new(text).ok()?;
            // SAFETY: the C string outlives the call, which copies it.
            let value = unsafe { CFStringCreateWithCString(std::ptr::null(), text.as_ptr(), UTF8) };
            (!value.is_null()).then_some(Self(value))
        }
    }
    impl Drop for Text {
        fn drop(&mut self) {
            // SAFETY: created by `new` and released once.
            unsafe { CFRelease(self.0) };
        }
    }

    pub struct Request(u32);
    impl Request {
        pub fn new(reason: &str) -> Option<Self> {
            let (kind, name) = (Text::new("PreventUserIdleSystemSleep")?, Text::new(reason)?);
            let mut id = 0;
            // SAFETY: both strings live through the call; the ID is this value's own.
            let result = unsafe { IOPMAssertionCreateWithName(kind.0, ON, name.0, &mut id) };
            (result == 0).then_some(Self(id))
        }
    }
    impl Drop for Request {
        fn drop(&mut self) {
            // SAFETY: created by `new` and released once.
            unsafe { IOPMAssertionRelease(self.0) };
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    pub struct Request;
    impl Request {
        pub fn new(_reason: &str) -> Option<Self> {
            None
        }
    }
}

/// Without it casting works as before, so a refusal is no error.
pub(super) struct Awake(#[allow(dead_code)] Option<system::Request>);
impl Awake {
    pub(super) fn new() -> Self {
        Self(system::Request::new("bilikara casts to a TV"))
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::system::Request;
    use std::process::Command;

    // The lists of the system itself; on Windows only an administrator may read it.
    fn requests() -> Option<String> {
        let output = if cfg!(windows) {
            Command::new("powercfg").arg("/requests").output()
        } else {
            Command::new("pmset").args(["-g", "assertions"]).output()
        }
        .unwrap();
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    #[test]
    fn the_system_knows_the_request_until_it_is_dropped() {
        let reason = format!("bilikara test {}", std::process::id());
        let request = Request::new(&reason).expect("the system takes the request");
        let Some(during) = requests() else {
            eprintln!("skipped: only an administrator may list the power requests");
            return;
        };
        assert!(during.contains(&reason), "{during}");
        drop(request);
        let after = requests().unwrap();
        assert!(!after.contains(&reason), "{after}");
    }
}
