// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Private, create-only staging. Cleanup never enumerates a directory and
//! checks the identity recorded at creation before removing a name.
use super::*;
use crate::{
    ExpectedMediaKind,
    experimental_libav::{ProbeError, ScanSelection, remux},
    media_backend::{
        MediaErrorKind, aac_decoder_specific_config, validate_aac_decoder_specific_config,
    },
};
use std::fs::{self, DirBuilder, OpenOptions};

#[derive(Debug, PartialEq, Eq)]
struct Identity(u64, u64, #[cfg(windows)] u64);

#[cfg(unix)]
fn identity(file: &File) -> std::io::Result<Identity> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    Ok(Identity(meta.dev(), meta.ino()))
}

#[cfg(windows)]
fn identity(file: &File) -> std::io::Result<Identity> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    // SAFETY: file owns a live handle and Win32 initializes the complete
    // BY_HANDLE_FILE_INFORMATION on success.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let info = unsafe { info.assume_init() };
    Ok(Identity(
        u64::from(info.dwVolumeSerialNumber),
        u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
        u64::from(info.ftCreationTime.dwHighDateTime) << 32
            | u64::from(info.ftCreationTime.dwLowDateTime),
    ))
}

fn open_staged(path: &Path, directory: bool) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        };
        options.custom_flags(
            FILE_FLAG_OPEN_REPARSE_POINT
                | if directory {
                    FILE_FLAG_BACKUP_SEMANTICS
                } else {
                    0
                },
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(
            libc::O_NOFOLLOW
                | if directory {
                    libc::O_DIRECTORY
                } else {
                    libc::O_NONBLOCK
                },
        );
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(file)
}

#[derive(Debug)]
struct Owned {
    path: PathBuf,
    id: Identity,
    // Pin the inode against reuse after unlink. Windows forbids renaming
    // a directory with open children, so check the creation time there.
    #[cfg(unix)]
    _pinned: File,
}

impl Owned {
    fn record(path: &Path, file: File) -> std::io::Result<Self> {
        Ok(Self {
            path: path.to_path_buf(),
            id: identity(&file)?,
            #[cfg(unix)]
            _pinned: file,
        })
    }

    fn reopen(&self, directory: bool) -> std::io::Result<File> {
        let file = open_staged(&self.path, directory)?;
        if identity(&file)? != self.id {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok(file)
    }
}

/// Dropping this guard removes only the still-owned files at their original
/// names. Keep it alive through the cache owner's whole-group publication.
#[derive(Debug)]
pub struct StagedTracks {
    directory: Owned,
    created: Vec<Owned>,
    verified: Vec<StagedTrack>,
    pub(super) rejected_audio: Vec<RejectedAudio>,
}

// Arm only the next drop on this split's own thread. No path, handle or
// cache-layer dependency crosses the media boundary.
#[cfg(all(test, windows, feature = "native-host"))]
type CleanupObserver = Box<dyn Fn(bool)>;
#[cfg(all(test, windows, feature = "native-host"))]
std::thread_local! {
    static CLEANUP: std::cell::RefCell<Option<CleanupObserver>> = const { std::cell::RefCell::new(None) };
}

impl Drop for StagedTracks {
    fn drop(&mut self) {
        #[cfg(all(test, windows, feature = "native-host"))]
        let mut observer = CLEANUP.take();
        #[cfg(all(test, windows, feature = "native-host"))]
        if let Some(before) = &observer {
            before(false);
        }
        if self.directory.reopen(true).is_err() {
            return;
        }
        for entry in &self.created {
            if entry.reopen(false).is_ok() {
                let _ = fs::remove_file(&entry.path);
            }
            #[cfg(all(test, windows, feature = "native-host"))]
            if let Some(after_first) = observer.take() {
                after_first(true);
            }
        }
        let _ = fs::remove_dir(&self.directory.path);
    }
}

fn verify_error(error: ProbeError) -> LocalError {
    match error {
        ProbeError::Cancelled => LocalError::Cancelled,
        ProbeError::Unavailable(_) | ProbeError::NegotiationFailed(_) => LocalError::Unavailable,
        ProbeError::BackendFailure(_) => LocalError::BackendFailure,
        ProbeError::Media(error)
            if matches!(
                error.kind,
                MediaErrorKind::Io | MediaErrorKind::SourceMissing
            ) =>
        {
            LocalError::Read
        }
        _ => LocalError::InvalidMedia,
    }
}

impl StagedTracks {
    #[cfg(all(test, windows, feature = "native-host"))]
    pub(crate) fn observe_cleanup(next: impl Fn(bool) + 'static) {
        CLEANUP.set(Some(Box::new(next)));
    }

