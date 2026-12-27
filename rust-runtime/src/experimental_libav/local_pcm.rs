// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! An owned, thread-confined PCM stream from the bundled libav companion.
use super::{LibavMetadataProbe, wire};
use std::{
    cell::Cell,
    ffi::c_void,
    fs::File,
    mem::transmute,
    path::Path,
    ptr::NonNull,
    time::{Duration, Instant},
};

#[cfg(not(target_os = "windows"))]
use std::os::fd::AsRawFd;

type Open = unsafe extern "C" fn(*const wire::Request) -> *mut c_void;
type Read = unsafe extern "C" fn(*mut c_void, i64, u32, f32, *mut f32) -> i32;
type End = unsafe extern "C" fn(*mut c_void) -> i64;
type Close = unsafe extern "C" fn(*mut c_void);

pub struct LocalPcm {
    handle: NonNull<c_void>,
    read: Read,
    end: End,
    close: Close,
    deadline: Box<Cell<Instant>>,
    _file: File,
    // Close the CRT descriptor before unloading the companion.
    #[cfg(target_os = "windows")]
    _descriptor: wire::OwnedDescriptor,
    _library: LibavMetadataProbe,
}

extern "C" fn expired(opaque: *mut c_void) -> i32 {
    // The stream owns this stable allocation and never leaves its media thread.
    i32::from(Instant::now() >= unsafe { &*opaque.cast::<Cell<Instant>>() }.get())
}

impl LocalPcm {
    pub fn available(path: &Path) -> bool {
        // Only the shell-negotiated native companion is supplied in production.
        unsafe { LibavMetadataProbe::load(path) }.is_ok_and(|probe| Self::symbols(&probe).is_some())
    }

    fn symbols(probe: &LibavMetadataProbe) -> Option<(Open, Read, End, Close)> {
        // The private v1 ABI has fixed signatures. The probe already admitted
        // this library and checked its runtime versions and build identity.
        unsafe {
            Some((
                transmute::<*mut c_void, Open>(
                    probe._library.symbol(c"bm_local_pcm_open_v1").ok()?,
                ),
                transmute::<*mut c_void, Read>(
                    probe._library.symbol(c"bm_local_pcm_read_v1").ok()?,
                ),
                transmute::<*mut c_void, End>(probe._library.symbol(c"bm_local_pcm_end_v1").ok()?),
                transmute::<*mut c_void, Close>(
                    probe._library.symbol(c"bm_local_pcm_close_v1").ok()?,
                ),
            ))
        }
    }

    pub fn open(path: &Path, file: File) -> Option<Self> {
        let library = unsafe { LibavMetadataProbe::load(path) }.ok()?;
        let (open, read, end, close) = Self::symbols(&library)?;
        let deadline = Box::new(Cell::new(Instant::now() + Duration::from_secs(5)));
        #[cfg(target_os = "windows")]
        let descriptor = unsafe {
            // The C stream borrows this descriptor through close. LocalPcm
            // drops it before its library; on open failure it drops first too.
            library._library.descriptor(&file).ok()?.into_owned()
        };
        #[cfg(target_os = "windows")]
        let fd = descriptor.fd;
        #[cfg(not(target_os = "windows"))]
        let fd = file.as_raw_fd();
        let request = wire::Request {
            fd,
            cancelled: expired,
            opaque: (&*deadline as *const Cell<Instant>).cast_mut().cast(),
        };
        let handle = NonNull::new(unsafe { open(&request) })?;
        Some(Self {
            handle,
            read,
            end,
            close,
            deadline,
            _file: file,
            #[cfg(target_os = "windows")]
            _descriptor: descriptor,
            _library: library,
        })
    }

    pub fn end_frames(&self) -> i64 {
        unsafe { (self.end)(self.handle.as_ptr()) }
    }

    pub fn read(&mut self, start: i64, key: f32, output: &mut [f32]) -> bool {
        if output.is_empty() || !output.len().is_multiple_of(2) || output.len() > 8192 {
            return false;
        }
        self.deadline.set(Instant::now() + Duration::from_secs(2));
        let status = unsafe {
            (self.read)(
                self.handle.as_ptr(),
                start,
                (output.len() / 2) as u32,
                key,
                output.as_mut_ptr(),
            )
        };
        status == 0 && output.iter().all(|sample| sample.is_finite())
    }
}

impl Drop for LocalPcm {
    fn drop(&mut self) {
        unsafe {
            (self.close)(self.handle.as_ptr());
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires companion built from this checkout and AAC/FLAC tone fixtures"]
fn local_pcm_decodes_and_restarts_at_sample_offsets_with_native_pitch() {
    let path = std::env::var_os("BILIKARA_TEST_LIBAV_COMPANION").unwrap();
    let path = Path::new(&path);
    assert!(LocalPcm::available(path));
    for env in ["BILIKARA_TEST_LOCAL_AAC", "BILIKARA_TEST_LOCAL_FLAC"] {
        let file = File::open(std::env::var_os(env).unwrap()).unwrap();
        let mut pcm = LocalPcm::open(path, file).unwrap();
        assert!((94_000..=98_000).contains(&pcm.end_frames()), "{env}");
        let mut block = [0.0f32; 960];
        assert!(pcm.read(-4800, 0.0, &mut block));
        assert!(block.iter().all(|s| s.abs() < 0.001));
        for (start, key, hz) in [(9600, 0.0, 440.0), (4800, 5.0, 587.33)] {
            let mut observed = Vec::new();
            for index in 0..60 {
                assert!(pcm.read(start + index * 480, key, &mut block));
                observed.extend(block.iter().step_by(2).copied());
            }
            let stable = &observed[9600..];
            let frequency = stable
                .windows(2)
                .filter(|v| v[0] <= 0.0 && v[1] > 0.0)
                .count() as f32
                * 48000.0
                / stable.len() as f32;
            assert!(
                (frequency - hz).abs() < 12.0,
                "{env} {frequency} Hz (expected {hz})"
            );
        }
    }
}
