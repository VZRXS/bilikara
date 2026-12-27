// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The pictures of an H.264 file as they are, one access unit at a time
//! (`bm_copy_*`): a song that joins the composited stream undecoded.
use super::live_audio::{Unit, composite::EncodedUnit};
use super::*;
use std::{
    ffi::c_void,
    fs::File,
    mem::{size_of, transmute},
    ptr::NonNull,
};

/// What the file says about its pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopiedFacts {
    pub width: u32,
    pub height: u32,
    /// `profile_idc` and `level_idc`.
    pub profile: u32,
    pub level: u32,
    pub full_range: bool,
    /// Degrees clockwise that a player still has to turn.
    pub rotation: u32,
    /// 4:2:0 with 8 bits, what every receiver decodes.
    pub common_format: bool,
    /// Average bits per second, 0 when the file does not say.
    pub bit_rate: u32,
    /// Shown time of the first unit.
    pub start_us: i64,
    /// How much earlier than shown the first picture is decoded.
    pub reorder_us: i64,
}

#[repr(C)]
struct Info {
    schema: u32,
    size: u32,
    width: u32,
    height: u32,
    profile: i32,
    level: i32,
    full_range: u32,
    rotation: u32,
    common_format: u32,
    bit_rate: u32,
    start_us: i64,
    reorder_us: i64,
}
type Open = unsafe extern "C" fn(*const wire::Request, i64, *mut Info, *mut *mut c_void) -> u32;
type Next = unsafe extern "C" fn(*mut c_void, *mut Unit) -> u32;
type Key = unsafe extern "C" fn(*mut c_void, i64, *mut i64) -> u32;
type Close = unsafe extern "C" fn(*mut c_void);

pub struct CopiedVideo<'a> {
    handle: NonNull<c_void>,
    next: Next,
    key: Key,
    close: Close,
    facts: CopiedFacts,
    // Borrowed by C until close.
    _cancelled: Box<Callback<'a>>,
    _file: File,
    _descriptor: wire::Descriptor<'a>,
}

impl LibavMetadataProbe {
    fn copied(&self) -> Result<(Open, Next, Key, Close), ProbeError> {
        // SAFETY: only the trusted companion of this build is loaded; `Info`
        // carries its own size.
        unsafe {
            Ok((
                transmute::<*mut c_void, Open>(self._library.symbol(c"bm_copy_open_v1")?),
                transmute::<*mut c_void, Next>(self._library.symbol(c"bm_copy_next_v1")?),
                transmute::<*mut c_void, Key>(self._library.symbol(c"bm_copy_key_v1")?),
                transmute::<*mut c_void, Close>(self._library.symbol(c"bm_copy_close_v1")?),
            ))
        }
    }

    /// Starts at the key picture at or before `start_us`. Fails with
    /// `UnsupportedCodec` for anything but H.264.
    pub fn copied_video<'a>(
        &'a self,
        video: &Path,
        start_us: i64,
        stop: &'a AtomicBool,
    ) -> Result<CopiedVideo<'a>, ProbeError> {
        let (open, next, key, close) = self.copied()?;
        let file = open_input(video)?;
        let descriptor = self._library.descriptor(&file)?;
        let mut cancelled = Box::new(Callback::new(stop));
        let request = wire::Request {
            fd: descriptor.fd,
            cancelled: cancellation_callback,
            opaque: (&mut *cancelled as *mut Callback<'_>).cast(),
        };
        let mut info = Info {
            schema: 0,
            size: size_of::<Info>() as u32,
            width: 0,
            height: 0,
            profile: 0,
            level: 0,
            full_range: 0,
            rotation: 0,
            common_format: 0,
            bit_rate: 0,
            start_us: 0,
            reorder_us: 0,
        };
        let mut handle = std::ptr::null_mut();
        // SAFETY: every borrow outlives the returned value, which closes first.
        let status = unsafe { open(&request, start_us, &mut info, &mut handle) };
        if status != 0 {
            return Err(status_error(status, "copied video unavailable".into()));
        }
        let handle = NonNull::new(handle).ok_or_else(|| backend_error("no copied video"))?;
        let copied = CopiedVideo {
            handle,
            next,
            key,
            close,
            facts: CopiedFacts {
                width: info.width,
                height: info.height,
                profile: info.profile.max(0) as u32,
                level: info.level.max(0) as u32,
                full_range: info.full_range != 0,
                rotation: info.rotation,
                common_format: info.common_format != 0,
                bit_rate: info.bit_rate,
                start_us: info.start_us,
                reorder_us: info.reorder_us,
            },
            _cancelled: cancelled,
            _file: file,
            _descriptor: descriptor,
        };
        if info.schema != 1 || info.width == 0 || info.height == 0 || info.reorder_us < 0 {
            return Err(backend_error("invalid copied video"));
        }
        Ok(copied)
    }
}

