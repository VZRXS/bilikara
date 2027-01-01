// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Optional bm_video_*_v1 ABI. Only borrowed, synchronous, positional I/O
//! crosses this boundary. All callback contexts live until the call returns.
use super::*;
use crate::experimental_libav::{convert_metadata, wire};
use bilikara_rust::local_cache::SplitReads;
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    mem::{size_of, transmute},
    panic::{AssertUnwindSafe, catch_unwind},
};

type ReadAt = extern "C" fn(*mut c_void, i64, *mut u8, u32) -> i32;
#[repr(C)]
struct Input {
    opaque: *mut c_void,
    read_at: ReadAt,
    cancelled: extern "C" fn(*mut c_void) -> i32,
    packet: extern "C" fn(*mut c_void),
    length: i64,
    measure: u32,
}

#[repr(C)]
struct Tags {
    is_default: u32,
    attached_picture: u32,
    rotation_deg: i32,
    title: wire::Text<128>,
    language: wire::Text<128>,
    pixel_format: wire::Text<128>,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct Start {
    pub source_start_us: i64,
    pub skip_samples: u32,
    pub silence_samples: u32,
    pub status: u32,
}

#[repr(C)]
struct Metadata {
    metadata: wire::ProbeResult,
    tags: [Tags; wire::MAX_STREAMS],
    starts: [Start; wire::MAX_STREAMS],
}

#[repr(C)]
struct Output {
    opaque: *mut c_void,
    read_at: ReadAt,
    write_at: extern "C" fn(*mut c_void, i64, *const u8, u32) -> i32,
    check_extent: extern "C" fn(*mut c_void, i64) -> i32,
    index: u32,
    action: u32,
    codec: wire::Text<128>,
    start: Start,
    lead_us: i64,
}

/// BM_VIDEO_RETRY_AAC applies only to an unpublishable copy summary.
pub(super) const RETRY_AAC: u32 = 12;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub(super) struct Summary {
    pub packets: u64,
    pub payload_bytes: u64,
    pub start_us: i64,
    pub first_frame_duration_us: i64,
    pub max_frame_duration_us: i64,
    pub status: u32,
}

#[repr(C)]
struct Frame {
    rgb: *mut u8,
    capacity: u32,
    width: u32,
    height: u32,
    pts_us: i64,
    end_us: i64,
}

#[repr(C)]
#[derive(Default, PartialEq, Eq)]
struct Info {
    schema: u32,
    input_size: u32,
    metadata_size: u32,
    output_size: u32,
    summary_size: u32,
    frame_size: u32,
}
type GetInfo = unsafe extern "C" fn(u32, *mut Info) -> u32;
type Probe = unsafe extern "C" fn(*const Input, *mut Metadata) -> u32;
type Split = unsafe extern "C" fn(*const Input, *const Output, u32, *mut Summary) -> u32;
type GetFrame = unsafe extern "C" fn(*const Input, u32, *mut Frame) -> u32;

pub(super) struct Api<'a> {
    owner: &'a LibavMetadataProbe,
    probe: Probe,
    split: Split,
    frame: GetFrame,
}

pub(super) struct Call<'a> {
    input: LocalInput<'a>,
    cancel: &'a AtomicBool,
    progress: &'a LocalProgress,
    split_reads: Option<RefCell<SplitReads>>,
    error: Cell<Option<LocalError>>,
    limit: u64,
    total: Cell<u64>,
}

impl<'a> Call<'a> {
    pub(super) fn new(
        input: LocalInput<'a>,
        cancel: &'a AtomicBool,
        progress: &'a LocalProgress,
        limit: u64,
    ) -> Self {
        Self {
            input,
            cancel,
            progress,
            // Only the split has an output budget. Timing measurement and
            // probing report activity through the same input callback.
            split_reads: (limit != 0).then(RefCell::default),
            error: Cell::new(None),
            limit,
            total: Cell::new(0),
        }
    }

    fn raw(&self) -> Input {
        Input {
            opaque: std::ptr::from_ref(self).cast_mut().cast(),
            read_at: read_source,
            cancelled,
            packet,
            length: self.input.length as i64,
            measure: 0,
        }
    }