    pub fn files(&self) -> &[StagedTrack] {
        &self.verified
    }

    /// Only requested tracks, in request order. File numbers never close gaps.
    pub fn rejected_audio(&self) -> &[RejectedAudio] {
        &self.rejected_audio
    }

    /// The cache never takes ownership file by file. Preserve the same
    /// identity pins across the move so an interrupted publish still has
    /// a single cleanup owner, even on systems that disallow overwriting.
    #[cfg(feature = "native-host")]
    pub(crate) fn assemble(&mut self, parent: &Path) -> std::io::Result<PathBuf> {
        self.directory.reopen(true)?;
        if self.directory.path.parent() != Some(parent)
            || self.verified.is_empty()
            || self.created.len() != self.verified.len()
        {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        for entry in fs::read_dir(&self.directory.path)? {
            let path = entry?.path();
            if !self.created.iter().any(|file| file.path == path) {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
        }
        for (file, track) in self.created.iter().zip(&self.verified) {
            if file.path != track.path || file.reopen(false)?.metadata()?.len() != track.file_bytes
            {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
        }
        let complete = parent.join("complete");
        crate::file_publication::publish_directory_no_replace(&self.directory.path, &complete)?;
        self.directory.path = complete.clone();
        for (file, track) in self.created.iter_mut().zip(&mut self.verified) {
            file.path = complete.join(file.path.file_name().expect("staged filename"));
            track.path = file.path.clone();
        }
        Ok(complete)
    }

    pub(super) fn new(parent: &Path) -> Result<Self> {
        #[cfg(windows)]
        crate::experimental_libav::wire::Library::check_local_path(parent)
            .map_err(|_| LocalError::InvalidRequest)?;
        if !parent.is_absolute() || !fs::symlink_metadata(parent).is_ok_and(|m| m.is_dir()) {
            return Err(LocalError::InvalidRequest);
        }
        let mut random = [0; 16];
        getrandom::fill(&mut random).map_err(|_| LocalError::BackendFailure)?;
        let path = parent.join(format!(".video-{:032x}", u128::from_le_bytes(random)));
        let builder = DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        builder.create(&path).map_err(|_| LocalError::Write)?;
        let directory = open_staged(&path, true)
            .and_then(|f| Owned::record(&path, f))
            .map_err(|_| {
                let _ = fs::remove_dir(&path);
                LocalError::Write
            })?;
        Ok(Self {
            directory,
            created: Vec::new(),
            verified: Vec::new(),
            rejected_audio: Vec::new(),
        })
    }

    pub(super) fn create(&mut self, name: &str) -> Result<File> {
        self.directory.reopen(true).map_err(|_| LocalError::Write)?;
        let path = self.directory.path.join(name);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|_| LocalError::Write)?;
        // Identify the create_new handle itself. Opening the name a second
        // time can pick up a replacement. Register ownership even when the
        // writer cannot be duplicated, so normal guarded cleanup still runs.
        let writer = file.try_clone();
        self.created
            .push(Owned::record(&path, file).map_err(|_| LocalError::Write)?);
        writer.map_err(|_| LocalError::Write)
    }

    pub(super) fn verify(
        &mut self,
        backend: &LibavMetadataProbe,
        position: usize,
        track: &Selection<'_>,
        summary: native::Summary,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let entry = self
            .created
            .get(position)
            .ok_or(LocalError::BackendFailure)?;
        let path = &entry.path;
        let mut file = entry.reopen(false).map_err(|_| LocalError::Write)?;
        let bytes = file.metadata().map_err(|_| LocalError::Write)?.len();
        if summary.packets == 0 || summary.payload_bytes == 0 || summary.payload_bytes >= bytes {
            return Err(LocalError::InvalidMedia);
        }
        remux::layout_facts(&mut file, true, cancel).map_err(verify_error)?;
        // Probe the verified output handle. The local probe also reports
        // pixel format, which the general path-based metadata API lacks.
        let meta = backend.probe_local_video(
            LocalInput::new(&file, 0, bytes)?,
            cancel,
            &LocalProgress::default(),
        )?;
        let [output] = meta.tracks.as_slice() else {
            return Err(LocalError::InvalidMedia);
        };
        let stream = &output.stream;
        let (kind, ty, codec) = match track.action {
            Action::Picture => (ExpectedMediaKind::Video, StreamType::Video, track.codec),
            Action::Sound => (ExpectedMediaKind::Audio, StreamType::Audio, track.codec),
            Action::EncodeAac => (ExpectedMediaKind::Audio, StreamType::Audio, "aac"),
        };
        if meta.container != Container::Mp4
            || output.attached_picture
            || stream.media_type != ty
            || stream.codec_name.as_deref() != Some(codec)
            || stream.index != 0
            || (ty == StreamType::Audio && !matches!(stream.channel_count, Some(1 | 2)))
            || (matches!(track.action, Action::EncodeAac) && stream.sample_rate_hz != Some(48000))
        {
            return Err(LocalError::InvalidMedia);
        }
        let start_us = stream.start_time_us.ok_or(LocalError::InvalidMedia)?;
        let duration_us = stream
            .duration_us
            .filter(|&d| d > 0)
            .ok_or(LocalError::InvalidMedia)?;
        if start_us != 0 || summary.start_us != 0 {
            return Err(LocalError::UnsupportedLayout);
        }
        let first_frame_duration_us = match (ty, summary.first_frame_duration_us) {
            (StreamType::Video, us) if us > 0 && us <= duration_us.saturating_add(1) => Some(us),
            (StreamType::Audio, 0) => None,
            _ => return Err(LocalError::InvalidMedia),
        };
        let max_frame_duration_us = match (first_frame_duration_us, summary.max_frame_duration_us) {
            (Some(first), us) if us >= first && us <= duration_us.saturating_add(1) => Some(us),
            (None, 0) => None,
            _ => return Err(LocalError::InvalidMedia),
        };
        let bit_depth = stream.raw_bit_depth;
        let pixel_format = output.pixel_format.clone();
        let cast_block_reason = max_frame_duration_us.and_then(|us| {
            policy::cast_block_reason(codec, bit_depth, pixel_format.as_deref(), us)
        });
        if codec == "aac" {
            let config = aac_decoder_specific_config(path)
                .map_err(|error| verify_error(ProbeError::Media(error)))?
                .ok_or(LocalError::InvalidMedia)?;
            validate_aac_decoder_specific_config(&config).map_err(|_| LocalError::InvalidMedia)?;
        }
        let scan = backend
            .scan_packets(
                path,
                ScanSelection {
                    stream_index: 0,
                    expected_kind: kind,
                },
                cancel,
            )
            .map_err(verify_error)?;
        check_cancel(cancel)?;
        if let Some(error) = scan.error {
            return Err(verify_error(error));
        }
        if !scan.clean_eof()
            || !scan.selected.is_some_and(|s| {
                s.packet_count == summary.packets
                    && s.payload_bytes == summary.payload_bytes
                    && s.codec_name.as_deref() == Some(codec)
                    && s.pts_ticks.is_some()
                    && s.dts_ticks.is_some()
            })
        {
            return Err(LocalError::InvalidMedia);
        }
        self.verified.push(StagedTrack {
            stream_index: track.index,
            path: path.clone(),
            codec: codec.into(),
            bit_depth,
            pixel_format,
            channel_count: stream.channel_count,
            start_us,
            source_start_us: track.start.source_start_us,
            first_frame_duration_us,
            max_frame_duration_us,
            cast_eligible: cast_block_reason.is_none(),
            cast_block_reason,
            duration_us,
            file_bytes: bytes,
            packets: summary.packets,
            payload_bytes: summary.payload_bytes,
        });
        Ok(())
    }
}