impl CopiedVideo<'_> {
    pub fn facts(&self) -> CopiedFacts {
        self.facts
    }
    /// Shown time of the first key picture at or after `from_us`. The next
    /// picture stays the same.
    pub fn key_after(&mut self, from_us: i64) -> Result<Option<i64>, ProbeError> {
        let mut shown = i64::MAX;
        // SAFETY: the handle is open and used on this thread only.
        let status = unsafe { (self.key)(self.handle.as_ptr(), from_us, &mut shown) };
        if status != 0 {
            return Err(status_error(status, "song's key pictures".into()));
        }
        Ok((shown != i64::MAX).then_some(shown))
    }
    /// The next picture in decoding order; key pictures carry their
    /// parameter sets. `None` after the last one.
    pub fn next_unit(&mut self) -> Result<Option<EncodedUnit>, ProbeError> {
        let mut unit = Unit::default();
        // SAFETY: the handle is open and used on this thread only.
        let status = unsafe { (self.next)(self.handle.as_ptr(), &mut unit) };
        if status != 0 {
            return Err(status_error(status, "copied video failed".into()));
        }
        // SAFETY: C keeps the picture until the following call.
        unsafe { unit.take() }
    }
}
impl Drop for CopiedVideo<'_> {
    fn drop(&mut self) {
        // SAFETY: closed once, before what it borrows.
        unsafe { (self.close)(self.handle.as_ptr()) }
    }
}
// Raw handles keep it on its thread: the companion is thread-affine on Windows.

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{path::PathBuf, sync::atomic::Ordering};

    fn companion() -> LibavMetadataProbe {
        let path = std::env::var_os("BILIKARA_TEST_CAST_COMPANION").expect("same-build companion");
        unsafe { LibavMetadataProbe::load(Path::new(&path)) }.unwrap()
    }
    fn fixture(name: &str) -> PathBuf {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let near = root
            .join("src/native_host/cast_session/fixtures")
            .join(name);
        if near.exists() {
            return near;
        }
        root.parent()
            .unwrap()
            .join("tests/fixtures/bbdown")
            .join(name)
    }
    fn units(video: &mut CopiedVideo<'_>) -> Vec<EncodedUnit> {
        std::iter::from_fn(|| video.next_unit().unwrap()).collect()
    }
    fn nals(unit: &[u8]) -> Vec<u8> {
        let starts = unit.windows(4).filter(|w| w[..3] == [0, 0, 1]);
        starts.map(|w| w[3] & 0x1f).collect()
    }

    #[test]
    #[ignore = "requires an L2 companion"]
    fn a_songs_own_pictures_come_out_whole_and_in_order() {
        let probe = companion();
        let stop = AtomicBool::new(false);
        for name in ["keyframes-30s.mp4", "video-reordered-start.mp4"] {
            let path = fixture(name);
            let mut video = probe.copied_video(&path, 0, &stop).unwrap();
            let facts = video.facts();
            assert!(facts.common_format && facts.level > 0, "{name}: {facts:?}");
            let all = units(&mut video);
            assert_eq!((all[0].pts_us, all[0].key), (facts.start_us, true));
            assert_eq!(all[0].pts_us - all[0].dts_us, facts.reorder_us);
            assert!(all.windows(2).all(|u| u[0].dts_us < u[1].dts_us), "{name}");
            for unit in all.iter().filter(|u| u.key) {
                let nals = nals(&unit.data);
                assert!(nals.contains(&7) && nals.contains(&8), "{name}: {nals:?}");
            }
            assert!(
                video.next_unit().unwrap().is_none(),
                "the end stays the end"
            );
        }
    }

    #[test]
    #[ignore = "requires an L2 companion"]
    fn the_next_key_picture_is_found_without_losing_the_place() {
        let probe = companion();
        let stop = AtomicBool::new(false);
        // test:cast-l1 gives one with groups that open with earlier pictures.
        let open = std::env::var_os("BILIKARA_TEST_CAST_VIDEO").map(PathBuf::from);
        for path in open.into_iter().chain([fixture("keyframes-30s.mp4")]) {
            let all = units(&mut probe.copied_video(&path, 0, &stop).unwrap());
            let keys: Vec<i64> = all.iter().filter(|u| u.key).map(|u| u.pts_us).collect();
            assert!(keys.len() > 2);
            let mut video = probe.copied_video(&path, 0, &stop).unwrap();
            let mut read = Vec::new();
            for (index, key) in keys.iter().enumerate() {
                assert_eq!(video.key_after(key - 1).unwrap(), Some(*key));
                read.extend(video.next_unit().unwrap());
                let following = keys.get(index + 1).copied();
                assert_eq!(video.key_after(key + 1).unwrap(), following);
                read.extend(video.next_unit().unwrap());
            }
            read.extend(units(&mut video));
            assert_eq!(read, all);
            assert_eq!(video.key_after(0).unwrap(), Some(keys[0]));
            assert!(video.next_unit().unwrap().is_none());
        }
    }

    #[test]
    #[ignore = "requires an L2 companion"]
    fn a_start_in_mid_song_goes_back_to_a_key_picture_and_cancels() {
        let probe = companion();
        let stop = AtomicBool::new(false);
        let path = fixture("keyframes-30s.mp4");
        let all = units(&mut probe.copied_video(&path, 0, &stop).unwrap());
        let keys: Vec<i64> = all.iter().filter(|u| u.key).map(|u| u.pts_us).collect();
        assert!(keys.len() > 2);
        let wanted = keys[1] + 100_000;
        let mut video = probe.copied_video(&path, wanted, &stop).unwrap();
        assert_eq!(video.facts().start_us, keys[1]);
        assert_eq!(video.next_unit().unwrap().unwrap().pts_us, keys[1]);
        stop.store(true, Ordering::Release);
        assert!(matches!(video.next_unit(), Err(ProbeError::Cancelled)));
        let stop = AtomicBool::new(false);
        let audio = probe.copied_video(&fixture("audio-30s.m4a"), 0, &stop);
        assert!(audio.is_err());
    }
}