    pub(super) fn check(&self, status: u32) -> Result<()> {
        check_cancel(self.cancel)?;
        if let Some(error) = self.error.get() {
            return Err(error);
        }
        Err(match status {
            0 => return Ok(()),
            1 => LocalError::Unavailable,
            2 => LocalError::InvalidRequest,
            3 | 8 => LocalError::Read,
            4 => LocalError::UnsupportedFormat,
            5 => LocalError::UnsupportedCodec,
            6 | 7 => LocalError::InvalidMedia,
            9 => LocalError::Cancelled,
            11 => LocalError::UnsupportedLayout,
            _ => LocalError::BackendFailure,
        })
    }

    fn transfer(&self, job: impl FnOnce() -> Result<usize>) -> i32 {
        if self.cancel.load(Ordering::Relaxed) || self.error.get().is_some() {
            return -1;
        }
        match catch_unwind(AssertUnwindSafe(job)).unwrap_or(Err(LocalError::BackendFailure)) {
            Ok(n) => n as i32,
            Err(err) => {
                self.error.set(Some(err));
                -1
            }
        }
    }
}

extern "C" fn cancelled(opaque: *mut c_void) -> i32 {
    // SAFETY: Input is produced by Call::raw. C never retains this pointer.
    let call = unsafe { &*opaque.cast::<Call<'_>>() };
    i32::from(call.cancel.load(Ordering::Relaxed))
}

extern "C" fn packet(opaque: *mut c_void) {
    // SAFETY: same borrowed input as cancelled. Atomic increments cannot panic.
    let call = unsafe { &*opaque.cast::<Call<'_>>() };
    call.progress.packets.fetch_add(1, Ordering::Relaxed);
}

struct Target<'a> {
    call: &'a Call<'a>,
    file: File,
    length: Cell<u64>,
}

fn within(pos: i64, size: u32, length: u64) -> Result<u64> {
    if pos < 0 || size == 0 || size > i32::MAX as u32 || pos as u64 + size as u64 > length {
        return Err(LocalError::InvalidRequest);
    }
    Ok(pos as u64)
}

fn read(file: &File, pos: u64, dst: *mut u8, size: u32, counter: &AtomicU64) -> Result<usize> {
    if dst.is_null() {
        return Err(LocalError::BackendFailure);
    }
    // SAFETY: the companion provides a writable AVIO buffer for this call.
    // Both callers check size against the cursor window and i32::MAX.
    let buf = unsafe { std::slice::from_raw_parts_mut(dst, size as usize) };
    #[cfg(unix)]
    let result = std::os::unix::fs::FileExt::read_at(file, buf, pos);
    #[cfg(windows)]
    let result = std::os::windows::fs::FileExt::seek_read(file, buf, pos);
    match result {
        Ok(n) if n != 0 => {
            counter.fetch_add(n as u64, Ordering::Relaxed);
            Ok(n)
        }
        _ => Err(LocalError::Read),
    }
}

extern "C" fn read_source(opaque: *mut c_void, pos: i64, dst: *mut u8, size: u32) -> i32 {
    // SAFETY: synchronous callback registered by Call::raw.
    let call = unsafe { &*opaque.cast::<Call<'_>>() };
    call.transfer(|| {
        let pos = within(pos, size, call.input.length)?;
        let mut at =
            |file: &File, base: u64| read(file, base + pos, dst, size, &call.progress.bytes_read);
        let count = match call.input.origin {
            Origin::File(file, offset) => at(file, offset),
            Origin::Reads(original) => original.read(&mut at),
        }?;
        if let Some(reads) = &call.split_reads {
            let covered = reads.borrow_mut().record(pos..pos + count as u64);
            call.progress
                .split_bytes_read
                .fetch_max(covered, Ordering::Relaxed);
        }
        Ok(count)
    })
}

extern "C" fn read_target(opaque: *mut c_void, pos: i64, dst: *mut u8, size: u32) -> i32 {
    // SAFETY: split holds the entire targets vector fixed for this call.
    let t = unsafe { &*opaque.cast::<Target<'_>>() };
    t.call.transfer(|| {
        let pos = within(pos, size, t.length.get())?;
        read(&t.file, pos, dst, size, &t.call.progress.staging_bytes_read)
            .map_err(|_| LocalError::Write)
    })
}

impl Target<'_> {
    fn total_at(&self, end: u64) -> Result<u64> {
        self.call
            .total
            .get()
            .checked_add(end.saturating_sub(self.length.get()))
            .filter(|&n| n <= self.call.limit)
            .ok_or(LocalError::SizeLimit)
    }

    fn write(&self, mut cursor: u64, mut data: &[u8]) -> Result<()> {
        while !data.is_empty() {
            check_cancel(self.call.cancel)?;
            #[cfg(unix)]
            let result = std::os::unix::fs::FileExt::write_at(&self.file, data, cursor);
            #[cfg(windows)]
            let result = std::os::windows::fs::FileExt::seek_write(&self.file, data, cursor);
            let n = result.map_err(|_| LocalError::Write)?;
            if n == 0 {
                return Err(LocalError::Write);
            }
            cursor += n as u64;
            data = &data[n..];
            self.call
                .progress
                .bytes_written
                .fetch_add(n as u64, Ordering::Relaxed);
        }
        Ok(())
    }
}

extern "C" fn check_extent(opaque: *mut c_void, pos: i64) -> i32 {
    // SAFETY: same synchronous borrow as write_target.
    let t = unsafe { &*opaque.cast::<Target<'_>>() };
    t.call.transfer(|| {
        t.total_at(u64::try_from(pos).map_err(|_| LocalError::InvalidRequest)?)?;
        Ok(0)
    })
}

extern "C" fn write_target(opaque: *mut c_void, pos: i64, src: *const u8, size: u32) -> i32 {
    // SAFETY: split holds the entire targets vector fixed for this call.
    let t = unsafe { &*opaque.cast::<Target<'_>>() };
    t.call.transfer(|| {
        let pos = within(pos, size, i64::MAX as u64)?;
        if src.is_null() {
            return Err(LocalError::Write);
        }
        let length = t.length.get().max(pos + size as u64);
        let total = t.total_at(length)?;
        let mut cursor = t.length.get();
        static ZEROES: [u8; 16 * 1024] = [0; 16 * 1024];
        while cursor < pos {
            let gap = (pos - cursor).min(ZEROES.len() as u64);
            t.write(cursor, &ZEROES[..gap as usize])?;
            cursor += gap;
        }
        // SAFETY: the companion provides size initialized bytes for the call.
        t.write(pos, unsafe {
            std::slice::from_raw_parts(src, size as usize)
        })?;
        t.call.total.set(total);
        t.length.set(length);
        Ok(size as usize)
    })
}

impl<'a> Api<'a> {
    pub(super) fn load(owner: &'a LibavMetadataProbe) -> Result<Self> {
        let library = &owner._library;
        let symbol = |name| library.symbol(name).map_err(|_| LocalError::Unavailable);
        let expected = Info {
            schema: CAPABILITY_VERSION,
            input_size: size_of::<Input>() as u32,
            metadata_size: size_of::<Metadata>() as u32,
            output_size: size_of::<Output>() as u32,
            summary_size: size_of::<Summary>() as u32,
            frame_size: size_of::<Frame>() as u32,
        };
        let mut actual = Info::default();
        // SAFETY: resolve the optional v1 functions from the trusted library
        // retained by owner. No AV types or compiler-specific enums cross it.
        unsafe {
            let info: GetInfo = transmute(symbol(c"bm_video_info_v1")?);
            if info(size_of::<Info>() as u32, &mut actual) != 0 || actual != expected {
                return Err(LocalError::Unavailable);
            }
            Ok(Self {
                owner,
                probe: transmute::<*mut c_void, Probe>(symbol(c"bm_video_probe_v1")?),
                split: transmute::<*mut c_void, Split>(symbol(c"bm_video_split_v1")?),
                frame: transmute::<*mut c_void, GetFrame>(symbol(c"bm_video_frame_v1")?),
            })
        }
    }

    pub(super) fn probe(&self, call: &Call<'_>) -> Result<LocalVideo> {
        self.measure(call, 0).map(|(media, _)| media)
    }

    pub(super) fn measure(
        &self,
        call: &Call<'_>,
        mask: u32,
    ) -> Result<(LocalVideo, [Start; wire::MAX_STREAMS])> {
        // SAFETY: this wire type contains only integer fields and arrays.
        let mut raw = Box::new(unsafe { std::mem::zeroed::<Metadata>() });
        let mut input = call.raw();
        input.measure = mask;
        // SAFETY: validated v1 sizes, input and metadata outlive synchronous call.
        call.check(unsafe { (self.probe)(&input, &mut *raw) })?;
        let meta = convert_metadata(&raw.metadata, &self.owner.info.backend)
            .map_err(|_| LocalError::BackendFailure)?;
        let container = match meta.container.as_str() {
            "mp4" => Container::Mp4,
            "mov" => Container::Mov,
            "flv" => Container::Flv,
            "matroska" => Container::Matroska,
            _ => return Err(LocalError::UnsupportedFormat),
        };
        let mut tracks = Vec::with_capacity(meta.streams.len());
        for (index, stream) in meta.streams.into_iter().enumerate() {
            let tag = &raw.tags[index];
            if stream.index as usize != index
                || tag.is_default > 1
                || tag.attached_picture > 1
                || !(-180..=180).contains(&tag.rotation_deg)
            {
                return Err(LocalError::BackendFailure);
            }
            let display = |s: &wire::Text<128>| {
                let bytes = s
                    .bytes
                    .get(..s.len as usize)
                    .ok_or(LocalError::BackendFailure)?;
                let text = String::from_utf8_lossy(bytes);
                Ok((!text.trim().is_empty()).then(|| text.trim().to_string()))
            };
            tracks.push(LocalTrack {
                stream,
                pixel_format: display(&tag.pixel_format)?,
                rotation_deg: tag.rotation_deg,
                is_default: tag.is_default != 0,
                attached_picture: tag.attached_picture != 0,
                title: display(&tag.title)?,
                language: display(&tag.language)?,
            });
        }
        let facts: Vec<_> = tracks.iter().map(LocalTrack::facts).collect();
        let decision = policy::decide(container, &facts);
        Ok((
            LocalVideo {
                container,
                tracks,
                decision,
                duration_us: meta.duration_us,
                start_time_us: meta.start_time_us,
            },
            raw.starts,
        ))
    }

    pub(super) fn split(
        &self,
        call: &Call<'_>,
        selected: &[Selection<'_>],
        files: Vec<File>,
    ) -> Result<Vec<Summary>> {
        let targets: Vec<_> = files
            .into_iter()
            .map(|file| Target {
                call,
                file,
                length: Cell::new(0),
            })
            .collect();
        if targets.len() != selected.len() {
            return Err(LocalError::BackendFailure);
        }
        let mut outputs = Vec::with_capacity(targets.len());
        let mut summaries = vec![Summary::default(); targets.len()];
        for (target, track) in targets.iter().zip(selected) {
            let mut codec = wire::Text {
                len: track.codec.len() as u32,
                bytes: [0; 128],
            };
            codec
                .bytes
                .get_mut(..track.codec.len())
                .ok_or(LocalError::BackendFailure)?
                .copy_from_slice(track.codec.as_bytes());
            outputs.push(Output {
                opaque: std::ptr::from_ref(target).cast_mut().cast(),
                read_at: read_target,
                write_at: write_target,
                check_extent,
                index: track.index,
                codec,
                start: track.start,
                lead_us: track.lead_us,
                action: match track.action {
                    Action::Picture => 1,
                    Action::Sound => 2,
                    Action::EncodeAac => 3,
                },
            });
        }
        // SAFETY: the vectors have identical lengths and stable storage. Each
        // callback targets one exclusive file and runs only on this thread.
        call.check(unsafe {
            (self.split)(
                &call.raw(),
                outputs.as_ptr(),
                outputs.len() as u32,
                summaries.as_mut_ptr(),
            )
        })?;
        for target in targets {
            if target.file.metadata().map_err(|_| LocalError::Write)?.len() != target.length.get() {
                return Err(LocalError::Write);
            }
        }
        Ok(summaries)
    }

    pub(super) fn thumbnail(&self, call: &Call<'_>, video: u32) -> Result<Option<Thumbnail>> {
        let mut rgb = vec![0; 320 * 320 * 3];
        let mut frame = Frame {
            rgb: rgb.as_mut_ptr(),
            capacity: rgb.len() as u32,
            width: 0,
            height: 0,
            pts_us: 0,
            end_us: 0,
        };
        // SAFETY: the caller retains the fixed RGB buffer until return.
        call.check(unsafe { (self.frame)(&call.raw(), video, &mut frame) })?;
        let Frame {
            width,
            height,
            pts_us,
            end_us,
            ..
        } = frame;
        if width == 0 && height == 0 {
            return Ok(None);
        }
        if !(1..=320).contains(&width) || !(1..=320).contains(&height) || pts_us >= end_us {
            return Err(LocalError::BackendFailure);
        }
        rgb.truncate((width * height * 3) as usize);
        for quality in [85, 70, 50, 30, 15, 5] {
            check_cancel(call.cancel)?;
            let mut jpeg = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality)
                .encode(&rgb, width, height, image::ExtendedColorType::Rgb8)
                .map_err(|_| LocalError::BackendFailure)?;
            check_cancel(call.cancel)?;
            if jpeg.len() <= 24 * 1024 {
                return Ok(Some(Thumbnail {
                    jpeg,
                    width,
                    height,
                    pts_us,
                    end_us,
                }));
            }
        }
        Ok(None)
    }
}

#[cfg(all(
    test,
    any(target_os = "windows", target_os = "linux", target_os = "macos")
))]
#[test]
fn callbacks_confine_reads_and_charge_forward_writes() {
    use std::fs;
    let dir = super::tests::new_directory();
    let path = dir.join("source");
    fs::write(&path, b"xxABCyy").unwrap();
    let source = File::open(&path).unwrap();
    let input = LocalInput::new(&source, 2, 3).unwrap();
    let stop = AtomicBool::new(false);
    let progress = LocalProgress::default();
    let mut buf = [0; 4];
    for (pos, len) in [(-1, 1), (0, 0), (3, 1), (2, 2), (0, 4), (i64::MAX, 1)] {
        let call = Call::new(input, &stop, &progress, 0);
        let raw = call.raw();
        assert_eq!((raw.read_at)(raw.opaque, pos, buf.as_mut_ptr(), len), -1);
        assert_eq!(call.check(0), Err(LocalError::InvalidRequest));
        assert_eq!(buf, [0; 4]);
    }
    assert_eq!(progress.snapshot().bytes_read, 0);
    let measure = Call::new(input, &stop, &progress, 0);
    let raw = measure.raw();
    assert_eq!((raw.read_at)(raw.opaque, 0, buf.as_mut_ptr(), 3), 3);
    assert_eq!(progress.snapshot().split_bytes_read, 0);
    let call = Call::new(input, &stop, &progress, 20_003);
    let raw = call.raw();
    assert_eq!((raw.read_at)(raw.opaque, 2, buf.as_mut_ptr(), 1), 1);
    assert_eq!(progress.snapshot().split_bytes_read, 1);
    assert_eq!((raw.read_at)(raw.opaque, 0, buf.as_mut_ptr(), 3), 3);
    assert_eq!(progress.snapshot().bytes_read, 7);
    assert_eq!(progress.snapshot().split_bytes_read, 3);
    let retry = Call::new(input, &stop, &progress, 20_003);
    let repeat = retry.raw();
    assert_eq!((repeat.read_at)(repeat.opaque, 0, buf.as_mut_ptr(), 2), 2);
    assert_eq!(progress.snapshot().split_bytes_read, 3);
    assert_eq!(&buf[..3], b"ABC");
    let mut group = StagedTracks::new(&dir).unwrap();
    let mut target = |name| Target {
        call: &call,
        file: group.create(name).unwrap(),
        length: Cell::new(0),
    };
    let a = target("first");
    let b = target("second");
    let x = std::ptr::from_ref(&a).cast_mut().cast();
    let y = std::ptr::from_ref(&b).cast_mut().cast();
    assert_eq!(check_extent(x, 20_003), 0);
    assert_eq!(call.total.get(), 0);
    assert_eq!(write_target(y, 0, buf.as_ptr(), 2), 2);
    assert_eq!(write_target(x, 20_000, buf.as_ptr(), 1), 1);
    assert_eq!(call.total.get(), 20_003);
    assert_eq!(progress.snapshot().bytes_written, 20_003);
    let mut result = vec![0xff; 20_001];
    assert_eq!(read_target(x, 0, result.as_mut_ptr(), 20_001), 20_001);
    assert!(result[..20_000].iter().all(|&byte| byte == 0));
    assert_eq!(result[20_000], b'A');
    assert_eq!(write_target(x, 0, buf.as_ptr(), 3), 3);
    assert_eq!(call.total.get(), 20_003);
    assert_eq!(check_extent(x, 20_002), -1);
    assert_eq!(call.check(0), Err(LocalError::SizeLimit));
    drop((a, b, group));
    drop(source);
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}
